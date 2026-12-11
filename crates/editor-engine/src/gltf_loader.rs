//! Pure-Rust, bounds-checked, zero-panic glTF 2.0 / `.glb` binary & JSON asset loader.
//!
//! Supports `POSITION`, `NORMAL`, `TEXCOORD_0`, `u8`/`u16`/`u32` indices, hierarchical node TRS
//! and matrix transforms (with cycle/depth guards), `pbrMetallicRoughness` + emissive + normal
//! material metadata, and embedded PNG base-color textures.

use editor_gpu::scene3d::PbrVertex;
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;

const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_VERSION_2: u32 = 2;
const CHUNK_TYPE_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_TYPE_BIN: u32 = 0x004E_4942; // "BIN\0"

const MAX_GLB_BYTES: usize = 256 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOTAL_VERTICES: usize = 2_000_000;
const MAX_TOTAL_INDICES: usize = 6_000_000;
const MAX_NODE_DEPTH: usize = 64;

const COMPONENT_UNSIGNED_BYTE: u32 = 5121;
const COMPONENT_UNSIGNED_SHORT: u32 = 5123;
const COMPONENT_UNSIGNED_INT: u32 = 5125;
const COMPONENT_FLOAT: u32 = 5126;

/// Decoded PBR material for one glTF primitive.
#[derive(Clone, Debug, PartialEq)]
pub struct GltfMaterialData {
    pub base_color_factor: [f32; 4],
    pub metallic_factor: f32,
    pub roughness_factor: f32,
    pub emissive_factor: [f32; 3],
    pub alpha_cutoff: f32,
    pub double_sided: bool,
    /// Optional decoded RGBA8 base-color texture `(width, height, pixels)`.
    pub base_color_rgba: Option<(u32, u32, Vec<u8>)>,
}

impl Default for GltfMaterialData {
    fn default() -> Self {
        Self {
            base_color_factor: [1.0, 1.0, 1.0, 1.0],
            metallic_factor: 0.0,
            roughness_factor: 0.5,
            emissive_factor: [0.0, 0.0, 0.0],
            alpha_cutoff: 1.0e-4,
            double_sided: false,
            base_color_rgba: None,
        }
    }
}

/// One resolved glTF mesh primitive with world-baked node transform in composition 3D coordinates.
#[derive(Clone, Debug)]
pub struct GltfPrimitiveData {
    pub vertices: Vec<PbrVertex>,
    pub indices: Vec<u32>,
    /// Local-to-model matrix in composition 3D space (`+X` right, `+Y` down, `+Z` into screen).
    pub node_matrix: Mat4,
    pub material: GltfMaterialData,
}

/// Loaded glTF 2.0 / GLB scene ready for GPU upload.
#[derive(Clone, Debug)]
pub struct LoadedGltfModel {
    pub primitives: Vec<GltfPrimitiveData>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl LoadedGltfModel {
    pub fn triangle_count(&self) -> usize {
        self.primitives.iter().map(|p| p.indices.len() / 3).sum()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfRoot {
    #[serde(default)]
    asset: GltfAsset,
    #[serde(default)]
    scene: Option<usize>,
    #[serde(default)]
    scenes: Vec<GltfScene>,
    #[serde(default)]
    nodes: Vec<GltfNode>,
    #[serde(default)]
    meshes: Vec<GltfMesh>,
    #[serde(default)]
    accessors: Vec<GltfAccessor>,
    #[serde(default)]
    buffer_views: Vec<GltfBufferView>,
    #[serde(default)]
    buffers: Vec<GltfBuffer>,
    #[serde(default)]
    materials: Vec<GltfMaterial>,
    #[serde(default)]
    textures: Vec<GltfTexture>,
    #[serde(default)]
    images: Vec<GltfImage>,
}

#[derive(Default, Deserialize)]
struct GltfAsset {
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct GltfScene {
    #[serde(default)]
    nodes: Vec<usize>,
}

#[derive(Deserialize)]
struct GltfNode {
    #[serde(default)]
    mesh: Option<usize>,
    #[serde(default)]
    children: Vec<usize>,
    #[serde(default)]
    matrix: Option<[f32; 16]>,
    #[serde(default)]
    translation: Option<[f32; 3]>,
    #[serde(default)]
    rotation: Option<[f32; 4]>,
    #[serde(default)]
    scale: Option<[f32; 3]>,
}

#[derive(Deserialize)]
struct GltfMesh {
    #[serde(default)]
    primitives: Vec<GltfPrimitive>,
}

#[derive(Deserialize)]
struct GltfPrimitive {
    attributes: GltfAttributes,
    #[serde(default)]
    indices: Option<usize>,
    #[serde(default)]
    material: Option<usize>,
    #[serde(default)]
    mode: Option<u32>,
}

#[derive(Deserialize)]
struct GltfAttributes {
    #[serde(rename = "POSITION")]
    position: Option<usize>,
    #[serde(rename = "NORMAL")]
    normal: Option<usize>,
    #[serde(rename = "TEXCOORD_0")]
    texcoord_0: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAccessor {
    #[serde(default)]
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    count: usize,
    #[serde(rename = "type")]
    accessor_type: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfBufferView {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    #[serde(default)]
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfBuffer {
    byte_length: usize,
    #[serde(default)]
    uri: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfMaterial {
    #[serde(default)]
    pbr_metallic_roughness: Option<GltfPbrMetallicRoughness>,
    #[serde(default)]
    emissive_factor: Option<[f32; 3]>,
    #[serde(default)]
    alpha_mode: Option<String>,
    #[serde(default)]
    alpha_cutoff: Option<f32>,
    #[serde(default)]
    double_sided: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfPbrMetallicRoughness {
    #[serde(default)]
    base_color_factor: Option<[f32; 4]>,
    #[serde(default)]
    base_color_texture: Option<GltfTextureInfo>,
    #[serde(default)]
    metallic_factor: Option<f32>,
    #[serde(default)]
    roughness_factor: Option<f32>,
}

#[derive(Deserialize)]
struct GltfTextureInfo {
    index: usize,
}

#[derive(Deserialize)]
struct GltfTexture {
    #[serde(default)]
    source: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfImage {
    #[serde(default)]
    buffer_view: Option<usize>,
    #[serde(default)]
    mime_type: Option<String>,
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset.checked_add(4).ok_or("GLB offset overflow")?)
        .ok_or("unexpected EOF reading u32")?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_f32_le(bytes: &[u8], offset: usize) -> Result<f32, String> {
    let slice = bytes
        .get(offset..offset.checked_add(4).ok_or("buffer offset overflow")?)
        .ok_or("unexpected EOF reading f32")?;
    let val = f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
    if !val.is_finite() {
        return Err("glTF vertex attribute contains non-finite float".into());
    }
    Ok(val)
}

/// Parses a binary `.glb` buffer (glTF 2.0) with strict bounds checking and zero panics.
pub fn load_glb_bytes(bytes: &[u8]) -> Result<LoadedGltfModel, String> {
    if bytes.len() < 12 {
        return Err("GLB input shorter than 12-byte header".into());
    }
    if bytes.len() > MAX_GLB_BYTES {
        return Err(format!(
            "GLB input {} bytes exceeds limit {} bytes",
            bytes.len(),
            MAX_GLB_BYTES
        ));
    }

    let magic = read_u32_le(bytes, 0)?;
    if magic != GLB_MAGIC {
        return Err(format!("invalid GLB magic 0x{magic:08x} (expected glTF)"));
    }
    let version = read_u32_le(bytes, 4)?;
    if version != GLB_VERSION_2 {
        return Err(format!(
            "unsupported GLB version {version} (only glTF 2.0 supported)"
        ));
    }
    let total_len = read_u32_le(bytes, 8)? as usize;
    if total_len < 20 || total_len > bytes.len() {
        return Err(format!(
            "GLB header length {total_len} out of bounds for {} input bytes",
            bytes.len()
        ));
    }

    let mut cursor = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: Option<&[u8]> = None;

    while cursor < total_len {
        let header_end = cursor
            .checked_add(8)
            .ok_or("GLB chunk header offset overflow")?;
        if header_end > total_len {
            return Err("truncated GLB chunk header".into());
        }
        let chunk_len = read_u32_le(bytes, cursor)? as usize;
        let chunk_type = read_u32_le(bytes, cursor + 4)?;
        let data_start = header_end;
        let data_end = data_start
            .checked_add(chunk_len)
            .ok_or("GLB chunk length overflow")?;
        if data_end > total_len {
            return Err(format!(
                "GLB chunk length {chunk_len} extends past declared total length {total_len}"
            ));
        }
        let chunk_data = &bytes[data_start..data_end];
        match chunk_type {
            CHUNK_TYPE_JSON => {
                if json_chunk.is_some() {
                    return Err("duplicate JSON chunk in GLB".into());
                }
                if chunk_len > MAX_JSON_BYTES {
                    return Err("GLB JSON chunk exceeds size limit".into());
                }
                json_chunk = Some(chunk_data);
            }
            CHUNK_TYPE_BIN if bin_chunk.is_none() => {
                bin_chunk = Some(chunk_data);
            }
            _ => {}
        }
        cursor = data_end;
    }

    let json_bytes = json_chunk.ok_or("GLB missing required JSON chunk")?;
    let json_str = std::str::from_utf8(json_bytes)
        .map_err(|e| format!("GLB JSON chunk is not valid UTF-8: {e}"))?;
    let root: GltfRoot =
        serde_json::from_str(json_str).map_err(|e| format!("invalid glTF JSON: {e}"))?;

    let mut buffers: Vec<Vec<u8>> = Vec::with_capacity(root.buffers.len());
    for (idx, buf_desc) in root.buffers.iter().enumerate() {
        if idx == 0 && buf_desc.uri.is_none() {
            let bin = bin_chunk.ok_or("glTF buffer 0 references missing BIN chunk")?;
            if buf_desc.byte_length > bin.len() {
                return Err(format!(
                    "glTF buffer 0 byteLength {} exceeds BIN chunk length {}",
                    buf_desc.byte_length,
                    bin.len()
                ));
            }
            buffers.push(bin[..buf_desc.byte_length].to_vec());
        } else if let Some(uri) = &buf_desc.uri {
            let decoded = decode_data_uri(uri)?;
            if buf_desc.byte_length > decoded.len() {
                return Err(format!(
                    "glTF buffer {idx} byteLength {} exceeds decoded data URI length {}",
                    buf_desc.byte_length,
                    decoded.len()
                ));
            }
            buffers.push(decoded[..buf_desc.byte_length].to_vec());
        } else {
            return Err(format!("glTF buffer {idx} has neither BIN chunk nor URI"));
        }
    }

    build_loaded_model(&root, &buffers)
}

/// Loads a `.glb` or `.gltf` asset from disk with strict bounds checking and safe relative buffer resolution.
pub fn load_gltf_file(path: &Path) -> Result<LoadedGltfModel, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("cannot stat glTF file `{}`: {e}", path.display()))?;
    if meta.len() as usize > MAX_GLB_BYTES {
        return Err(format!(
            "glTF file `{}` exceeds {} byte limit",
            path.display(),
            MAX_GLB_BYTES
        ));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| format!("cannot read glTF file `{}`: {e}", path.display()))?;
    if bytes.len() >= 4 && read_u32_le(&bytes, 0).ok() == Some(GLB_MAGIC) {
        return load_glb_bytes(&bytes);
    }
    if bytes.len() > MAX_JSON_BYTES {
        return Err("glTF JSON file exceeds size limit".into());
    }
    let json_str =
        std::str::from_utf8(&bytes).map_err(|e| format!("glTF file is not valid UTF-8: {e}"))?;
    let root: GltfRoot =
        serde_json::from_str(json_str).map_err(|e| format!("invalid glTF JSON: {e}"))?;

    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut buffers = Vec::with_capacity(root.buffers.len());
    for (idx, buf_desc) in root.buffers.iter().enumerate() {
        let uri = buf_desc
            .uri
            .as_deref()
            .ok_or_else(|| format!("glTF buffer {idx} missing uri"))?;
        let data = if uri.starts_with("data:") {
            decode_data_uri(uri)?
        } else {
            if uri.contains("..")
                || uri.starts_with('/')
                || uri.starts_with('\\')
                || uri.contains(':')
            {
                return Err(format!("unsafe relative buffer URI `{uri}` rejected"));
            }
            let buf_path = base_dir.join(uri);
            let bmeta = std::fs::metadata(&buf_path)
                .map_err(|e| format!("cannot stat buffer `{}`: {e}", buf_path.display()))?;
            if bmeta.len() as usize > MAX_GLB_BYTES {
                return Err(format!(
                    "buffer `{}` exceeds size limit",
                    buf_path.display()
                ));
            }
            std::fs::read(&buf_path)
                .map_err(|e| format!("cannot read buffer `{}`: {e}", buf_path.display()))?
        };
        if buf_desc.byte_length > data.len() {
            return Err(format!(
                "glTF buffer {idx} byteLength {} exceeds actual length {}",
                buf_desc.byte_length,
                data.len()
            ));
        }
        buffers.push(data[..buf_desc.byte_length].to_vec());
    }
    build_loaded_model(&root, &buffers)
}

fn decode_data_uri(uri: &str) -> Result<Vec<u8>, String> {
    let Some((_, payload)) = uri.split_once(";base64,") else {
        return Err("only base64 data URIs are supported in glTF".into());
    };
    base64_decode(payload)
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("invalid base64 byte in glTF data URI".into()),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn accessor_slice<'a>(
    root: &GltfRoot,
    buffers: &'a [Vec<u8>],
    accessor_idx: usize,
    expected_type: &str,
    allowed_components: &[u32],
) -> Result<(&'a [u8], usize, usize, u32, usize), String> {
    let acc = root
        .accessors
        .get(accessor_idx)
        .ok_or_else(|| format!("accessor index {accessor_idx} out of bounds"))?;
    if acc.accessor_type != expected_type {
        return Err(format!(
            "accessor {accessor_idx} has type `{}` (expected `{expected_type}`)",
            acc.accessor_type
        ));
    }
    if !allowed_components.contains(&acc.component_type) {
        return Err(format!(
            "accessor {accessor_idx} has unsupported componentType {}",
            acc.component_type
        ));
    }
    let bv_idx = acc
        .buffer_view
        .ok_or_else(|| format!("accessor {accessor_idx} missing bufferView"))?;
    let bv = root
        .buffer_views
        .get(bv_idx)
        .ok_or_else(|| format!("bufferView index {bv_idx} out of bounds"))?;
    let buf = buffers
        .get(bv.buffer)
        .ok_or_else(|| format!("buffer index {} out of bounds", bv.buffer))?;

    let elem_size = component_byte_size(acc.component_type)? * type_component_count(expected_type)?;
    let stride = bv.byte_stride.unwrap_or(elem_size);
    if stride < elem_size {
        return Err(format!(
            "bufferView {bv_idx} byteStride {stride} smaller than element size {elem_size}"
        ));
    }

    let bv_end = bv
        .byte_offset
        .checked_add(bv.byte_length)
        .ok_or("bufferView offset overflow")?;
    if bv_end > buf.len() {
        return Err(format!(
            "bufferView {bv_idx} range {}..{bv_end} exceeds buffer length {}",
            bv.byte_offset,
            buf.len()
        ));
    }
    let start = bv
        .byte_offset
        .checked_add(acc.byte_offset)
        .ok_or("accessor offset overflow")?;
    if acc.count > 0 {
        let last_elem_offset = (acc.count - 1)
            .checked_mul(stride)
            .and_then(|o| o.checked_add(elem_size))
            .ok_or("accessor byte span overflow")?;
        let end = start
            .checked_add(last_elem_offset)
            .ok_or("accessor end overflow")?;
        if end > bv_end {
            return Err(format!(
                "accessor {accessor_idx} span {start}..{end} exceeds bufferView end {bv_end}"
            ));
        }
    }
    Ok((buf, start, stride, acc.component_type, acc.count))
}

fn component_byte_size(component_type: u32) -> Result<usize, String> {
    match component_type {
        COMPONENT_UNSIGNED_BYTE => Ok(1),
        COMPONENT_UNSIGNED_SHORT => Ok(2),
        COMPONENT_UNSIGNED_INT | COMPONENT_FLOAT => Ok(4),
        other => Err(format!("unsupported glTF componentType {other}")),
    }
}

fn type_component_count(ty: &str) -> Result<usize, String> {
    match ty {
        "SCALAR" => Ok(1),
        "VEC2" => Ok(2),
        "VEC3" => Ok(3),
        "VEC4" => Ok(4),
        other => Err(format!("unsupported glTF accessor type `{other}`")),
    }
}

fn decode_material(
    root: &GltfRoot,
    buffers: &[Vec<u8>],
    mat_idx: Option<usize>,
) -> GltfMaterialData {
    let Some(idx) = mat_idx else {
        return GltfMaterialData::default();
    };
    let Some(mat) = root.materials.get(idx) else {
        return GltfMaterialData::default();
    };
    let mut out = GltfMaterialData::default();
    if let Some(pbr) = &mat.pbr_metallic_roughness {
        if let Some(c) = pbr.base_color_factor
            && c.iter().all(|v| v.is_finite())
        {
            out.base_color_factor = c;
        }
        if let Some(m) = pbr.metallic_factor
            && m.is_finite()
        {
            out.metallic_factor = m.clamp(0.0, 1.0);
        }
        if let Some(r) = pbr.roughness_factor
            && r.is_finite()
        {
            out.roughness_factor = r.clamp(0.04, 1.0);
        }
        if let Some(tex_info) = &pbr.base_color_texture {
            out.base_color_rgba = decode_texture_png(root, buffers, tex_info.index);
        }
    }
    if let Some(e) = mat.emissive_factor
        && e.iter().all(|v| v.is_finite())
    {
        out.emissive_factor = e;
    }
    if mat.alpha_mode.as_deref() == Some("MASK")
        && let Some(c) = mat.alpha_cutoff
        && c.is_finite()
    {
        out.alpha_cutoff = c.clamp(0.0, 1.0);
    }
    out.double_sided = mat.double_sided.unwrap_or(false);
    out
}

fn decode_texture_png(
    root: &GltfRoot,
    buffers: &[Vec<u8>],
    texture_idx: usize,
) -> Option<(u32, u32, Vec<u8>)> {
    let tex = root.textures.get(texture_idx)?;
    let img = root.images.get(tex.source?)?;
    if let Some(mime) = img.mime_type.as_deref()
        && mime != "image/png"
    {
        return None;
    }
    let bv = root.buffer_views.get(img.buffer_view?)?;
    let buf = buffers.get(bv.buffer)?;
    let end = bv.byte_offset.checked_add(bv.byte_length)?;
    let png_bytes = buf.get(bv.byte_offset..end)?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let buf_size = reader.output_buffer_size()?;
    let mut raw = vec![0u8; buf_size];
    let frame = reader.next_frame(&mut raw).ok()?;
    let bytes = &raw[..frame.buffer_size()];
    let rgba = match frame.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for px in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for &g in bytes {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for px in bytes.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        _ => return None,
    };
    Some((w, h, rgba))
}

fn node_local_matrix(node: &GltfNode) -> Result<Mat4, String> {
    if let Some(m) = node.matrix {
        if !m.iter().all(|v| v.is_finite()) {
            return Err("glTF node matrix contains non-finite values".into());
        }
        return Ok(Mat4::from_cols_array(&m));
    }
    let t = node.translation.unwrap_or([0.0, 0.0, 0.0]);
    let r = node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let s = node.scale.unwrap_or([1.0, 1.0, 1.0]);
    if !t.iter().all(|v| v.is_finite())
        || !r.iter().all(|v| v.is_finite())
        || !s.iter().all(|v| v.is_finite())
    {
        return Err("glTF node TRS contains non-finite values".into());
    }
    let q = Quat::from_xyzw(r[0], r[1], r[2], r[3]);
    let q_norm = if q.length_squared() > 1e-8 {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    Ok(Mat4::from_scale_rotation_translation(
        Vec3::from_array(s),
        q_norm,
        Vec3::from_array(t),
    ))
}

/// Converts glTF Y-up (+X right, +Y up, +Z toward viewer) into composition 3D coordinates
/// (+X right, +Y down, +Z away from viewer) via a proper 180-degree X rotation (`det = +1`).
fn gltf_to_comp_basis() -> Mat4 {
    Mat4::from_diagonal(glam::Vec4::new(1.0, -1.0, -1.0, 1.0))
}

fn build_loaded_model(root: &GltfRoot, buffers: &[Vec<u8>]) -> Result<LoadedGltfModel, String> {
    if !root.asset.version.is_empty() && !root.asset.version.starts_with('2') {
        return Err(format!(
            "unsupported glTF asset.version `{}` (expected 2.x)",
            root.asset.version
        ));
    }

    let mut total_verts = 0usize;
    let mut total_indices = 0usize;
    let mut primitives = Vec::new();
    let basis = gltf_to_comp_basis();

    let root_nodes: Vec<usize> = if !root.scenes.is_empty() {
        let scene_idx = root.scene.unwrap_or(0);
        let scene = root
            .scenes
            .get(scene_idx)
            .ok_or_else(|| format!("scene index {scene_idx} out of bounds"))?;
        scene.nodes.clone()
    } else if !root.nodes.is_empty() {
        let mut children_set = HashSet::new();
        for node in &root.nodes {
            for &c in &node.children {
                children_set.insert(c);
            }
        }
        (0..root.nodes.len())
            .filter(|i| !children_set.contains(i))
            .collect()
    } else {
        Vec::new()
    };

    if root_nodes.is_empty() && !root.meshes.is_empty() {
        // Fallback for bare mesh-only glTF without scene/node list.
        for mesh_idx in 0..root.meshes.len() {
            extract_mesh_primitives(
                root,
                buffers,
                mesh_idx,
                basis,
                &mut total_verts,
                &mut total_indices,
                &mut primitives,
            )?;
        }
    } else {
        let mut stack_visited = HashSet::new();
        for node_idx in root_nodes {
            walk_node(
                root,
                buffers,
                node_idx,
                basis,
                0,
                &mut stack_visited,
                &mut total_verts,
                &mut total_indices,
                &mut primitives,
            )?;
        }
    }

    if primitives.is_empty() {
        return Err("glTF asset contains no renderable triangle primitives".into());
    }

    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for prim in &primitives {
        for v in &prim.vertices {
            let p = prim
                .node_matrix
                .transform_point3(Vec3::from_array(v.position));
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }

    Ok(LoadedGltfModel {
        primitives,
        bounds_min: lo.to_array(),
        bounds_max: hi.to_array(),
    })
}

#[allow(clippy::too_many_arguments)]
fn walk_node(
    root: &GltfRoot,
    buffers: &[Vec<u8>],
    node_idx: usize,
    parent_mat: Mat4,
    depth: usize,
    visited: &mut HashSet<usize>,
    total_verts: &mut usize,
    total_indices: &mut usize,
    out: &mut Vec<GltfPrimitiveData>,
) -> Result<(), String> {
    if depth >= MAX_NODE_DEPTH {
        return Err(format!(
            "glTF node hierarchy exceeds max depth {MAX_NODE_DEPTH}"
        ));
    }
    if !visited.insert(node_idx) {
        return Err(format!("cyclic glTF node hierarchy at node {node_idx}"));
    }
    let node = root
        .nodes
        .get(node_idx)
        .ok_or_else(|| format!("node index {node_idx} out of bounds"))?;
    let world_mat = parent_mat * node_local_matrix(node)?;

    if let Some(mesh_idx) = node.mesh {
        extract_mesh_primitives(
            root,
            buffers,
            mesh_idx,
            world_mat,
            total_verts,
            total_indices,
            out,
        )?;
    }
    for &child in &node.children {
        walk_node(
            root,
            buffers,
            child,
            world_mat,
            depth + 1,
            visited,
            total_verts,
            total_indices,
            out,
        )?;
    }
    visited.remove(&node_idx);
    Ok(())
}

fn extract_mesh_primitives(
    root: &GltfRoot,
    buffers: &[Vec<u8>],
    mesh_idx: usize,
    node_matrix: Mat4,
    total_verts: &mut usize,
    total_indices: &mut usize,
    out: &mut Vec<GltfPrimitiveData>,
) -> Result<(), String> {
    let mesh = root
        .meshes
        .get(mesh_idx)
        .ok_or_else(|| format!("mesh index {mesh_idx} out of bounds"))?;

    for prim in &mesh.primitives {
        // Default glTF primitive mode is 4 (TRIANGLES).
        let mode = prim.mode.unwrap_or(4);
        if mode != 4 {
            continue;
        }
        let pos_acc = prim
            .attributes
            .position
            .ok_or("glTF primitive missing required POSITION attribute")?;
        let (pos_buf, pos_start, pos_stride, _, vcount) =
            accessor_slice(root, buffers, pos_acc, "VEC3", &[COMPONENT_FLOAT])?;
        if vcount == 0 {
            continue;
        }
        *total_verts = total_verts
            .checked_add(vcount)
            .ok_or("glTF vertex count overflow")?;
        if *total_verts > MAX_TOTAL_VERTICES {
            return Err(format!(
                "glTF vertex count {} exceeds limit {MAX_TOTAL_VERTICES}",
                *total_verts
            ));
        }

        let mut positions = Vec::with_capacity(vcount);
        for i in 0..vcount {
            let off = pos_start + i * pos_stride;
            positions.push([
                read_f32_le(pos_buf, off)?,
                read_f32_le(pos_buf, off + 4)?,
                read_f32_le(pos_buf, off + 8)?,
            ]);
        }

        let mut normals: Option<Vec<[f32; 3]>> = None;
        if let Some(norm_acc) = prim.attributes.normal {
            let (nbuf, nstart, nstride, _, ncount) =
                accessor_slice(root, buffers, norm_acc, "VEC3", &[COMPONENT_FLOAT])?;
            if ncount != vcount {
                return Err(format!(
                    "NORMAL count {ncount} does not match POSITION count {vcount}"
                ));
            }
            let mut list = Vec::with_capacity(vcount);
            for i in 0..vcount {
                let off = nstart + i * nstride;
                let n = Vec3::new(
                    read_f32_le(nbuf, off)?,
                    read_f32_le(nbuf, off + 4)?,
                    read_f32_le(nbuf, off + 8)?,
                )
                .normalize_or(Vec3::Y);
                list.push(n.to_array());
            }
            normals = Some(list);
        }

        let mut uvs: Vec<[f32; 2]> = vec![[0.0, 0.0]; vcount];
        if let Some(uv_acc) = prim.attributes.texcoord_0 {
            let (ubuf, ustart, ustride, _, ucount) =
                accessor_slice(root, buffers, uv_acc, "VEC2", &[COMPONENT_FLOAT])?;
            if ucount != vcount {
                return Err(format!(
                    "TEXCOORD_0 count {ucount} does not match POSITION count {vcount}"
                ));
            }
            for (i, uv_slot) in uvs.iter_mut().enumerate() {
                let off = ustart + i * ustride;
                *uv_slot = [read_f32_le(ubuf, off)?, read_f32_le(ubuf, off + 4)?];
            }
        }

        let indices: Vec<u32> = if let Some(idx_acc) = prim.indices {
            let (ibuf, istart, istride, comp, icount) = accessor_slice(
                root,
                buffers,
                idx_acc,
                "SCALAR",
                &[
                    COMPONENT_UNSIGNED_BYTE,
                    COMPONENT_UNSIGNED_SHORT,
                    COMPONENT_UNSIGNED_INT,
                ],
            )?;
            *total_indices = total_indices
                .checked_add(icount)
                .ok_or("glTF index count overflow")?;
            if *total_indices > MAX_TOTAL_INDICES {
                return Err(format!(
                    "glTF index count {} exceeds limit {MAX_TOTAL_INDICES}",
                    *total_indices
                ));
            }
            let mut list = Vec::with_capacity(icount);
            for i in 0..icount {
                let off = istart + i * istride;
                let idx_val = match comp {
                    COMPONENT_UNSIGNED_BYTE => {
                        u32::from(*ibuf.get(off).ok_or("index byte out of bounds")?)
                    }
                    COMPONENT_UNSIGNED_SHORT => {
                        let s = ibuf.get(off..off + 2).ok_or("index u16 out of bounds")?;
                        u32::from(u16::from_le_bytes([s[0], s[1]]))
                    }
                    COMPONENT_UNSIGNED_INT => read_u32_le(ibuf, off)?,
                    _ => return Err("unsupported index component type".into()),
                };
                if idx_val as usize >= vcount {
                    return Err(format!(
                        "glTF index {idx_val} out of bounds for {vcount} vertices"
                    ));
                }
                list.push(idx_val);
            }
            list
        } else {
            *total_indices = total_indices
                .checked_add(vcount)
                .ok_or("glTF index count overflow")?;
            if *total_indices > MAX_TOTAL_INDICES {
                return Err("glTF index count exceeds limit".into());
            }
            (0..vcount as u32).collect()
        };

        let resolved_normals =
            normals.unwrap_or_else(|| compute_smooth_normals(&positions, &indices));
        let mut vertices = Vec::with_capacity(vcount);
        for i in 0..vcount {
            vertices.push(PbrVertex {
                position: positions[i],
                normal: resolved_normals[i],
                uv: uvs[i],
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }

        let material = decode_material(root, buffers, prim.material);
        out.push(GltfPrimitiveData {
            vertices,
            indices,
            node_matrix,
            material,
        });
    }
    Ok(())
}

fn compute_smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut accum = vec![Vec3::ZERO; positions.len()];
    for tri in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let p0 = Vec3::from_array(positions[i0]);
        let p1 = Vec3::from_array(positions[i1]);
        let p2 = Vec3::from_array(positions[i2]);
        let n = (p1 - p0).cross(p2 - p0);
        accum[i0] += n;
        accum[i1] += n;
        accum[i2] += n;
    }
    accum
        .into_iter()
        .map(|n| n.normalize_or(Vec3::Y).to_array())
        .collect()
}

/// Builds a spec-compliant glTF 2.0 `.glb` binary asset from raw vertices, indices, and PBR factors.
pub fn build_procedural_glb(
    vertices: &[PbrVertex],
    indices: &[u32],
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
) -> Vec<u8> {
    let mut bin = Vec::new();

    // BufferView 0: POSITION (VEC3 f32)
    let pos_off = bin.len();
    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    for v in vertices {
        for k in 0..3 {
            min_p[k] = min_p[k].min(v.position[k]);
            max_p[k] = max_p[k].max(v.position[k]);
            bin.extend_from_slice(&v.position[k].to_le_bytes());
        }
    }
    if vertices.is_empty() {
        min_p = [0.0; 3];
        max_p = [0.0; 3];
    }
    let pos_len = bin.len() - pos_off;

    // BufferView 1: NORMAL (VEC3 f32)
    let norm_off = bin.len();
    for v in vertices {
        for f in v.normal {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let norm_len = bin.len() - norm_off;

    // BufferView 2: TEXCOORD_0 (VEC2 f32)
    let uv_off = bin.len();
    for v in vertices {
        for f in v.uv {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let uv_len = bin.len() - uv_off;

    // BufferView 3: INDICES (SCALAR u32)
    let idx_off = bin.len();
    for &idx in indices {
        bin.extend_from_slice(&idx.to_le_bytes());
    }
    let idx_len = bin.len() - idx_off;

    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }

    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3,"material":0}}]}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[{},{},{},{}],"metallicFactor":{},"roughnessFactor":{}}}}}],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},{{"bufferView":1,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":2,"componentType":5126,"count":{},"type":"VEC2"}},{{"bufferView":3,"componentType":5125,"count":{},"type":"SCALAR"}}]}}"#,
        base_color[0],
        base_color[1],
        base_color[2],
        base_color[3],
        metallic,
        roughness,
        bin.len(),
        pos_off,
        pos_len,
        norm_off,
        norm_len,
        uv_off,
        uv_len,
        idx_off,
        idx_len,
        vertices.len(),
        min_p[0],
        min_p[1],
        min_p[2],
        max_p[0],
        max_p[1],
        max_p[2],
        vertices.len(),
        vertices.len(),
        indices.len()
    );

    let mut json_bytes = json.into_bytes();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    glb.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());

    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&CHUNK_TYPE_JSON.to_le_bytes());
    glb.extend_from_slice(&json_bytes);

    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&CHUNK_TYPE_BIN.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

/// Generates a closed watertight unit-normal procedural cube centered at origin with side `2 * half`.
pub fn procedural_cube(half: f32) -> (Vec<PbrVertex>, Vec<u32>) {
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [
                [-half, -half, half],
                [half, -half, half],
                [half, half, half],
                [-half, half, half],
            ],
        ),
        (
            [0.0, 0.0, -1.0],
            [
                [half, -half, -half],
                [-half, -half, -half],
                [-half, half, -half],
                [half, half, -half],
            ],
        ),
        (
            [1.0, 0.0, 0.0],
            [
                [half, -half, half],
                [half, -half, -half],
                [half, half, -half],
                [half, half, half],
            ],
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                [-half, -half, -half],
                [-half, -half, half],
                [-half, half, half],
                [-half, half, -half],
            ],
        ),
        (
            [0.0, 1.0, 0.0],
            [
                [-half, half, half],
                [half, half, half],
                [half, half, -half],
                [-half, half, -half],
            ],
        ),
        (
            [0.0, -1.0, 0.0],
            [
                [-half, -half, -half],
                [half, -half, -half],
                [half, -half, half],
                [-half, -half, half],
            ],
        ),
    ];
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut verts = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (normal, corners) in faces {
        let base = verts.len() as u32;
        for (c, uv) in corners.into_iter().zip(uvs) {
            verts.push(PbrVertex {
                position: c,
                normal,
                uv,
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (verts, indices)
}

/// Generates a procedural UV sphere with `rings * sectors * 2` triangles (e.g. `160 x 160` = 51,200 tris).
pub fn procedural_uv_sphere(radius: f32, rings: u32, sectors: u32) -> (Vec<PbrVertex>, Vec<u32>) {
    let rings = rings.max(3);
    let sectors = sectors.max(3);
    let mut verts = Vec::with_capacity(((rings + 1) * (sectors + 1)) as usize);
    let mut indices = Vec::with_capacity((rings * sectors * 6) as usize);

    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        let phi = v * std::f32::consts::PI;
        let sin_phi = phi.sin();
        let cos_phi = phi.cos();
        for s in 0..=sectors {
            let u = s as f32 / sectors as f32;
            let theta = u * std::f32::consts::TAU;
            let nx = sin_phi * theta.cos();
            let ny = cos_phi;
            let nz = sin_phi * theta.sin();
            verts.push(PbrVertex {
                position: [nx * radius, ny * radius, nz * radius],
                normal: [nx, ny, nz],
                uv: [u, v],
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }
    }

    let stride = sectors + 1;
    for r in 0..rings {
        for s in 0..sectors {
            let a = r * stride + s;
            let b = a + 1;
            let c = (r + 1) * stride + s;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    (verts, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_glb_cube_and_50k_sphere_roundtrip_cleanly() {
        let (cube_v, cube_i) = procedural_cube(40.0);
        let glb = build_procedural_glb(&cube_v, &cube_i, [0.8, 0.2, 0.15, 1.0], 0.4, 0.3);
        let loaded = load_glb_bytes(&glb).expect("load procedural cube GLB");
        assert_eq!(loaded.primitives.len(), 1);
        assert_eq!(loaded.triangle_count(), 12);
        assert!((loaded.primitives[0].material.metallic_factor - 0.4).abs() < 1e-5);
        assert!((loaded.primitives[0].material.roughness_factor - 0.3).abs() < 1e-5);

        // 50k+ triangle sphere round-trip.
        let (sph_v, sph_i) = procedural_uv_sphere(60.0, 160, 160);
        let glb_50k = build_procedural_glb(&sph_v, &sph_i, [0.9, 0.9, 0.92, 1.0], 0.85, 0.2);
        let loaded_50k = load_glb_bytes(&glb_50k).expect("load 50k sphere GLB");
        assert!(loaded_50k.triangle_count() >= 50_000);
    }

    #[test]
    fn malformed_truncated_and_cyclic_glb_inputs_return_err_without_panicking() {
        // Empty, short, bad magic, wrong version.
        assert!(load_glb_bytes(&[]).is_err());
        assert!(load_glb_bytes(b"glTF").is_err());
        assert!(load_glb_bytes(&[0u8; 32]).is_err());

        // Valid magic, version 1 (unsupported).
        let mut bad_ver = vec![0u8; 24];
        bad_ver[0..4].copy_from_slice(&GLB_MAGIC.to_le_bytes());
        bad_ver[4..8].copy_from_slice(&1u32.to_le_bytes());
        bad_ver[8..12].copy_from_slice(&24u32.to_le_bytes());
        assert!(load_glb_bytes(&bad_ver).is_err());

        // Truncated real GLB at every prefix length.
        let (cube_v, cube_i) = procedural_cube(10.0);
        let valid = build_procedural_glb(&cube_v, &cube_i, [1.0; 4], 0.0, 0.5);
        for cut in [0, 1, 11, 12, 19, 20, 40, valid.len() - 1] {
            assert!(
                load_glb_bytes(&valid[..cut]).is_err(),
                "truncated GLB at {cut} bytes must fail cleanly"
            );
        }

        // Declared chunk length overflow (u32::MAX).
        let mut huge_chunk = valid.clone();
        huge_chunk[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(load_glb_bytes(&huge_chunk).is_err());

        // Cyclic node hierarchy.
        let cyclic_json = br#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"children":[1]},{"children":[0]}]}"#;
        let mut padded = cyclic_json.to_vec();
        while !padded.len().is_multiple_of(4) {
            padded.push(b' ');
        }
        let total = 12 + 8 + padded.len();
        let mut cyclic_glb = Vec::new();
        cyclic_glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        cyclic_glb.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
        cyclic_glb.extend_from_slice(&(total as u32).to_le_bytes());
        cyclic_glb.extend_from_slice(&(padded.len() as u32).to_le_bytes());
        cyclic_glb.extend_from_slice(&CHUNK_TYPE_JSON.to_le_bytes());
        cyclic_glb.extend_from_slice(&padded);
        assert!(load_glb_bytes(&cyclic_glb).is_err());

        // Out-of-bounds vertex index in BIN chunk.
        let mut oob = valid.clone();
        let last = oob.len();
        oob[last - 4..last].copy_from_slice(&9999u32.to_le_bytes());
        assert!(load_glb_bytes(&oob).is_err());

        // NaN vertex coordinate in BIN chunk.
        let mut nan_glb = valid;
        // Find BIN chunk start after JSON chunk.
        let json_len =
            u32::from_le_bytes([nan_glb[12], nan_glb[13], nan_glb[14], nan_glb[15]]) as usize;
        let bin_data_start = 12 + 8 + json_len + 8;
        nan_glb[bin_data_start..bin_data_start + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(load_glb_bytes(&nan_glb).is_err());
    }
}
