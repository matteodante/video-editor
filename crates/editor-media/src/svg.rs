//! Safe, offline SVG probing and CPU rasterization into straight-alpha RGBA8.
//!
//! Security & resource bounds enforced before and during rasterization:
//! - File reads are capped at [`MAX_SVG_FILE_BYTES`] (16 MiB).
//! - External file references and network loads are disabled (`resources_dir = None`,
//!   `resolve_string = None`). Embedded raster `data:` URIs are bounded by
//!   [`MAX_SVG_EMBEDDED_DATA_BYTES`] and nested SVG data URIs are refused.
//! - XML DTD entity declarations (`<!ENTITY`) and exponential `<use>` expansion bombs
//!   are rejected before `usvg` parses the document.
//! - Tree depth, total node count, filter primitive count, Gaussian blur sigma, and
//!   raster output dimensions/pixel count are strictly bounded.

use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

pub const MAX_SVG_FILE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SVG_EMBEDDED_DATA_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_SVG_DIM: u32 = 4096;
pub const MAX_SVG_PIXELS: u64 = 4096 * 4096;
pub const MAX_SVG_INTRINSIC_DIM: f32 = 65_536.0;
pub const MAX_SVG_NODES: usize = 50_000;
pub const MAX_SVG_DEPTH: u32 = 128;
pub const MAX_SVG_XML_ELEMENTS: usize = 100_000;
pub const MAX_SVG_FILTER_PRIMITIVES: usize = 64;
pub const MAX_SVG_FILTER_STD_DEV: f32 = 256.0;

fn read_bounded_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buf = Vec::new();
    file.by_ref()
        .take((MAX_SVG_FILE_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if buf.len() > MAX_SVG_FILE_BYTES {
        return Err(format!(
            "{}: SVG exceeds the {} MiB size limit",
            path.display(),
            MAX_SVG_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(buf)
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// Linear-time XML pre-screen that rejects DTD entity declarations, excessive XML element
/// counts, excessive tag nesting, and exponential `<use>` expansion bombs before `usvg` runs.
fn preflight_svg_xml(text: &str, label: &str) -> Result<(), String> {
    if contains_ascii_case_insensitive(text.as_bytes(), b"<!entity") {
        return Err(format!(
            "{label}: SVG DTD entity declarations are refused for security"
        ));
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut element_count = 0usize;

    // Stack of currently open elements: `(optional_id, own_children_weight, referenced_ids)`.
    struct Frame {
        id: Option<String>,
        weight: u64,
        refs: Vec<String>,
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut defs: HashMap<String, (u64, Vec<String>)> = HashMap::new();
    let mut top_refs: Vec<String> = Vec::new();

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            let Some(end) = text[i + 4..].find("-->") else {
                break;
            };
            i = i + 4 + end + 3;
            continue;
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            let Some(end) = text[i + 9..].find("]]>") else {
                break;
            };
            i = i + 9 + end + 3;
            continue;
        }
        if bytes[i..].starts_with(b"<?") || bytes[i..].starts_with(b"<!") {
            let Some(end) = text[i + 2..].find('>') else {
                break;
            };
            i = i + 2 + end + 1;
            continue;
        }
        // Find matching '>' outside quotes.
        let mut j = i + 1;
        let mut quote: Option<u8> = None;
        while j < bytes.len() {
            let b = bytes[j];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let inner = text[i + 1..j].trim();
        i = j + 1;
        if inner.is_empty() {
            continue;
        }
        if inner.starts_with('/') {
            depth = depth.saturating_sub(1);
            if let Some(frame) = stack.pop() {
                if let Some(id) = frame.id {
                    defs.insert(id, (frame.weight, frame.refs.clone()));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.weight = parent.weight.saturating_add(frame.weight);
                    parent.refs.extend(frame.refs);
                } else {
                    top_refs.extend(frame.refs);
                }
            }
            continue;
        }

        element_count += 1;
        if element_count > MAX_SVG_XML_ELEMENTS {
            return Err(format!(
                "{label}: SVG exceeds maximum XML element count ({MAX_SVG_XML_ELEMENTS})"
            ));
        }
        let self_closing = inner.ends_with('/');
        let tag_body = inner.trim_end_matches('/').trim();
        let tag_end = tag_body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(tag_body.len());
        let tag_name = tag_body[..tag_end]
            .rsplit(':')
            .next()
            .unwrap_or(&tag_body[..tag_end]);
        let attrs = &tag_body[tag_end..];

        let elem_id = extract_xml_attr(attrs, "id");
        let mut use_ref = None;
        if tag_name.eq_ignore_ascii_case("use")
            && let Some(href) =
                extract_xml_attr(attrs, "href").or_else(|| extract_xml_attr(attrs, "xlink:href"))
            && let Some(target) = href.trim().strip_prefix('#')
            && !target.is_empty()
        {
            use_ref = Some(target.to_owned());
        }

        if self_closing {
            let mut refs = Vec::new();
            if let Some(r) = use_ref {
                refs.push(r);
            }
            if let Some(id) = elem_id {
                defs.insert(id, (1, refs.clone()));
            }
            if let Some(parent) = stack.last_mut() {
                parent.weight = parent.weight.saturating_add(1);
                parent.refs.extend(refs);
            } else {
                top_refs.extend(refs);
            }
        } else {
            depth += 1;
            if depth > MAX_SVG_DEPTH as usize {
                return Err(format!(
                    "{label}: SVG exceeds maximum element nesting depth ({MAX_SVG_DEPTH})"
                ));
            }
            let mut refs = Vec::new();
            if let Some(r) = use_ref {
                refs.push(r);
            }
            stack.push(Frame {
                id: elem_id,
                weight: 1,
                refs,
            });
        }
    }
    while let Some(frame) = stack.pop() {
        if let Some(id) = frame.id {
            defs.insert(id, (frame.weight, frame.refs.clone()));
        }
        if let Some(parent) = stack.last_mut() {
            parent.weight = parent.weight.saturating_add(frame.weight);
            parent.refs.extend(frame.refs);
        } else {
            top_refs.extend(frame.refs);
        }
    }

    // Evaluate `<use>` expansion count with memoization and cycle guards.
    fn expanded_weight(
        id: &str,
        defs: &HashMap<String, (u64, Vec<String>)>,
        memo: &mut HashMap<String, u64>,
        visiting: &mut Vec<String>,
        limit: u64,
    ) -> Result<u64, ()> {
        if let Some(&cached) = memo.get(id) {
            return Ok(cached);
        }
        if visiting.iter().any(|v| v == id) {
            return Ok(1);
        }
        let Some((base, refs)) = defs.get(id) else {
            return Ok(1);
        };
        visiting.push(id.to_owned());
        let mut total = *base;
        for target in refs {
            let sub = expanded_weight(target, defs, memo, visiting, limit)?;
            total = total.saturating_add(sub);
            if total > limit {
                visiting.pop();
                return Err(());
            }
        }
        visiting.pop();
        memo.insert(id.to_owned(), total);
        Ok(total)
    }

    let limit = MAX_SVG_NODES as u64;
    let mut memo = HashMap::new();
    let mut visiting = Vec::new();
    let mut total_expanded = element_count as u64;
    for target in &top_refs {
        let added =
            expanded_weight(target, &defs, &mut memo, &mut visiting, limit).map_err(|()| {
                format!("{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})")
            })?;
        total_expanded = total_expanded.saturating_add(added);
        if total_expanded > limit {
            return Err(format!(
                "{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})"
            ));
        }
    }
    Ok(())
}

fn extract_xml_attr(attrs: &str, wanted: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val = &attrs[val_start..i];
        i += 1;
        if name.eq_ignore_ascii_case(wanted) {
            return Some(val.to_owned());
        }
    }
    None
}

fn audit_group(
    group: &usvg::Group,
    depth: u32,
    nodes: &mut usize,
    label: &str,
) -> Result<(), String> {
    if depth > MAX_SVG_DEPTH {
        return Err(format!(
            "{label}: SVG exceeds maximum nesting depth ({MAX_SVG_DEPTH})"
        ));
    }
    for filter in group.filters() {
        if filter.nodes().len() > MAX_SVG_FILTER_PRIMITIVES {
            return Err(format!(
                "{label}: SVG filter exceeds maximum primitive count ({MAX_SVG_FILTER_PRIMITIVES})"
            ));
        }
        for prim in filter.nodes() {
            match &prim.primitive {
                usvg::filtra_types::Primitive::GaussianBlur(blur)
                    if blur.std_dev_x > MAX_SVG_FILTER_STD_DEV
                        || blur.std_dev_y > MAX_SVG_FILTER_STD_DEV =>
                {
                    return Err(format!(
                        "{label}: SVG GaussianBlur stdDeviation exceeds safe limit ({MAX_SVG_FILTER_STD_DEV})"
                    ));
                }
                usvg::filtra_types::Primitive::DropShadow(ds)
                    if ds.std_dev_x > MAX_SVG_FILTER_STD_DEV
                        || ds.std_dev_y > MAX_SVG_FILTER_STD_DEV =>
                {
                    return Err(format!(
                        "{label}: SVG DropShadow stdDeviation exceeds safe limit ({MAX_SVG_FILTER_STD_DEV})"
                    ));
                }
                usvg::filtra_types::Primitive::Image(sub) => {
                    audit_group(sub, depth + 1, nodes, label)?;
                }
                _ => {}
            }
        }
    }
    if let Some(clip) = group.clip_path() {
        audit_group(clip.root(), depth + 1, nodes, label)?;
    }
    if let Some(mask) = group.mask() {
        audit_group(mask.root(), depth + 1, nodes, label)?;
    }
    for child in group.children() {
        *nodes += 1;
        if *nodes > MAX_SVG_NODES {
            return Err(format!(
                "{label}: SVG exceeds maximum node count ({MAX_SVG_NODES})"
            ));
        }
        if let usvg::Node::Group(sub) = child {
            audit_group(sub, depth + 1, nodes, label)?;
        }
    }
    Ok(())
}

fn parse_svg_bytes(bytes: &[u8], label: &str) -> Result<usvg::Tree, String> {
    if bytes.len() > MAX_SVG_FILE_BYTES {
        return Err(format!(
            "{label}: SVG exceeds the {} MiB size limit",
            MAX_SVG_FILE_BYTES / (1024 * 1024)
        ));
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| format!("{label}: SVG is not valid UTF-8"))?;
    preflight_svg_xml(text, label)?;

    let options = usvg::Options {
        resources_dir: None,
        max_depth: MAX_SVG_DEPTH,
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            resolve_data: Box::new(|mime: &str, data: Arc<Vec<u8>>, _, _| {
                if data.len() > MAX_SVG_EMBEDDED_DATA_BYTES {
                    return None;
                }
                match mime {
                    "image/png" => Some(usvg::ImageKind::PNG(data)),
                    "image/jpeg" | "image/jpg" => Some(usvg::ImageKind::JPEG(data)),
                    "image/gif" => Some(usvg::ImageKind::GIF(data)),
                    "image/webp" => Some(usvg::ImageKind::WEBP(data)),
                    _ => None,
                }
            }),
        },
    };
    let tree =
        usvg::Tree::from_str(text, &options, &resolvers).map_err(|e| format!("{label}: {e}"))?;

    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
        || w > MAX_SVG_INTRINSIC_DIM
        || h > MAX_SVG_INTRINSIC_DIM
    {
        return Err(format!(
            "{label}: SVG intrinsic size {w}x{h} is outside safe bounds (1..={MAX_SVG_INTRINSIC_DIM})"
        ));
    }
    let mut node_count = 0usize;
    audit_group(tree.root(), 0, &mut node_count, label)?;
    Ok(tree)
}

fn clamp_raster_dims(w_f: f64, h_f: f64) -> (u32, u32) {
    let mut scale = 1.0f64;
    let max_dim = f64::from(MAX_SVG_DIM);
    if w_f > max_dim || h_f > max_dim {
        scale = scale.min(max_dim / w_f).min(max_dim / h_f);
    }
    let pixels = (w_f * scale) * (h_f * scale);
    if pixels > MAX_SVG_PIXELS as f64 {
        scale *= (MAX_SVG_PIXELS as f64 / pixels).sqrt();
    }
    let w = ((w_f * scale).round() as u32).clamp(1, MAX_SVG_DIM);
    let h = ((h_f * scale).round() as u32).clamp(1, MAX_SVG_DIM);
    (w, h)
}

fn render_tree_straight_rgba8(
    tree: &usvg::Tree,
    out_w: u32,
    out_h: u32,
    label: &str,
) -> Result<(Vec<u8>, (u32, u32)), String> {
    let mut pixmap = tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| format!("{label}: failed to allocate {out_w}x{out_h} SVG pixmap"))?;
    let src = tree.size();
    let sx = out_w as f32 / src.width();
    let sy = out_h as f32 / src.height();
    let transform = tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(tree, transform, &mut pixmap.as_mut());

    // `tiny_skia::Pixmap` stores premultiplied RGBA8; `editor-gpu`'s `Picture::upload` expects
    // straight (unpremultiplied) RGBA8.
    let mut rgba = pixmap.take();
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            let a_u16 = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + a_u16 / 2) / a_u16).min(255) as u8;
        }
    }
    Ok((rgba, (out_w, out_h)))
}

/// Probes an SVG file's intrinsic `(width, height)` in pixels without rasterizing it.
pub fn probe_svg(path: &Path) -> Result<(u32, u32), String> {
    let label = path.display().to_string();
    let bytes = read_bounded_bytes(path)?;
    let tree = parse_svg_bytes(&bytes, &label)?;
    let size = tree.size();
    Ok((
        size.width().round().max(1.0) as u32,
        size.height().round().max(1.0) as u32,
    ))
}

/// Rasterizes an SVG at its intrinsic size (clamped to [`MAX_SVG_DIM`], preserving aspect ratio).
pub fn read_svg(path: &Path) -> Result<(Vec<u8>, (u32, u32)), String> {
    let label = path.display().to_string();
    let bytes = read_bounded_bytes(path)?;
    let tree = parse_svg_bytes(&bytes, &label)?;
    let src = tree.size();
    let (w, h) = clamp_raster_dims(f64::from(src.width()), f64::from(src.height()));
    render_tree_straight_rgba8(&tree, w, h, &label)
}

/// Rasterizes an SVG at a uniform scale large enough to cover `(target_w, target_h)` cleanly
/// (never smaller than intrinsic size, clamped to [`MAX_SVG_DIM`], preserving exact aspect ratio).
pub fn read_svg_for_target(
    path: &Path,
    target_w: u32,
    target_h: u32,
) -> Result<(Vec<u8>, (u32, u32)), String> {
    let label = path.display().to_string();
    let bytes = read_bounded_bytes(path)?;
    let tree = parse_svg_bytes(&bytes, &label)?;
    let src = tree.size();
    let (sw, sh) = (f64::from(src.width()), f64::from(src.height()));
    let scale = (f64::from(target_w.max(1)) / sw)
        .max(f64::from(target_h.max(1)) / sh)
        .max(1.0);
    let (w, h) = clamp_raster_dims(sw * scale, sh * scale);
    render_tree_straight_rgba8(&tree, w, h, &label)
}

/// Rasterizes an SVG scaled uniformly to fit inside `(max_w, max_h)` for media thumbnails.
pub fn read_svg_fitted(
    path: &Path,
    max_w: u32,
    max_h: u32,
) -> Result<(Vec<u8>, (u32, u32)), String> {
    let label = path.display().to_string();
    let bytes = read_bounded_bytes(path)?;
    let tree = parse_svg_bytes(&bytes, &label)?;
    let src = tree.size();
    let (sw, sh) = (f64::from(src.width()), f64::from(src.height()));
    let bw = f64::from(max_w.clamp(1, MAX_SVG_DIM));
    let bh = f64::from(max_h.clamp(1, MAX_SVG_DIM));
    let scale = (bw / sw).min(bh / sh);
    let (w, h) = clamp_raster_dims(sw * scale, sh * scale);
    render_tree_straight_rgba8(&tree, w, h, &label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_entity_bomb_use_bomb_huge_blur_and_external_file_refs() {
        let entity_bomb = br#"<!DOCTYPE svg [
            <!ENTITY a "xxxxxxxxxx">
            <!ENTITY b "&a;&a;&a;&a;&a;">
        ]><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
        let err = parse_svg_bytes(entity_bomb, "entity.svg").unwrap_err();
        assert!(err.contains("entity"), "{err}");

        // Exponential <use> bomb: 2^20 > 1_000_000 nodes from ~1 KB of XML.
        let mut bomb = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><rect id="u0" width="1" height="1"/>"#,
        );
        for level in 1..=20 {
            let prev = level - 1;
            bomb.push_str(&format!(
                r##"<g id="u{level}"><use href="#u{prev}"/><use href="#u{prev}"/></g>"##
            ));
        }
        bomb.push_str(r##"</defs><use href="#u20"/></svg>"##);
        let err = parse_svg_bytes(bomb.as_bytes(), "use-bomb.svg").unwrap_err();
        assert!(err.contains("<use>"), "{err}");

        let blur_bomb = br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">
            <defs><filter id="f"><feGaussianBlur stdDeviation="5000"/></filter></defs>
            <rect width="64" height="64" fill="red" filter="url(#f)"/>
        </svg>"#;
        let err = parse_svg_bytes(blur_bomb, "blur.svg").unwrap_err();
        assert!(err.contains("stdDeviation"), "{err}");

        // External file and network image references must be ignored (never read), leaving transparent canvas.
        let ext = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <image href="file:///etc/passwd" width="16" height="16"/>
            <image href="https://example.invalid/logo.png" width="16" height="16"/>
        </svg>"#;
        let tree = parse_svg_bytes(ext, "ext.svg").expect("external hrefs ignored safely");
        let (rgba, dim) = render_tree_straight_rgba8(&tree, 16, 16, "ext.svg").unwrap();
        assert_eq!(dim, (16, 16));
        assert!(
            rgba.iter().all(|&b| b == 0),
            "external refs must draw nothing"
        );
    }

    #[test]
    fn clamps_huge_intrinsic_dimensions_to_max_svg_dim() {
        let huge = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="10000">
            <rect width="20000" height="10000" fill="#0000ff"/>
        </svg>"##;
        let tree = parse_svg_bytes(huge, "huge.svg").expect("huge SVG parses");
        let (w, h) = clamp_raster_dims(
            f64::from(tree.size().width()),
            f64::from(tree.size().height()),
        );
        assert_eq!((w, h), (MAX_SVG_DIM, MAX_SVG_DIM / 2));
    }
}
