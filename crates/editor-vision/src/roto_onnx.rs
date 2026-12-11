//! Opt-in local SAM 2.1 Hiera Tiny ONNX segmentation provider built on `editor-vision`'s shared
//! ONNX Runtime environment and SHA-256 pinned [`ModelStore`].
//!
//! - Uses Meta SAM 2.1 Hiera Tiny (Apache-2.0) exported to ONNX by `onnx-community` (Apache-2.0),
//!   pinned by exact commit revision, byte size, and SHA-256 digest. SAM 3 is intentionally excluded.
//! - Zero network calls live in this crate: callers must explicitly trigger opt-in installation
//!   through [`ModelStore::install`] with a user-approved downloader.
//! - Supports cooperative cancellation between pipeline stages and bounded memory checks against
//!   the host inference budget.

use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};

use crate::VisionError;
use crate::manifest::{ModelFile, ModelManifest, ModelStore};
use crate::runtime::{SessionMemory, open_session};

/// Square input resolution expected by SAM 2.1 Hiera Tiny's vision encoder.
pub const SAM2_INPUT_SIZE: usize = 1024;
/// Low-resolution mask logit grid produced by SAM 2's mask decoder (`1024 / 4 = 256`).
pub const SAM2_MASK_GRID: usize = 256;

/// ImageNet channel means (RGB order) used by SAM 2 preprocessing.
pub const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
/// ImageNet channel standard deviations (RGB order) used by SAM 2 preprocessing.
pub const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];

const SAM2_HIERA_TINY_REV: &str = "b9034919d2d898944252ac8984061e0efa48ed21";

macro_rules! sam2_hiera_tiny_url {
    ($path:literal) => {
        concat!(
            "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/b9034919d2d898944252ac8984061e0efa48ed21/",
            $path
        )
    };
}

/// Meta SAM 2.1 Hiera Tiny (Apache-2.0), ONNX export by `onnx-community` (Apache-2.0).
/// Pinned by exact commit SHA, byte length, and SHA-256 digest. Opt-in download only.
pub const SAM2_HIERA_TINY: ModelManifest = ModelManifest {
    id: "sam2.1-hiera-tiny",
    label: "SAM 2.1 Hiera Tiny",
    source: "huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX",
    licence: "Apache-2.0 (Meta SAM 2.1 weights & onnx-community ONNX export)",
    files: &[
        ModelFile {
            name: "vision_encoder.onnx",
            url: sam2_hiera_tiny_url!("onnx/vision_encoder.onnx"),
            sha256: "4f30aacd3aaefbca81a0b7fe4c1fc96345570ea0a6f80ced599493d1b3be2e8c",
            bytes: 354_238,
        },
        ModelFile {
            name: "vision_encoder.onnx_data",
            url: sam2_hiera_tiny_url!("onnx/vision_encoder.onnx_data"),
            sha256: "e83df9866a5afe68ea7f0f721f18f65137fc3acbf0da1c74e946d363e09c69cc",
            bytes: 134_084_864,
        },
        ModelFile {
            name: "prompt_encoder_mask_decoder.onnx",
            url: sam2_hiera_tiny_url!("onnx/prompt_encoder_mask_decoder.onnx"),
            sha256: "874414704c5d686db7d206a35f6e15d26563d50c8c4468fccc6739bd7e491dcf",
            bytes: 213_114,
        },
        ModelFile {
            name: "prompt_encoder_mask_decoder.onnx_data",
            url: sam2_hiera_tiny_url!("onnx/prompt_encoder_mask_decoder.onnx_data"),
            sha256: "e9874d900dd4134ed60eab1e97910327c2419e0b2954485d8fd6e7f1a1470f47",
            bytes: 20_958_208,
        },
    ],
    // Conservative ceiling covering fp32 vision encoder + prompt/mask decoder weights (~155 MB),
    // ONNX prepacked matrices, and 1024x1024 activation scratch buffers (~620 MB total).
    peak_bytes: 650_000_000,
};

/// Revision pinned in the SAM 2.1 Hiera Tiny URLs (for reports and license notices).
pub fn sam2_hiera_tiny_revision() -> &'static str {
    SAM2_HIERA_TINY_REV
}

/// Memory reservation estimate for running SAM 2 on a frame of `width x height` RGBA8 pixels.
pub fn sam2_reservation_bytes(manifest: &ModelManifest, width: u32, height: u32) -> u64 {
    let frame_bytes = u64::from(width) * u64::from(height) * 4;
    let input_tensor_bytes =
        (3 * SAM2_INPUT_SIZE * SAM2_INPUT_SIZE * std::mem::size_of::<f32>()) as u64;
    manifest
        .peak_bytes
        .saturating_add(frame_bytes)
        .saturating_add(input_tensor_bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sam2PromptLabel {
    Background = 0,
    Foreground = 1,
    BoxTopLeft = 2,
    BoxBottomRight = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sam2Point {
    /// Normalized X in `[0, 1]`.
    pub x: f32,
    /// Normalized Y in `[0, 1]`.
    pub y: f32,
    pub label: Sam2PromptLabel,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sam2Box {
    /// Normalized top-left X in `[0, 1]`.
    pub x: f32,
    /// Normalized top-left Y in `[0, 1]`.
    pub y: f32,
    /// Normalized width in `[0, 1]`.
    pub width: f32,
    /// Normalized height in `[0, 1]`.
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sam2PostProcessOptions {
    /// Edge choke in `[-1.0, 1.0]` (`> 0` shrinks/erodes matte, `< 0` expands/dilates).
    pub choke: f32,
    /// Edge feather radius in output pixels (`>= 0.0`).
    pub feather_px: f32,
    /// Inverts the resulting alpha matte.
    pub invert: bool,
}

/// Resized & ImageNet-normalized NCHW `[1, 3, 1024, 1024]` tensor plus geometric metadata
/// required to map prompts forward and unpad decoded masks back to original frame dimensions.
#[derive(Clone, Debug)]
pub struct PreprocessedImage {
    pub tensor_nchw: Vec<f32>,
    pub orig_width: u32,
    pub orig_height: u32,
    pub scaled_width: usize,
    pub scaled_height: usize,
    pub scale: f32,
}

/// Encoded prompt tensors in SAM 2's `1024x1024` input coordinate space.
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedPrompts {
    /// Flattened `(x, y)` coordinates in `[0, 1024]` for shape `[1, 1, count, 2]`.
    pub coords: Vec<f32>,
    /// Labels (`0` bg, `1` fg, `2` box top-left, `3` box bottom-right) for shape `[1, 1, count]`.
    pub labels: Vec<f32>,
    pub count: usize,
}

/// Resizes an RGBA8 frame while preserving aspect ratio (longest edge = `1024`), applies
/// ImageNet RGB normalization, and zero-pads the bottom/right strip to `1024 x 1024` in NCHW
/// layout (`[1, 3, 1024, 1024]`).
pub fn preprocess_rgba8_to_sam2(
    width: u32,
    height: u32,
    rgba8: &[u8],
) -> Result<PreprocessedImage, VisionError> {
    if width == 0 || height == 0 {
        return Err(VisionError::InvalidModel(
            "SAM 2 input frame dimensions must be non-zero".into(),
        ));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| VisionError::InvalidModel("frame dimensions overflow".into()))?;
    if rgba8.len() != expected {
        return Err(VisionError::InvalidModel(format!(
            "SAM 2 preprocess expects {expected} RGBA8 bytes ({width}x{height}), got {}",
            rgba8.len()
        )));
    }

    let w_f = width as f32;
    let h_f = height as f32;
    let scale = (SAM2_INPUT_SIZE as f32) / w_f.max(h_f);
    let scaled_w = ((w_f * scale).round() as usize).clamp(1, SAM2_INPUT_SIZE);
    let scaled_h = ((h_f * scale).round() as usize).clamp(1, SAM2_INPUT_SIZE);

    let plane = SAM2_INPUT_SIZE * SAM2_INPUT_SIZE;
    let mut tensor = vec![0.0f32; 3 * plane];
    let (r_plane, gb_planes) = tensor.split_at_mut(plane);
    let (g_plane, b_plane) = gb_planes.split_at_mut(plane);

    let src_w = width as usize;
    let src_h = height as usize;

    for dy in 0..scaled_h {
        let sy = ((dy as f32 + 0.5) * (src_h as f32) / (scaled_h as f32) - 0.5)
            .clamp(0.0, (src_h - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy - y0 as f32;

        let dst_row = dy * SAM2_INPUT_SIZE;
        for dx in 0..scaled_w {
            let sx = ((dx as f32 + 0.5) * (src_w as f32) / (scaled_w as f32) - 0.5)
                .clamp(0.0, (src_w - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx - x0 as f32;

            let i00 = (y0 * src_w + x0) * 4;
            let i10 = (y0 * src_w + x1) * 4;
            let i01 = (y1 * src_w + x0) * 4;
            let i11 = (y1 * src_w + x1) * 4;

            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;

            let r = (f32::from(rgba8[i00]) * w00
                + f32::from(rgba8[i10]) * w10
                + f32::from(rgba8[i01]) * w01
                + f32::from(rgba8[i11]) * w11)
                / 255.0;
            let g = (f32::from(rgba8[i00 + 1]) * w00
                + f32::from(rgba8[i10 + 1]) * w10
                + f32::from(rgba8[i01 + 1]) * w01
                + f32::from(rgba8[i11 + 1]) * w11)
                / 255.0;
            let b = (f32::from(rgba8[i00 + 2]) * w00
                + f32::from(rgba8[i10 + 2]) * w10
                + f32::from(rgba8[i01 + 2]) * w01
                + f32::from(rgba8[i11 + 2]) * w11)
                / 255.0;

            let dst = dst_row + dx;
            r_plane[dst] = (r - IMAGENET_MEAN[0]) / IMAGENET_STD[0];
            g_plane[dst] = (g - IMAGENET_MEAN[1]) / IMAGENET_STD[1];
            b_plane[dst] = (b - IMAGENET_MEAN[2]) / IMAGENET_STD[2];
        }
    }

    Ok(PreprocessedImage {
        tensor_nchw: tensor,
        orig_width: width,
        orig_height: height,
        scaled_width: scaled_w,
        scaled_height: scaled_h,
        scale,
    })
}

/// Maps normalized points and boxes into SAM 2's `1024x1024` input coordinate space.
pub fn encode_prompts_for_sam2(
    points: &[Sam2Point],
    boxes: &[Sam2Box],
    scaled_width: usize,
    scaled_height: usize,
) -> Result<EncodedPrompts, VisionError> {
    if points.is_empty() && boxes.is_empty() {
        return Err(VisionError::InvalidModel(
            "at least one point or box prompt is required for SAM 2 segmentation".into(),
        ));
    }
    let sw = scaled_width as f32;
    let sh = scaled_height as f32;
    let count = points.len() + boxes.len() * 2;
    let mut coords = Vec::with_capacity(count * 2);
    let mut labels = Vec::with_capacity(count);

    for pt in points {
        coords.push(pt.x.clamp(0.0, 1.0) * sw);
        coords.push(pt.y.clamp(0.0, 1.0) * sh);
        labels.push(match pt.label {
            Sam2PromptLabel::Background => 0.0,
            Sam2PromptLabel::Foreground => 1.0,
            Sam2PromptLabel::BoxTopLeft => 2.0,
            Sam2PromptLabel::BoxBottomRight => 3.0,
        });
    }
    for b in boxes {
        let x0 = b.x.clamp(0.0, 1.0);
        let y0 = b.y.clamp(0.0, 1.0);
        let x1 = (x0 + b.width.max(0.0)).clamp(0.0, 1.0);
        let y1 = (y0 + b.height.max(0.0)).clamp(0.0, 1.0);
        coords.push(x0 * sw);
        coords.push(y0 * sh);
        labels.push(2.0);
        coords.push(x1 * sw);
        coords.push(y1 * sh);
        labels.push(3.0);
    }

    Ok(EncodedPrompts {
        coords,
        labels,
        count,
    })
}

/// Selects the highest-IoU candidate mask from SAM 2's low-res logits (`[num_masks, mask_h, mask_w]`),
/// applies sigmoid probability, removes aspect-ratio padding, bilinearly upsamples to
/// `(orig_width, orig_height)`, and applies optional choke/feather/invert post-processing.
#[allow(clippy::too_many_arguments)]
pub fn postprocess_sam2_mask_logits(
    logits: &[f32],
    iou_scores: &[f32],
    mask_w: usize,
    mask_h: usize,
    orig_width: u32,
    orig_height: u32,
    scaled_width: usize,
    scaled_height: usize,
    options: Sam2PostProcessOptions,
) -> Result<Vec<u8>, VisionError> {
    if mask_w == 0 || mask_h == 0 || orig_width == 0 || orig_height == 0 {
        return Err(VisionError::InvalidModel(
            "mask and target dimensions must be non-zero".into(),
        ));
    }
    let plane = mask_w
        .checked_mul(mask_h)
        .ok_or_else(|| VisionError::InvalidModel("mask dimensions overflow".into()))?;
    if logits.is_empty() || !logits.len().is_multiple_of(plane) {
        return Err(VisionError::InvalidModel(format!(
            "mask logits length {} is not a multiple of {}x{}",
            logits.len(),
            mask_w,
            mask_h
        )));
    }
    let num_masks = logits.len() / plane;
    let best_idx = if iou_scores.is_empty() {
        0
    } else {
        iou_scores
            .iter()
            .take(num_masks)
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(idx, _)| idx)
            .unwrap_or(0)
    };
    let chosen = &logits[best_idx * plane..(best_idx + 1) * plane];

    // Active unpadded region in mask-grid coordinates.
    let valid_w = (scaled_width as f32 / SAM2_INPUT_SIZE as f32) * mask_w as f32;
    let valid_h = (scaled_height as f32 / SAM2_INPUT_SIZE as f32) * mask_h as f32;

    let out_w = orig_width as usize;
    let out_h = orig_height as usize;
    let mut prob = vec![0.0f32; out_w * out_h];

    for dy in 0..out_h {
        let my =
            (((dy as f32 + 0.5) / out_h as f32) * valid_h - 0.5).clamp(0.0, (mask_h - 1) as f32);
        let y0 = my.floor() as usize;
        let y1 = (y0 + 1).min(mask_h - 1);
        let fy = my - y0 as f32;

        let row_off = dy * out_w;
        for dx in 0..out_w {
            let mx = (((dx as f32 + 0.5) / out_w as f32) * valid_w - 0.5)
                .clamp(0.0, (mask_w - 1) as f32);
            let x0 = mx.floor() as usize;
            let x1 = (x0 + 1).min(mask_w - 1);
            let fx = mx - x0 as f32;

            let v00 = chosen[y0 * mask_w + x0];
            let v10 = chosen[y0 * mask_w + x1];
            let v01 = chosen[y1 * mask_w + x0];
            let v11 = chosen[y1 * mask_w + x1];
            let logit = v00 * (1.0 - fx) * (1.0 - fy)
                + v10 * fx * (1.0 - fy)
                + v01 * (1.0 - fx) * fy
                + v11 * fx * fy;
            prob[row_off + dx] = 1.0 / (1.0 + (-logit).exp());
        }
    }

    let choke = options.choke.clamp(-1.0, 1.0);
    if choke.abs() > 1.0e-4 {
        prob = apply_morphological_choke(&prob, out_w, out_h, choke);
    }

    let feather = options.feather_px.max(0.0);
    if feather > 0.25 {
        let radius = (feather.round() as usize).clamp(1, 32);
        prob = separable_box_blur(&prob, out_w, out_h, radius);
    }

    let mut out = Vec::with_capacity(prob.len());
    for v in prob {
        let a = if options.invert { 1.0 - v } else { v };
        out.push((a.clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    Ok(out)
}

fn apply_morphological_choke(src: &[f32], w: usize, h: usize, choke: f32) -> Vec<f32> {
    let radius = ((choke.abs() * 3.0).round() as isize).max(1);
    let blend = (choke.abs() / 0.25).clamp(0.0, 1.0);
    let erode = choke > 0.0;
    let mut dst = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let center = src[y * w + x];
            let mut extreme = center;
            for &(ox, oy) in &[
                (-radius, 0isize),
                (radius, 0),
                (0, -radius),
                (0, radius),
                (-radius, -radius),
                (radius, -radius),
                (-radius, radius),
                (radius, radius),
            ] {
                let nx = (x as isize + ox).clamp(0, (w - 1) as isize) as usize;
                let ny = (y as isize + oy).clamp(0, (h - 1) as isize) as usize;
                let sample = src[ny * w + nx];
                extreme = if erode {
                    extreme.min(sample)
                } else {
                    extreme.max(sample)
                };
            }
            dst[y * w + x] = center + (extreme - center) * blend;
        }
    }
    dst
}

fn separable_box_blur(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let mut tmp = vec![0.0f32; w * h];
    let mut dst = vec![0.0f32; w * h];
    let r = radius as isize;

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut sum = 0.0f32;
            let mut count = 0u32;
            for dx in -r..=r {
                let nx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                sum += src[row + nx];
                count += 1;
            }
            tmp[row + x] = sum / count as f32;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            let mut count = 0u32;
            for dy in -r..=r {
                let ny = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                sum += tmp[ny * w + x];
                count += 1;
            }
            dst[y * w + x] = sum / count as f32;
        }
    }
    dst
}

/// Loaded local ONNX Runtime SAM 2.1 Hiera Tiny segmentation sessions.
pub struct Sam2OnnxSegmenter {
    manifest: &'static ModelManifest,
    vision_encoder: Session,
    prompt_mask_decoder: Session,
}

impl Sam2OnnxSegmenter {
    /// Opens an already-installed SAM 2 ONNX model from `store` without performing any network I/O.
    /// Fails with [`VisionError::ModelMissing`] if the user has not explicitly downloaded the model,
    /// or [`VisionError::OverBudget`] if `manifest.peak_bytes > budget_bytes`.
    pub fn open(
        store: &ModelStore,
        manifest: &'static ModelManifest,
        intra_threads: usize,
        memory: SessionMemory,
        budget_bytes: u64,
    ) -> Result<Self, VisionError> {
        let dir = store.require(manifest)?;
        if manifest.peak_bytes > budget_bytes {
            return Err(VisionError::OverBudget {
                model: manifest.id,
                needed_bytes: manifest.peak_bytes,
                budget_bytes,
            });
        }
        let vision_encoder = open_session(&dir.join("vision_encoder.onnx"), intra_threads, memory)?;
        let prompt_mask_decoder = open_session(
            &dir.join("prompt_encoder_mask_decoder.onnx"),
            intra_threads,
            memory,
        )?;
        Ok(Self {
            manifest,
            vision_encoder,
            prompt_mask_decoder,
        })
    }

    pub fn manifest(&self) -> &'static ModelManifest {
        self.manifest
    }

    /// Runs SAM 2 vision encoder + prompt/mask decoder on one RGBA8 frame with cooperative
    /// cancellation (`is_cancelled()` checked between every stage).
    #[allow(clippy::too_many_arguments)]
    pub fn segment_rgba8(
        &mut self,
        width: u32,
        height: u32,
        rgba8: &[u8],
        points: &[Sam2Point],
        boxes: &[Sam2Box],
        options: Sam2PostProcessOptions,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, VisionError> {
        if is_cancelled() {
            return Err(VisionError::Cancelled);
        }
        let pre = preprocess_rgba8_to_sam2(width, height, rgba8)?;
        let encoded = encode_prompts_for_sam2(points, boxes, pre.scaled_width, pre.scaled_height)?;
        if is_cancelled() {
            return Err(VisionError::Cancelled);
        }

        let pixel_values = Tensor::from_array((
            [1usize, 3, SAM2_INPUT_SIZE, SAM2_INPUT_SIZE],
            pre.tensor_nchw,
        ))?;
        let mut enc_out = self
            .vision_encoder
            .run(ort::inputs!["pixel_values" => pixel_values])?;
        if is_cancelled() {
            return Err(VisionError::Cancelled);
        }

        let image_embeddings = enc_out
            .remove("image_embeddings.2")
            .or_else(|| enc_out.remove("image_embeddings"))
            .ok_or_else(|| {
                VisionError::InvalidModel("SAM 2 encoder missing image_embeddings output".into())
            })?;
        let high_res_0 = enc_out.remove("image_embeddings.0");
        let high_res_1 = enc_out.remove("image_embeddings.1");

        let input_points = Tensor::from_array(([1usize, 1, encoded.count, 2], encoded.coords))?;
        let input_labels = Tensor::from_array(([1usize, 1, encoded.count], encoded.labels))?;

        let mut dec_inputs: Vec<(&str, ort::session::SessionInputValue<'_>)> = vec![
            ("input_points", input_points.into()),
            ("input_labels", input_labels.into()),
            ("image_embeddings", image_embeddings.into()),
        ];
        if let Some(f0) = high_res_0 {
            dec_inputs.push(("high_res_feats_0", f0.into()));
        }
        if let Some(f1) = high_res_1 {
            dec_inputs.push(("high_res_feats_1", f1.into()));
        }

        let mut dec_out = self.prompt_mask_decoder.run(dec_inputs)?;
        if is_cancelled() {
            return Err(VisionError::Cancelled);
        }

        let pred_masks = dec_out.remove("pred_masks").ok_or_else(|| {
            VisionError::InvalidModel("SAM 2 decoder missing pred_masks output".into())
        })?;
        let (mask_shape, mask_data) = pred_masks.try_extract_tensor::<f32>()?;
        let dims: Vec<usize> = mask_shape
            .iter()
            .map(|&d| usize::try_from(d).unwrap_or(0))
            .collect();
        if dims.len() < 2 {
            return Err(VisionError::InvalidModel(format!(
                "unexpected SAM 2 pred_masks rank: {dims:?}"
            )));
        }
        let mask_h = dims[dims.len() - 2];
        let mask_w = dims[dims.len() - 1];

        let iou_scores: Vec<f32> = match dec_out.remove("iou_scores") {
            Some(v) => v.try_extract_tensor::<f32>()?.1.to_vec(),
            None => Vec::new(),
        };

        postprocess_sam2_mask_logits(
            mask_data,
            &iou_scores,
            mask_w,
            mask_h,
            pre.orig_width,
            pre.orig_height,
            pre.scaled_width,
            pre.scaled_height,
            options,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editor-vision-roto-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn sam2_manifest_is_apache_2_pinned_sha256_and_never_sam3() {
        assert_eq!(SAM2_HIERA_TINY.id, "sam2.1-hiera-tiny");
        assert!(SAM2_HIERA_TINY.licence.contains("Apache-2.0"));
        assert!(!SAM2_HIERA_TINY.id.contains("sam3"));
        assert!(!SAM2_HIERA_TINY.source.contains("sam3"));
        assert_eq!(SAM2_HIERA_TINY.files.len(), 4);
        for file in SAM2_HIERA_TINY.files {
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            assert!(
                file.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "non-lowercase hex sha256 in {}",
                file.name
            );
            assert!(file.url.starts_with("https://"), "{}", file.url);
            assert!(
                file.url.contains(sam2_hiera_tiny_revision()),
                "{} is not pinned to exact revision",
                file.url
            );
            assert!(file.bytes > 0, "{}", file.name);
        }
        assert!(sam2_reservation_bytes(&SAM2_HIERA_TINY, 1920, 1080) > SAM2_HIERA_TINY.peak_bytes);
    }

    #[test]
    fn missing_model_fails_cleanly_without_network_and_tampered_part_is_rejected() {
        let store = ModelStore::new(scratch_dir("missing-and-tamper"));
        assert!(!store.status(&SAM2_HIERA_TINY).installed);

        // Opening without download must fail cleanly with ModelMissing.
        let open_res = Sam2OnnxSegmenter::open(
            &store,
            &SAM2_HIERA_TINY,
            2,
            SessionMemory::default(),
            2_000_000_000,
        );
        assert!(matches!(
            open_res,
            Err(VisionError::ModelMissing {
                model: "sam2.1-hiera-tiny",
                file: "vision_encoder.onnx",
            })
        ));

        // Tampered download must be rejected on checksum mismatch and its `.part` deleted.
        let install_res = store.install(&SAM2_HIERA_TINY, &mut |_, part| {
            fs::write(part, b"corrupted-onnx-bytes").map_err(|e| VisionError::io(part, e))
        });
        assert!(matches!(
            install_res,
            Err(VisionError::ChecksumMismatch {
                file: "vision_encoder.onnx",
                ..
            })
        ));
        assert!(
            !store
                .part_path(&SAM2_HIERA_TINY, &SAM2_HIERA_TINY.files[0])
                .exists()
        );
        assert!(
            !store
                .file_path(&SAM2_HIERA_TINY, &SAM2_HIERA_TINY.files[0])
                .exists()
        );
        let _ = fs::remove_dir_all(store.root());
    }

    #[test]
    fn preprocess_resizes_with_aspect_padding_and_imagenet_normalization() {
        // 4x2 solid frame: (R=255, G=128, B=0) -> scaled_w = 1024, scaled_h = 512, bottom half zero-padded.
        let (w, h) = (4u32, 2u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            rgba.extend_from_slice(&[255, 128, 0, 255]);
        }
        let pre = preprocess_rgba8_to_sam2(w, h, &rgba).expect("preprocess");
        assert_eq!(pre.tensor_nchw.len(), 3 * SAM2_INPUT_SIZE * SAM2_INPUT_SIZE);
        assert_eq!(pre.scaled_width, 1024);
        assert_eq!(pre.scaled_height, 512);
        assert!((pre.scale - 256.0).abs() < 1e-4);

        let plane = SAM2_INPUT_SIZE * SAM2_INPUT_SIZE;
        let expected_r = (1.0 - IMAGENET_MEAN[0]) / IMAGENET_STD[0];
        let expected_g = (128.0 / 255.0 - IMAGENET_MEAN[1]) / IMAGENET_STD[1];
        let expected_b = (0.0 - IMAGENET_MEAN[2]) / IMAGENET_STD[2];

        // Top-left active pixel (0, 0).
        assert!((pre.tensor_nchw[0] - expected_r).abs() < 1e-4);
        assert!((pre.tensor_nchw[plane] - expected_g).abs() < 1e-4);
        assert!((pre.tensor_nchw[2 * plane] - expected_b).abs() < 1e-4);

        // Bottom padded region (y = 800, x = 100) must be exact 0.0 across all 3 channels.
        let pad_idx = 800 * SAM2_INPUT_SIZE + 100;
        assert_eq!(pre.tensor_nchw[pad_idx], 0.0);
        assert_eq!(pre.tensor_nchw[plane + pad_idx], 0.0);
        assert_eq!(pre.tensor_nchw[2 * plane + pad_idx], 0.0);
    }

    #[test]
    fn prompt_encoding_maps_points_and_boxes_to_scaled_sam2_space() {
        let points = [
            Sam2Point {
                x: 0.5,
                y: 0.25,
                label: Sam2PromptLabel::Foreground,
            },
            Sam2Point {
                x: 0.1,
                y: 0.9,
                label: Sam2PromptLabel::Background,
            },
        ];
        let boxes = [Sam2Box {
            x: 0.2,
            y: 0.2,
            width: 0.5,
            height: 0.5,
        }];
        let enc = encode_prompts_for_sam2(&points, &boxes, 1024, 512).expect("encode");
        assert_eq!(enc.count, 4);
        assert_eq!(enc.coords.len(), 8);
        assert_eq!(enc.labels, vec![1.0, 0.0, 2.0, 3.0]);
        assert!((enc.coords[0] - 512.0).abs() < 1e-3);
        assert!((enc.coords[1] - 128.0).abs() < 1e-3);
        assert!((enc.coords[4] - 204.8).abs() < 1e-2);
        assert!((enc.coords[5] - 102.4).abs() < 1e-2);
        assert!((enc.coords[6] - 716.8).abs() < 1e-2);
        assert!((enc.coords[7] - 358.4).abs() < 1e-2);

        // Empty prompt set must error cleanly.
        assert!(encode_prompts_for_sam2(&[], &[], 1024, 512).is_err());
    }

    #[test]
    fn postprocess_selects_best_iou_unpads_upsamples_chokes_and_feathers() {
        // Two candidate 16x16 mask grids for a 16:9-like 32x16 frame (scaled 1024x512 -> valid_h = 8).
        // Mask 0 (IoU 0.40): all negative (-8.0).
        // Mask 1 (IoU 0.92): positive (+8.0) centered box in top active region (x in 4..12, y in 2..6).
        let (mw, mh) = (16usize, 16usize);
        let plane = mw * mh;
        let mut logits = vec![-8.0f32; 2 * plane];
        for y in 2..6 {
            for x in 4..12 {
                logits[plane + y * mw + x] = 8.0;
            }
        }
        let iou_scores = [0.40f32, 0.92];

        let base = postprocess_sam2_mask_logits(
            &logits,
            &iou_scores,
            mw,
            mh,
            32,
            16,
            1024,
            512,
            Sam2PostProcessOptions::default(),
        )
        .expect("postprocess");
        assert_eq!(base.len(), 32 * 16);
        // Center pixel (16, 8) must be opaque foreground; corner (0, 0) must be transparent background.
        assert!(base[8 * 32 + 16] >= 250, "center={}", base[8 * 32 + 16]);
        assert!(base[0] <= 5, "corner={}", base[0]);

        // Positive choke shrinks foreground area; negative choke expands foreground area.
        let fg_count = |buf: &[u8]| buf.iter().filter(|&&a| a >= 128).count();
        let eroded = postprocess_sam2_mask_logits(
            &logits,
            &iou_scores,
            mw,
            mh,
            32,
            16,
            1024,
            512,
            Sam2PostProcessOptions {
                choke: 0.7,
                feather_px: 0.0,
                invert: false,
            },
        )
        .expect("erode");
        let dilated = postprocess_sam2_mask_logits(
            &logits,
            &iou_scores,
            mw,
            mh,
            32,
            16,
            1024,
            512,
            Sam2PostProcessOptions {
                choke: -0.7,
                feather_px: 0.0,
                invert: false,
            },
        )
        .expect("dilate");
        assert!(fg_count(&eroded) < fg_count(&base));
        assert!(fg_count(&dilated) > fg_count(&base));

        // Feather creates smooth intermediate alpha values, and invert flips center & corner.
        let feathered_inv = postprocess_sam2_mask_logits(
            &logits,
            &iou_scores,
            mw,
            mh,
            32,
            16,
            1024,
            512,
            Sam2PostProcessOptions {
                choke: 0.0,
                feather_px: 2.0,
                invert: true,
            },
        )
        .expect("feather+invert");
        assert!(feathered_inv[8 * 32 + 16] <= 20);
        assert!(feathered_inv[0] >= 235);
        assert!(
            feathered_inv.iter().any(|&a| (20..=235).contains(&a)),
            "feathered mask should have smooth transition values"
        );
    }
}
