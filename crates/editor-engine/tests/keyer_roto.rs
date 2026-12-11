#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use editor_core::effects::{Effect, Param, Pass, passes};
use editor_engine::inpaint::{
    InpaintError, InpaintProvider, InpaintQuality, InpaintRequest, InpaintResult, InpaintSession,
};
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::roto::{
    RotoCancelToken, RotoError, RotoFrameRef, RotoMatte, RotoMemoryTracker, RotoPointPrompt,
    RotoPromptKind, RotoPromptSet, RotoProvider, RotoSession, Sam2LocalRotoProvider,
};
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{ChainPass, EffectChain};
use editor_gpu::working::WorkingFormat;

fn upload_rgba32f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    w: u32,
    h: u32,
    pixels: &[[f32; 4]],
) -> (wgpu::Texture, Picture) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("keyer-roto-src"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let raw: Vec<u8> = pixels
        .iter()
        .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    let pic = Picture::from_view(tex.create_view(&Default::default()));
    (tex, pic)
}

fn readback_rgba32f(gpu: &Gpu, pic: &Picture, w: u32, h: u32) -> Vec<[f32; 4]> {
    let format = wgpu::TextureFormat::Rgba32Float;
    let comp = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("keyer-roto-out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w as f32, h as f32],
        viewport: [0.0, 0.0, w as f32, h as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    let row_bytes = (w as usize) * 16;
    let padded = row_bytes.div_ceil(256) * 256;
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("keyer-roto-readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, pic)]);
    enc.copy_texture_to_buffer(
        out_tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        out_tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let word = |at: usize| f32::from_le_bytes(mapped[at..at + 4].try_into().unwrap());
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = y * padded + x * 16;
            out.push([word(at), word(at + 4), word(at + 8), word(at + 12)]);
        }
    }
    out
}

fn run_single_effect(
    gpu: &Gpu,
    chain: &EffectChain,
    src: &Picture,
    w: u32,
    h: u32,
    effect: Effect,
) -> Vec<[f32; 4]> {
    let planned = passes(&[effect], f64::from(w), f64::from(h), 0.0).expect("plan effect");
    assert_eq!(planned.len(), 1);
    let Pass::Single { kind, uniforms } = &planned[0] else {
        panic!("expected Single pass");
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let out = chain
        .paint(
            &gpu.device,
            &mut enc,
            src,
            (w, h),
            &[ChainPass::Single { kind, uniforms }],
        )
        .expect("paint effect");
    gpu.queue.submit([enc.finish()]);
    readback_rgba32f(gpu, &out, w, h)
}

#[test]
fn chroma_key_end_to_end_core_matte_choke_spill_and_views() {
    let gpu = Gpu::new(true).expect("GPU");
    let chain = EffectChain::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
    )
    .expect("chain");

    let (w, h) = (16u32, 8u32);
    let mut pixels = vec![[0.0f32, 1.0, 0.0, 1.0]; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if (5..11).contains(&x) {
                pixels[idx] = if x == 6 {
                    [0.35, 0.70, 0.25, 1.0] // foreground with green spill
                } else {
                    [0.90, 0.15, 0.15, 1.0] // clean foreground subject
                };
            } else if x == 4 || x == 11 {
                pixels[idx] = [0.38, 0.62, 0.12, 1.0]; // soft semi-transparent edge
            }
        }
    }
    let (_tex, src) = upload_rgba32f(&gpu.device, &gpu.queue, w, h, &pixels);
    let row = 4 * w as usize;

    let make_fx = |choke: f64, spill: f64, view: &str| -> Effect {
        let mut params = BTreeMap::new();
        params.insert("keyColor".into(), Param::Text("green".into()));
        params.insert("tolerance".into(), Param::Number(0.22));
        params.insert("screenSoftness".into(), Param::Number(0.32));
        params.insert("clipBlack".into(), Param::Number(0.05));
        params.insert("clipWhite".into(), Param::Number(0.95));
        params.insert("edgeChoke".into(), Param::Number(choke));
        params.insert("spillSuppression".into(), Param::Number(spill));
        params.insert("viewMode".into(), Param::Text(view.into()));
        Effect {
            id: "ck".into(),
            kind: "gpu-chroma-key".into(),
            enabled: true,
            params,
        }
    };

    let no_spill = run_single_effect(&gpu, &chain, &src, w, h, make_fx(0.0, 0.0, "final"));
    let with_spill = run_single_effect(&gpu, &chain, &src, w, h, make_fx(0.0, 0.85, "final"));
    assert!(
        with_spill[row + 1][3] <= 0.02,
        "bg {:?}",
        with_spill[row + 1]
    );
    assert!(
        with_spill[row + 8][3] >= 0.98,
        "fg {:?}",
        with_spill[row + 8]
    );
    assert!(
        with_spill[row + 6][1] < no_spill[row + 6][1] - 0.15,
        "spill suppression failed: before={} after={}",
        no_spill[row + 6][1],
        with_spill[row + 6][1]
    );

    let choked = run_single_effect(&gpu, &chain, &src, w, h, make_fx(0.7, 0.5, "final"));
    assert!(
        choked[row + 5][3] < with_spill[row + 5][3],
        "edge choke did not shrink border alpha: base={} choked={}",
        with_spill[row + 5][3],
        choked[row + 5][3]
    );

    let screen_matte =
        run_single_effect(&gpu, &chain, &src, w, h, make_fx(0.0, 0.5, "screenMatte"));
    assert!(screen_matte[row + 1][0] <= 0.02 && (screen_matte[row + 1][3] - 1.0).abs() < 1e-4);
    assert!(screen_matte[row + 8][0] >= 0.98 && (screen_matte[row + 8][3] - 1.0).abs() < 1e-4);

    let status = run_single_effect(&gpu, &chain, &src, w, h, make_fx(0.0, 0.5, "status"));
    assert!(status[row + 1][0] <= 0.01);
    assert!(
        (status[row + 4][0] - 0.5).abs() < 0.02,
        "edge {:?}",
        status[row + 4]
    );
    assert!(status[row + 8][0] >= 0.99);
}

#[test]
fn luma_key_end_to_end_threshold_invert_views_and_hdr() {
    let gpu = Gpu::new(true).expect("GPU");
    let chain = EffectChain::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
    )
    .expect("chain");

    let pixels = vec![
        [0.04f32, 0.04, 0.04, 1.0],
        [0.35, 0.35, 0.35, 1.0],
        [0.92, 0.92, 0.92, 1.0],
        [3.10, 2.40, 1.90, 1.0],
    ];
    let (_tex, src) = upload_rgba32f(&gpu.device, &gpu.queue, 4, 1, &pixels);

    let make_fx = |invert: bool, view: &str| -> Effect {
        let mut params = BTreeMap::new();
        params.insert("thresholdLow".into(), Param::Number(0.20));
        params.insert("thresholdHigh".into(), Param::Number(0.50));
        params.insert("softness".into(), Param::Number(0.0));
        params.insert("invert".into(), Param::Bool(invert));
        params.insert("viewMode".into(), Param::Text(view.into()));
        Effect {
            id: "lk".into(),
            kind: "gpu-luma-key".into(),
            enabled: true,
            params,
        }
    };

    let final_out = run_single_effect(&gpu, &chain, &src, 4, 1, make_fx(false, "final"));
    assert!(final_out[0][3] <= 0.01);
    assert!((final_out[1][3] - 0.5).abs() < 0.05);
    assert!(final_out[2][3] >= 0.99);
    assert!(final_out[3][3] >= 0.99 && final_out[3][0] > 3.0);

    let inverted = run_single_effect(&gpu, &chain, &src, 4, 1, make_fx(true, "final"));
    assert!(inverted[0][3] >= 0.99);
    assert!(inverted[2][3] <= 0.01);

    let matte = run_single_effect(&gpu, &chain, &src, 4, 1, make_fx(false, "screenMatte"));
    assert!(matte[0][0] <= 0.01 && (matte[0][3] - 1.0).abs() < 1e-4);
    assert!(matte[2][0] >= 0.99 && (matte[2][3] - 1.0).abs() < 1e-4);

    let status = run_single_effect(&gpu, &chain, &src, 4, 1, make_fx(false, "status"));
    assert!(status[0][0] <= 0.01);
    assert!((status[1][0] - 0.5).abs() < 0.02);
    assert!(status[2][0] >= 0.99);
}

struct MockRotoProvider {
    calls: AtomicUsize,
    mem_bytes: u64,
    cancel_after_calls: Option<(usize, RotoCancelToken)>,
}

impl MockRotoProvider {
    fn new(mem_bytes: u64) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            mem_bytes,
            cancel_after_calls: None,
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl RotoProvider for MockRotoProvider {
    fn id(&self) -> &str {
        "mock-roto"
    }

    fn model_id(&self) -> &str {
        "mock-sam2"
    }

    fn estimated_memory_bytes(&self, _width: u32, _height: u32) -> u64 {
        self.mem_bytes
    }

    fn segment_frame(
        &self,
        frame: &RotoFrameRef<'_>,
        prompts: &RotoPromptSet,
        cancel: &RotoCancelToken,
    ) -> Result<RotoMatte, RotoError> {
        if cancel.is_cancelled() {
            return Err(RotoError::Cancelled);
        }
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some((limit, ref token)) = self.cancel_after_calls
            && n >= limit
        {
            token.cancel();
        }
        let fg_val = if prompts.invert { 0u8 } else { 255u8 };
        let bg_val = 255u8 - fg_val;
        let mut alpha = vec![bg_val; (frame.width * frame.height) as usize];
        for pt in &prompts.points {
            let cx = (pt.x * frame.width as f32) as isize;
            let cy = (pt.y * frame.height as f32) as isize;
            let fill = match pt.kind {
                RotoPromptKind::Foreground => fg_val,
                RotoPromptKind::Background => bg_val,
            };
            for y in 0..frame.height as isize {
                for x in 0..frame.width as isize {
                    if (x - cx).abs() <= 2 && (y - cy).abs() <= 2 {
                        alpha[(y as u32 * frame.width + x as u32) as usize] = fill;
                    }
                }
            }
        }
        Ok(RotoMatte {
            width: frame.width,
            height: frame.height,
            alpha,
        })
    }
}

#[test]
fn mock_roto_provider_cache_hit_prompt_invalidation_cancellation_and_zero_leaks() {
    let provider = Arc::new(MockRotoProvider::new(64 * 1024 * 1024));
    let tracker = RotoMemoryTracker::new();
    let budget = MemoryBudget::for_host_bytes(Some(16 * 1024 * 1024 * 1024), None);
    let mut session = RotoSession::new(provider.clone(), 4 * 1024 * 1024, tracker.clone(), budget);

    let rgba = vec![128u8; 16 * 16 * 4];
    let frame0 = RotoFrameRef {
        media_id: "clip-a",
        frame: 10,
        width: 16,
        height: 16,
        rgba8: &rgba,
    };
    let mut prompts = RotoPromptSet::default();
    prompts.points.push(RotoPointPrompt {
        x: 0.5,
        y: 0.5,
        kind: RotoPromptKind::Foreground,
    });

    let cancel = RotoCancelToken::new();
    let matte1 = session.segment_cached(&frame0, &prompts, &cancel).unwrap();
    assert_eq!(provider.calls(), 1);
    assert_eq!(tracker.reserved_bytes(), 0);
    assert_eq!(matte1.alpha[8 * 16 + 8], 255);

    // Identical request must hit cache without calling provider again.
    let matte2 = session.segment_cached(&frame0, &prompts, &cancel).unwrap();
    assert_eq!(provider.calls(), 1);
    assert_eq!(session.cache().hit_count(), 1);
    assert!(Arc::ptr_eq(&matte1, &matte2));

    // Editing prompt invalidates stale cached entries for this media and recomputes.
    prompts.points.push(RotoPointPrompt {
        x: 0.5,
        y: 0.5,
        kind: RotoPromptKind::Background,
    });
    let evicted = session.on_prompt_edited("clip-a", &prompts);
    assert_eq!(evicted, 1);
    let matte3 = session.segment_cached(&frame0, &prompts, &cancel).unwrap();
    assert_eq!(provider.calls(), 2);
    assert_eq!(matte3.alpha[8 * 16 + 8], 0);
    assert_eq!(tracker.reserved_bytes(), 0);

    // Mid-job cancellation during propagation stops immediately and releases all memory.
    let mid_cancel = RotoCancelToken::new();
    let cancel_provider = Arc::new(MockRotoProvider {
        calls: AtomicUsize::new(0),
        mem_bytes: 64 * 1024 * 1024,
        cancel_after_calls: Some((2, mid_cancel.clone())),
    });
    let mut cancel_session = RotoSession::new(
        cancel_provider.clone(),
        4 * 1024 * 1024,
        tracker.clone(),
        budget,
    );
    let frames: Vec<RotoFrameRef<'_>> = (0..6)
        .map(|f| RotoFrameRef {
            media_id: "clip-b",
            frame: f,
            width: 16,
            height: 16,
            rgba8: &rgba,
        })
        .collect();
    let mut reported = Vec::new();
    let res =
        cancel_session.propagate_cached(&frames, 2, &prompts, &mid_cancel, &mut |done, total| {
            reported.push((done, total))
        });
    assert_eq!(res, Err(RotoError::Cancelled));
    assert_eq!(cancel_provider.calls(), 2);
    assert_eq!(reported.len(), 2);
    assert_eq!(tracker.reserved_bytes(), 0);

    // Over-budget job is rejected cleanly with zero reservation leak.
    let huge_provider = Arc::new(MockRotoProvider::new(budget.inference_bytes + 1));
    let mut huge_session = RotoSession::new(huge_provider, 1024 * 1024, tracker.clone(), budget);
    let over = huge_session.segment_cached(&frame0, &prompts, &RotoCancelToken::new());
    assert!(matches!(over, Err(RotoError::OverBudget { .. })));
    assert_eq!(tracker.reserved_bytes(), 0);
}

#[test]
fn sam2_local_provider_never_downloads_automatically_and_reports_model_missing() {
    let scratch =
        std::env::temp_dir().join(format!("editor-engine-sam2-missing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let budget = MemoryBudget::default();
    let provider =
        Sam2LocalRotoProvider::new(&scratch, PathBuf::from("nonexistent-ort.dll"), budget);
    assert!(!provider.model_status().installed);

    let rgba = vec![64u8; 8 * 8 * 4];
    let frame = RotoFrameRef {
        media_id: "clip-local",
        frame: 0,
        width: 8,
        height: 8,
        rgba8: &rgba,
    };
    let mut prompts = RotoPromptSet::default();
    prompts.points.push(RotoPointPrompt {
        x: 0.5,
        y: 0.5,
        kind: RotoPromptKind::Foreground,
    });

    let err = provider.segment_frame(&frame, &prompts, &RotoCancelToken::new());
    assert!(matches!(
        err,
        Err(RotoError::ModelMissing { ref model_id }) if model_id == "sam2.1-hiera-tiny"
    ));
    assert!(
        !scratch.exists(),
        "provider must not create files or download on its own"
    );
}

struct MockInpaintProvider {
    calls: AtomicUsize,
    mem_bytes: u64,
    cancel_after_calls: Option<(usize, RotoCancelToken)>,
}

impl InpaintProvider for MockInpaintProvider {
    fn id(&self) -> &str {
        "mock-inpaint"
    }

    fn display_name(&self) -> &str {
        "Mock Object Remover"
    }

    fn estimated_memory_bytes(&self, _width: u32, _height: u32) -> u64 {
        self.mem_bytes
    }

    fn inpaint_frame(
        &self,
        req: &InpaintRequest<'_>,
        cancel: &RotoCancelToken,
    ) -> Result<InpaintResult, InpaintError> {
        if cancel.is_cancelled() {
            return Err(InpaintError::Cancelled);
        }
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some((limit, ref token)) = self.cancel_after_calls
            && n >= limit
        {
            token.cancel();
        }
        let mut out = req.rgba8.to_vec();
        for (i, &m) in req.mask_alpha.iter().enumerate() {
            if m > 0 {
                // Fill masked object region with clean neutral sky value (100, 150, 200, 255).
                out[i * 4] = 100;
                out[i * 4 + 1] = 150;
                out[i * 4 + 2] = 200;
                out[i * 4 + 3] = 255;
            }
        }
        Ok(InpaintResult {
            width: req.width,
            height: req.height,
            rgba8: out,
        })
    }
}

#[test]
fn mock_inpaint_provider_cache_invalidation_cancellation_and_zero_leaks() {
    let provider = Arc::new(MockInpaintProvider {
        calls: AtomicUsize::new(0),
        mem_bytes: 32 * 1024 * 1024,
        cancel_after_calls: None,
    });
    let tracker = RotoMemoryTracker::new();
    let budget = MemoryBudget::default();
    let mut session =
        InpaintSession::new(provider.clone(), 4 * 1024 * 1024, tracker.clone(), budget);

    let rgba = vec![20u8; 8 * 8 * 4];
    let mut mask = vec![0u8; 8 * 8];
    mask[0] = 255;

    let req1 = InpaintRequest {
        media_id: "clip-wire",
        frame: 5,
        width: 8,
        height: 8,
        rgba8: &rgba,
        mask_alpha: &mask,
        quality: InpaintQuality::Balanced,
        temporal_radius: 2,
    };
    let cancel = RotoCancelToken::new();
    let res1 = session.inpaint_cached(&req1, &cancel).unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(&res1.rgba8[0..4], &[100, 150, 200, 255]);
    assert_eq!(&res1.rgba8[4..8], &[20, 20, 20, 20]);
    assert_eq!(tracker.reserved_bytes(), 0);

    // Same mask hits cache.
    let res2 = session.inpaint_cached(&req1, &cancel).unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(session.cache().hit_count(), 1);
    assert!(Arc::ptr_eq(&res1, &res2));

    // Mutating mask changes deterministic key and invalidates cache hit.
    let mut mask2 = mask.clone();
    mask2[1] = 255;
    let req2 = InpaintRequest {
        mask_alpha: &mask2,
        ..req1
    };
    let res3 = session.inpaint_cached(&req2, &cancel).unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(&res3.rgba8[4..8], &[100, 150, 200, 255]);
    assert_eq!(tracker.reserved_bytes(), 0);

    // Mid-sequence cancellation stops cleanly and releases memory reservation.
    let mid_cancel = RotoCancelToken::new();
    let cancel_provider = Arc::new(MockInpaintProvider {
        calls: AtomicUsize::new(0),
        mem_bytes: 32 * 1024 * 1024,
        cancel_after_calls: Some((2, mid_cancel.clone())),
    });
    let mut cancel_session = InpaintSession::new(
        cancel_provider.clone(),
        4 * 1024 * 1024,
        tracker.clone(),
        budget,
    );
    let seq: Vec<InpaintRequest<'_>> = (0..5)
        .map(|f| InpaintRequest {
            media_id: "clip-wire-2",
            frame: f,
            width: 8,
            height: 8,
            rgba8: &rgba,
            mask_alpha: &mask,
            quality: InpaintQuality::High,
            temporal_radius: 1,
        })
        .collect();
    let err = cancel_session.inpaint_sequence_cached(&seq, &mid_cancel, &mut |_, _| {});
    assert_eq!(err, Err(InpaintError::Cancelled));
    assert_eq!(cancel_provider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(tracker.reserved_bytes(), 0);
}
