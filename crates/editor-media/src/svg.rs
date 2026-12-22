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
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

pub const SVG_TEXT_UNSUPPORTED_WARNING: &str = "SVG contains <text> elements, which are not rendered offline; convert text to paths/outlines before importing";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SvgProbeInfo {
    pub width: u32,
    pub height: u32,
    pub has_text: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct SvgPreflight {
    has_text: bool,
}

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
/// counts, excessive tag nesting, deep `<use>` chains, and exponential `<use>` expansion bombs
/// before `usvg` runs. Also reports whether the SVG contains `<text>` elements.
fn preflight_svg_xml(text: &str, label: &str) -> Result<SvgPreflight, String> {
    if contains_ascii_case_insensitive(text.as_bytes(), b"<!entity") {
        return Err(format!(
            "{label}: SVG DTD entity declarations are refused for security"
        ));
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut element_count = 0usize;
    let mut has_text = false;

    // Stack of currently open elements: `(optional_id, is_defs, own_children_weight, referenced_ids)`.
    struct Frame {
        id: Option<String>,
        is_defs: bool,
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
                if !frame.is_defs {
                    if let Some(parent) = stack.last_mut() {
                        parent.weight = parent.weight.saturating_add(frame.weight);
                        parent.refs.extend(frame.refs);
                    } else {
                        top_refs.extend(frame.refs);
                    }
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
        if tag_name.eq_ignore_ascii_case("text") {
            has_text = true;
        }
        let use_refs = if tag_name.eq_ignore_ascii_case("use") {
            extract_xml_href_targets(attrs)
        } else {
            Vec::new()
        };

        if self_closing {
            if let Some(id) = elem_id {
                defs.insert(id, (1, use_refs.clone()));
            }
            if let Some(parent) = stack.last_mut() {
                parent.weight = parent.weight.saturating_add(1);
                parent.refs.extend(use_refs);
            } else {
                top_refs.extend(use_refs);
            }
        } else {
            depth += 1;
            if depth > MAX_SVG_DEPTH as usize {
                return Err(format!(
                    "{label}: SVG exceeds maximum element nesting depth ({MAX_SVG_DEPTH})"
                ));
            }
            stack.push(Frame {
                id: elem_id,
                is_defs: tag_name.eq_ignore_ascii_case("defs"),
                weight: 1,
                refs: use_refs,
            });
        }
    }
    while let Some(frame) = stack.pop() {
        if let Some(id) = frame.id {
            defs.insert(id, (frame.weight, frame.refs.clone()));
        }
        if !frame.is_defs {
            if let Some(parent) = stack.last_mut() {
                parent.weight = parent.weight.saturating_add(frame.weight);
                parent.refs.extend(frame.refs);
            } else {
                top_refs.extend(frame.refs);
            }
        }
    }

    // Iteratively evaluate `<use>` expansion count and chain depth with memoization, O(1)
    // cycle guards, and an explicit reference depth limit so long `<use>` chains cannot
    // overflow the call stack or run in quadratic time.
    let limit = MAX_SVG_NODES as u64;
    let max_use_depth = MAX_SVG_DEPTH as usize;
    let mut memo: HashMap<&str, (u64, usize)> = HashMap::new();
    let mut visiting: HashSet<&str> = HashSet::new();
    let mut work: Vec<(&str, usize, u64, usize)> = Vec::new();
    let mut total_expanded = element_count as u64;

    for root_target in &top_refs {
        if let Some(&(cached_w, cached_d)) = memo.get(root_target.as_str()) {
            if cached_d > max_use_depth {
                return Err(format!(
                    "{label}: SVG `<use>` reference depth exceeds safe limit ({MAX_SVG_DEPTH})"
                ));
            }
            total_expanded = total_expanded.saturating_add(cached_w);
            if total_expanded > limit {
                return Err(format!(
                    "{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})"
                ));
            }
            continue;
        }
        let Some((base, _)) = defs.get(root_target.as_str()) else {
            total_expanded = total_expanded.saturating_add(1);
            if total_expanded > limit {
                return Err(format!(
                    "{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})"
                ));
            }
            continue;
        };
        visiting.clear();
        work.clear();
        visiting.insert(root_target.as_str());
        work.push((root_target.as_str(), 0, *base, 1));

        let mut root_weight = 1u64;
        while let Some((cur_id, next_idx, acc_w, acc_d)) = work.last_mut() {
            let cur_id = *cur_id;
            let refs = defs.get(cur_id).map(|(_, r)| r.as_slice()).unwrap_or(&[]);
            if *next_idx < refs.len() {
                let child_id = refs[*next_idx].as_str();
                *next_idx += 1;
                if let Some(&(cached_w, cached_d)) = memo.get(child_id) {
                    *acc_w = acc_w.saturating_add(cached_w);
                    *acc_d = (*acc_d).max(cached_d.saturating_add(1));
                    if *acc_w > limit {
                        return Err(format!(
                            "{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})"
                        ));
                    }
                    if work.len().saturating_add(cached_d) > max_use_depth {
                        return Err(format!(
                            "{label}: SVG `<use>` reference depth exceeds safe limit ({MAX_SVG_DEPTH})"
                        ));
                    }
                } else if visiting.contains(child_id) {
                    *acc_w = acc_w.saturating_add(1);
                } else if let Some((child_base, _)) = defs.get(child_id) {
                    if work.len() >= max_use_depth {
                        return Err(format!(
                            "{label}: SVG `<use>` reference depth exceeds safe limit ({MAX_SVG_DEPTH})"
                        ));
                    }
                    visiting.insert(child_id);
                    work.push((child_id, 0, *child_base, 1));
                } else {
                    *acc_w = acc_w.saturating_add(1);
                }
            } else {
                let finished_w = *acc_w;
                let finished_d = *acc_d;
                work.pop();
                visiting.remove(cur_id);
                memo.insert(cur_id, (finished_w, finished_d));
                if let Some((_, _, parent_w, parent_d)) = work.last_mut() {
                    *parent_w = parent_w.saturating_add(finished_w);
                    *parent_d = (*parent_d).max(finished_d.saturating_add(1));
                    if *parent_w > limit {
                        return Err(format!(
                            "{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})"
                        ));
                    }
                    if *parent_d > max_use_depth {
                        return Err(format!(
                            "{label}: SVG `<use>` reference depth exceeds safe limit ({MAX_SVG_DEPTH})"
                        ));
                    }
                } else {
                    root_weight = finished_w;
                }
            }
        }

        total_expanded = total_expanded.saturating_add(root_weight);
        if total_expanded > limit {
            return Err(format!(
                "{label}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})"
            ));
        }
    }
    Ok(SvgPreflight { has_text })
}

fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
        } else {
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn for_each_xml_attr<'a>(attrs: &'a str, mut f: impl FnMut(&'a str, &'a str) -> bool) {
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
        if !f(name, val) {
            break;
        }
    }
}

fn extract_xml_attr(attrs: &str, wanted: &str) -> Option<String> {
    let mut found = None;
    for_each_xml_attr(attrs, |name, val| {
        if name.eq_ignore_ascii_case(wanted) {
            found = Some(decode_xml_entities(val));
            return false;
        }
        true
    });
    found
}

fn is_href_attr_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("href")
        || name
            .rsplit_once(':')
            .is_some_and(|(prefix, local)| !prefix.is_empty() && local.eq_ignore_ascii_case("href"))
}

fn extract_xml_href_targets(attrs: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for_each_xml_attr(attrs, |name, val| {
        if is_href_attr_name(name) {
            let decoded = decode_xml_entities(val);
            if let Some(target) = decoded.trim().strip_prefix('#')
                && !target.is_empty()
                && !targets.iter().any(|t| t == target)
            {
                targets.push(target.to_owned());
            }
        }
        true
    });
    targets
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

fn parse_svg_bytes_with_info(
    bytes: &[u8],
    label: &str,
) -> Result<(usvg::Tree, SvgPreflight), String> {
    if bytes.len() > MAX_SVG_FILE_BYTES {
        return Err(format!(
            "{label}: SVG exceeds the {} MiB size limit",
            MAX_SVG_FILE_BYTES / (1024 * 1024)
        ));
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| format!("{label}: SVG is not valid UTF-8"))?;
    let preflight = preflight_svg_xml(text, label)?;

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
    Ok((tree, preflight))
}

fn parse_svg_bytes(bytes: &[u8], label: &str) -> Result<usvg::Tree, String> {
    parse_svg_bytes_with_info(bytes, label).map(|(tree, _)| tree)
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
    for px in rgba.as_chunks_mut::<4>().0 {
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

/// Probes an SVG file's intrinsic `(width, height)` and feature flags (such as `<text>`)
/// without rasterizing it.
pub fn probe_svg_info(path: &Path) -> Result<SvgProbeInfo, String> {
    let label = path.display().to_string();
    let bytes = read_bounded_bytes(path)?;
    let (tree, preflight) = parse_svg_bytes_with_info(&bytes, &label)?;
    let size = tree.size();
    Ok(SvgProbeInfo {
        width: size.width().round().max(1.0) as u32,
        height: size.height().round().max(1.0) as u32,
        has_text: preflight.has_text,
    })
}

/// Probes an SVG file's intrinsic `(width, height)` in pixels without rasterizing it.
pub fn probe_svg(path: &Path) -> Result<(u32, u32), String> {
    let info = probe_svg_info(path)?;
    Ok((info.width, info.height))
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

    #[test]
    fn rejects_deep_linear_use_chain_iteratively_without_stack_overflow() {
        let mut chain = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><rect id="u0" width="1" height="1"/>"#,
        );
        for level in 1..=300 {
            let prev = level - 1;
            chain.push_str(&format!(r##"<use id="u{level}" href="#u{prev}"/>"##));
        }
        chain.push_str(r##"</defs><use href="#u300"/></svg>"##);
        let err = preflight_svg_xml(&chain, "deep-chain.svg").unwrap_err();
        assert!(
            err.contains("depth"),
            "expected <use> depth limit error, got: {err}"
        );

        // Long 10,000-link chain must also reject iteratively without overflowing the stack.
        let mut huge_chain = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><rect id="u0" width="1" height="1"/>"#,
        );
        for level in 1..=10_000 {
            let prev = level - 1;
            huge_chain.push_str(&format!(r##"<use id="u{level}" href="#u{prev}"/>"##));
        }
        huge_chain.push_str(r##"</defs><use href="#u10000"/></svg>"##);
        let err_huge = parse_svg_bytes(huge_chain.as_bytes(), "huge-chain.svg").unwrap_err();
        assert!(
            err_huge.contains("depth"),
            "expected iterative depth limit error on 10k chain, got: {err_huge}"
        );
    }

    #[test]
    fn rejects_use_bomb_obfuscated_with_xml_character_entities() {
        let mut bomb = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><rect id="u&#48;" width="1" height="1"/>"#,
        );
        for level in 1..=20 {
            let prev = level - 1;
            let hash = if level % 2 == 0 { "&#35;" } else { "&#x23;" };
            bomb.push_str(&format!(
                r#"<g id="u{level}"><use href="{hash}u{prev}"/><use href="{hash}u{prev}"/></g>"#
            ));
        }
        bomb.push_str(r#"</defs><use href="&#35;u20"/></svg>"#);
        let err = preflight_svg_xml(&bomb, "entity-use-bomb.svg").unwrap_err();
        assert!(
            err.contains("<use>"),
            "entity-obfuscated <use> bomb must be rejected by preflight, got: {err}"
        );
    }

    #[test]
    fn rejects_use_bomb_and_deep_chain_with_custom_namespace_href_prefix() {
        let mut bomb = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink" width="16" height="16"><defs><rect id="u0" width="1" height="1"/>"#,
        );
        for level in 1..=25 {
            let prev = level - 1;
            bomb.push_str(&format!(
                r##"<g id="u{level}"><use x:href="#u{prev}"/><use decoy:href="#u0" x:href="&#35;u{prev}"/></g>"##
            ));
        }
        bomb.push_str(r##"</defs><use x:href="#u25"/></svg>"##);
        let err = preflight_svg_xml(&bomb, "custom-ns-bomb.svg").unwrap_err();
        assert!(
            err.contains("<use>"),
            "custom-prefix <use> bomb must be rejected by preflight, got: {err}"
        );

        let mut chain = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:ns1="http://www.w3.org/1999/xlink" width="16" height="16"><defs><rect id="u0" width="1" height="1"/>"#,
        );
        for level in 1..=150 {
            let prev = level - 1;
            chain.push_str(&format!(r##"<use id="u{level}" ns1:href="#u{prev}"/>"##));
        }
        chain.push_str(r##"</defs><use ns1:href="#u150"/></svg>"##);
        let err_chain = preflight_svg_xml(&chain, "custom-ns-chain.svg").unwrap_err();
        assert!(
            err_chain.contains("depth"),
            "custom-prefix <use> deep chain must be rejected by preflight, got: {err_chain}"
        );
    }
}
