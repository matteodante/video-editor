use crate::effects::Param;
use std::collections::BTreeMap;

pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x7f_ffff;
    if exp == 0xff {
        if frac == 0 {
            return sign | 0x7c00;
        }
        let payload = ((frac >> 13) as u16).max(1);
        return sign | 0x7c00 | payload;
    }
    let exp16 = exp - 127 + 15;
    if exp16 >= 31 {
        return sign | 0x7c00;
    }
    if exp16 <= 0 {
        if exp16 < -10 {
            return sign;
        }
        let mant = (frac | 0x80_0000) >> (14 - exp16);
        return sign | (mant as u16);
    }
    sign | ((exp16 as u16) << 10) | ((frac >> 13) as u16)
}

pub fn push_rgba16f(out: &mut Vec<u16>, r: f32, g: f32, b: f32, a: f32) {
    out.push(f32_to_f16(r));
    out.push(f32_to_f16(g));
    out.push(f32_to_f16(b));
    out.push(f32_to_f16(a));
}

pub fn parse_hex_color_rgb(hex: &str, fallback: [f32; 3]) -> [f32; 3] {
    let rgba = parse_hex_color_rgba(hex, [fallback[0], fallback[1], fallback[2], 1.0]);
    [rgba[0], rgba[1], rgba[2]]
}

pub fn parse_hex_color_rgba(hex: &str, fallback: [f32; 4]) -> [f32; 4] {
    let Some(digits) = hex.strip_prefix('#') else {
        return fallback;
    };
    let expanded: String = match digits.len() {
        3 => digits
            .chars()
            .flat_map(|c| [c, c])
            .chain(['f', 'f'])
            .collect(),
        4 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => format!("{digits}ff"),
        8 => digits.to_owned(),
        _ => return fallback,
    };
    if !expanded.bytes().all(|b| b.is_ascii_hexdigit()) {
        return fallback;
    }
    let byte = |range: std::ops::Range<usize>| -> f32 {
        u8::from_str_radix(&expanded[range], 16).unwrap_or(0) as f32 / 255.0
    };
    [byte(0..2), byte(2..4), byte(4..6), byte(6..8)]
}

pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let a = val(chunk[0]).ok_or("invalid base64 character")?;
        let b = val(chunk[1]).ok_or("invalid base64 character")?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2]).ok_or("invalid base64 character")?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3]).ok_or("invalid base64 character")?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

pub const CURVES_LUT_WIDTH: u32 = 256;
const CURVES_MAX_POINTS: usize = 16;
const CURVES_MIN_GAP: f64 = 0.04;

#[derive(Clone, Copy, Debug)]
struct CurvePoint {
    x: f64,
    y: f64,
}

fn num_param(params: &BTreeMap<String, Param>, key: &str, fallback: f64) -> f64 {
    match params.get(key) {
        Some(Param::Number(v)) if v.is_finite() => *v,
        _ => fallback,
    }
}

fn has_finite_num(params: &BTreeMap<String, Param>, key: &str) -> bool {
    matches!(params.get(key), Some(Param::Number(v)) if v.is_finite())
}

fn sanitize_curve_points(points: Vec<CurvePoint>) -> Vec<CurvePoint> {
    let mut cleaned: Vec<CurvePoint> = points
        .into_iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| CurvePoint {
            x: p.x.clamp(0.0, 1.0),
            y: p.y.clamp(0.0, 1.0),
        })
        .collect();
    cleaned.sort_by(|a, b| a.x.total_cmp(&b.x));
    cleaned.truncate(CURVES_MAX_POINTS);

    let mut result: Vec<CurvePoint> = Vec::with_capacity(cleaned.len());
    for pt in cleaned {
        if result
            .last()
            .is_some_and(|prev| pt.x - prev.x < CURVES_MIN_GAP / 2.0)
        {
            continue;
        }
        result.push(pt);
    }
    if result.len() < 2 {
        return vec![CurvePoint { x: 0.0, y: 0.0 }, CurvePoint { x: 1.0, y: 1.0 }];
    }
    result
}

fn normalize_spline_points(points: &[CurvePoint]) -> Vec<CurvePoint> {
    if points.is_empty() {
        return vec![CurvePoint { x: 0.0, y: 0.0 }, CurvePoint { x: 1.0, y: 1.0 }];
    }
    let mut sorted: Vec<CurvePoint> = points
        .iter()
        .map(|p| CurvePoint {
            x: p.x.clamp(0.0, 1.0),
            y: p.y.clamp(0.0, 1.0),
        })
        .collect();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));

    let mut deduped: Vec<CurvePoint> = Vec::with_capacity(sorted.len() + 2);
    for pt in sorted {
        if deduped
            .last()
            .is_none_or(|prev| (prev.x - pt.x).abs() > 0.0005)
        {
            deduped.push(pt);
        }
    }
    if deduped.is_empty() {
        return vec![CurvePoint { x: 0.0, y: 0.0 }, CurvePoint { x: 1.0, y: 1.0 }];
    }
    if deduped[0].x > 0.0001 {
        deduped.insert(
            0,
            CurvePoint {
                x: 0.0,
                y: deduped[0].y,
            },
        );
    } else {
        deduped[0].x = 0.0;
    }
    let last_idx = deduped.len() - 1;
    let last_y = deduped[last_idx].y;
    if deduped[last_idx].x < 0.9999 {
        deduped.push(CurvePoint { x: 1.0, y: last_y });
    } else if (deduped[last_idx].x - 1.0).abs() > 0.0001 {
        deduped[last_idx].x = 1.0;
    }
    deduped
}

fn evaluate_monotone_curve(raw_points: &[CurvePoint], x: f64) -> f64 {
    let pts = normalize_spline_points(raw_points);
    let input = x.clamp(0.0, 1.0);
    if input <= pts[0].x {
        return pts[0].y;
    }
    if input >= pts[pts.len() - 1].x {
        return pts[pts.len() - 1].y;
    }

    let seg_count = pts.len() - 1;
    let mut slopes = vec![0.0; seg_count];
    for i in 0..seg_count {
        let w = (pts[i + 1].x - pts[i].x).max(1e-6);
        slopes[i] = (pts[i + 1].y - pts[i].y) / w;
    }
    let mut tangents = vec![0.0; pts.len()];
    tangents[0] = slopes[0];
    tangents[pts.len() - 1] = slopes[seg_count - 1];
    for i in 1..pts.len() - 1 {
        let prev = slopes[i - 1];
        let next = slopes[i];
        tangents[i] = if prev * next <= 0.0 {
            0.0
        } else {
            (prev + next) * 0.5
        };
    }
    for i in 0..seg_count {
        let s = slopes[i];
        if s.abs() < 1e-6 {
            tangents[i] = 0.0;
            tangents[i + 1] = 0.0;
            continue;
        }
        let a = tangents[i] / s;
        let b = tangents[i + 1] / s;
        let mag = a * a + b * b;
        if mag > 9.0 {
            let scale = 3.0 / mag.sqrt();
            tangents[i] = scale * a * s;
            tangents[i + 1] = scale * b * s;
        }
    }

    let mut seg = seg_count - 1;
    for i in 0..seg_count {
        if input >= pts[i].x && input <= pts[i + 1].x {
            seg = i;
            break;
        }
    }
    let left = pts[seg];
    let right = pts[seg + 1];
    let width = (right.x - left.x).max(1e-6);
    let t = ((input - left.x) / width).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let m0 = tangents[seg];
    let m1 = tangents[seg + 1];
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    let y = h00 * left.y + h10 * width * m0 + h01 * right.y + h11 * width * m1;
    y.clamp(0.0, 1.0)
}

fn parse_points_json(raw: &str) -> Option<Vec<CurvePoint>> {
    let pairs: Vec<[f64; 2]> = serde_json::from_str(raw).ok()?;
    let pts: Vec<CurvePoint> = pairs
        .into_iter()
        .map(|[x, y]| CurvePoint { x, y })
        .collect();
    if pts.len() >= 2 {
        Some(sanitize_curve_points(pts))
    } else {
        None
    }
}

fn sanitize_two_point(mut sx: f64, sy: f64, mut hx: f64, hy: f64) -> Vec<CurvePoint> {
    sx = sx.clamp(0.02, 0.98);
    hx = hx.clamp(0.02, 0.98);
    if sx > hx {
        std::mem::swap(&mut sx, &mut hx);
    }
    if hx - sx < CURVES_MIN_GAP {
        let mid = ((sx + hx) * 0.5).clamp(0.02 + CURVES_MIN_GAP * 0.5, 0.98 - CURVES_MIN_GAP * 0.5);
        sx = mid - CURVES_MIN_GAP * 0.5;
        hx = mid + CURVES_MIN_GAP * 0.5;
    }
    vec![
        CurvePoint { x: 0.0, y: 0.0 },
        CurvePoint {
            x: sx,
            y: sy.clamp(0.0, 1.0),
        },
        CurvePoint {
            x: hx,
            y: hy.clamp(0.0, 1.0),
        },
        CurvePoint { x: 1.0, y: 1.0 },
    ]
}

fn channel_points(params: &BTreeMap<String, Param>, channel: &str) -> Vec<CurvePoint> {
    let pts_key = format!("{channel}Points");
    if let Some(Param::Text(raw)) = params.get(&pts_key)
        && !raw.is_empty()
        && let Some(parsed) = parse_points_json(raw)
    {
        return parsed;
    }
    let prefix = channel;
    let sx_k = format!("{prefix}ShadowX");
    let sy_k = format!("{prefix}ShadowY");
    let hx_k = format!("{prefix}HighlightX");
    let hy_k = format!("{prefix}HighlightY");
    if has_finite_num(params, &sx_k)
        || has_finite_num(params, &sy_k)
        || has_finite_num(params, &hx_k)
        || has_finite_num(params, &hy_k)
    {
        return sanitize_two_point(
            num_param(params, &sx_k, 0.25),
            num_param(params, &sy_k, 0.25),
            num_param(params, &hx_k, 0.75),
            num_param(params, &hy_k, 0.75),
        );
    }
    if channel == "master" {
        let sh = num_param(params, "shadows", 0.0) / 100.0;
        let mid = num_param(params, "midtones", 0.0) / 100.0;
        let hi = num_param(params, "highlights", 0.0) / 100.0;
        let con = num_param(params, "contrast", 0.0) / 100.0;
        let legacy = |x: f64| {
            let mut v = x;
            v += (1.0 - v) * (1.0 - v) * sh * 0.5;
            v += 4.0 * v * (1.0 - v) * mid * 0.25;
            v += v * v * hi * 0.5;
            v = (v - 0.5) * (1.0 + con) + 0.5;
            v.clamp(0.0, 1.0)
        };
        return sanitize_two_point(0.25, legacy(0.25), 0.75, legacy(0.75));
    }
    let off = (num_param(params, channel, 0.0) / 200.0).clamp(-0.5, 0.5);
    sanitize_two_point(0.25, 0.25 + off, 0.75, 0.75 + off)
}

pub fn build_curves_lut(params: &BTreeMap<String, Param>) -> (String, Vec<u16>) {
    let master = channel_points(params, "master");
    let red = channel_points(params, "red");
    let green = channel_points(params, "green");
    let blue = channel_points(params, "blue");

    let mut key = String::from("curves:");
    for (name, ch) in [("m", &master), ("r", &red), ("g", &green), ("b", &blue)] {
        key.push_str(name);
        for p in ch {
            key.push_str(&format!("{:.4},{:.4};", p.x, p.y));
        }
    }

    let curve = |x: f64| {
        let m = evaluate_monotone_curve(&master, x);
        [&red, &green, &blue].map(|ch| evaluate_monotone_curve(ch, m).clamp(0.0, 1.0))
    };
    // The slope of each channel's curve at 1.0, which a float32 project extends the curve by above 1.0. It rides in
    // the alpha of the last three texels (red, green, blue from the end); the lookups read only RGB.
    let h = 1.0e-4;
    let (top, below) = (curve(1.0), curve(1.0 - h));
    let slopes = [0, 1, 2].map(|c| ((top[c] - below[c]) / h) as f32);
    let mut out = Vec::with_capacity(CURVES_LUT_WIDTH as usize * 4);
    for i in 0..CURVES_LUT_WIDTH {
        let x = f64::from(i) / f64::from(CURVES_LUT_WIDTH - 1);
        let [r, g, b] = curve(x).map(|v| v as f32);
        let alpha = match CURVES_LUT_WIDTH - 1 - i {
            from_end @ 0..=2 => slopes[from_end as usize],
            _ => 1.0,
        };
        push_rgba16f(&mut out, r, g, b, alpha);
    }
    (key, out)
}

fn gradient_preset_stops(preset: &str) -> Option<&'static [&'static str]> {
    Some(match preset {
        "inferno" => &[
            "#000004", "#420a68", "#932667", "#dd513a", "#fca50a", "#f0f921",
        ],
        "magma" => &[
            "#000004", "#3b0f70", "#8c2981", "#de4968", "#fe9f6d", "#fcfdbf",
        ],
        "plasma" => &[
            "#0d0887", "#6a00a8", "#b12a90", "#e16462", "#fca636", "#f0f921",
        ],
        "viridis" => &["#440154", "#3b528b", "#21918c", "#5ec962", "#fde725"],
        "turbo" => &[
            "#30123b", "#4675ed", "#1bcfd4", "#a4fc3b", "#fe9b2d", "#cb2a04", "#7a0403",
        ],
        "fire" => &["#000000", "#7a0000", "#ff4800", "#ffd000", "#ffffff"],
        "ice" => &["#000010", "#003b6f", "#1b78c2", "#7ec8ff", "#ffffff"],
        "sunset" => &["#241634", "#c2456b", "#ffd9a0"],
        "grayscale" => &["#000000", "#ffffff"],
        _ => return None,
    })
}

pub fn build_gradient_map_lut(params: &BTreeMap<String, Param>) -> (String, Vec<u16>) {
    build_gradient_map_lut_with_color(params, None, None)
}

/// Builds the 256-entry gradient map LUT, optionally converting each stop's display RGB into a
/// colour-managed project's working space and tagging the cache key with `color_key`.
pub fn build_gradient_map_lut_with_color(
    params: &BTreeMap<String, Param>,
    color_key: Option<&str>,
    convert_rgb: Option<&dyn Fn([f32; 3]) -> [f32; 3]>,
) -> (String, Vec<u16>) {
    let preset = match params.get("preset") {
        Some(Param::Text(s)) => s.as_str(),
        _ => "inferno",
    };
    let custom = match params.get("customStops") {
        Some(Param::Text(s)) => s.as_str(),
        _ => "",
    };
    let mut key = if preset == "custom" {
        format!("grad:custom:{custom}")
    } else {
        format!("grad:preset:{preset}")
    };
    if let Some(ck) = color_key {
        key.push_str("@cm:");
        key.push_str(ck);
    }
    let mut stops: Vec<[f32; 3]> = if preset == "custom" {
        custom
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|h| parse_hex_color_rgb(h, [0.0, 0.0, 0.0]))
            .collect()
    } else {
        gradient_preset_stops(preset)
            .unwrap_or(&[
                "#000004", "#420a68", "#932667", "#dd513a", "#fca50a", "#f0f921",
            ])
            .iter()
            .map(|h| parse_hex_color_rgb(h, [0.0, 0.0, 0.0]))
            .collect()
    };
    if stops.is_empty() {
        stops.push([0.0, 0.0, 0.0]);
        stops.push([1.0, 1.0, 1.0]);
    } else if stops.len() == 1 {
        stops.push(stops[0]);
    }
    if let Some(convert) = convert_rgb {
        for stop in &mut stops {
            *stop = convert(*stop);
        }
    }
    let width = 256u32;
    let segments = (stops.len() - 1) as f32;
    let mut out = Vec::with_capacity(width as usize * 4);
    for i in 0..width {
        let t = i as f32 / (width - 1) as f32;
        let scaled = t * segments;
        let idx = (scaled.floor() as usize).min(stops.len() - 2);
        let f = scaled - idx as f32;
        let a = stops[idx];
        let b = stops[idx + 1];
        push_rgba16f(
            &mut out,
            a[0] + (b[0] - a[0]) * f,
            a[1] + (b[1] - a[1]) * f,
            a[2] + (b[2] - a[2]) * f,
            1.0,
        );
    }
    (key, out)
}

pub fn identity_3d_rgba16f(size: u32) -> Vec<u16> {
    let n = size.max(2);
    let max_idx = (n - 1) as f32;
    let mut out = Vec::with_capacity((n * n * n * 4) as usize);
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                push_rgba16f(
                    &mut out,
                    r as f32 / max_idx,
                    g as f32 / max_idx,
                    b as f32 / max_idx,
                    1.0,
                );
            }
        }
    }
    out
}

pub fn read_lut_size(params: &BTreeMap<String, Param>) -> u32 {
    let parsed = match params.get("lutSize") {
        Some(Param::Number(v)) if v.is_finite() => Some(*v as i64),
        Some(Param::Text(s)) => s.trim().parse::<f64>().ok().map(|v| v as i64),
        _ => None,
    };
    match parsed {
        Some(v) if (2..=129).contains(&v) => v as u32,
        _ => 2,
    }
}

pub fn build_inline_lut_3d(params: &BTreeMap<String, Param>) -> (String, u32, Vec<u16>) {
    let size = read_lut_size(params);
    let encoded = match params.get("lutData") {
        Some(Param::Text(s)) => s.as_str(),
        _ => "",
    };
    let expected = (size as usize) * (size as usize) * (size as usize) * 4;
    if size >= 2
        && !encoded.is_empty()
        && let Ok(bytes) = decode_base64(encoded)
        && bytes.len() == expected
    {
        let mut rgba16f = Vec::with_capacity(expected);
        for chunk in bytes.as_chunks::<4>().0 {
            push_rgba16f(
                &mut rgba16f,
                f32::from(chunk[0]) / 255.0,
                f32::from(chunk[1]) / 255.0,
                f32::from(chunk[2]) / 255.0,
                f32::from(chunk[3]) / 255.0,
            );
        }
        return (format!("lut3d:{size}:{encoded}"), size, rgba16f);
    }
    ("lut3d:identity:2".to_owned(), 2, identity_3d_rgba16f(2))
}

pub const CUBE_MIN_SIZE: usize = 2;
pub const CUBE_MAX_SIZE: usize = 65;
pub const CUBE_MAX_SHAPER_SIZE: usize = 65536;
pub const LOOK_SHAPER_SIZE: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct CubeLut3D {
    pub size: u32,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CubeLut1D {
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCube {
    pub title: Option<String>,
    pub lut3d: Option<CubeLut3D>,
    pub shaper: Option<CubeLut1D>,
}

pub fn parse_cube(text: &str, blue_fastest: bool) -> Result<ParsedCube, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut title: Option<String> = None;
    let mut shaper_size: Option<usize> = None;
    let mut shaper_data: Vec<f32> = Vec::new();
    let mut lut3d_size: Option<usize> = None;
    let mut lut3d_data: Vec<f32> = Vec::new();
    let mut domain_min: Option<[f32; 3]> = None;
    let mut domain_max: Option<[f32; 3]> = None;
    let mut lut1d_range: Option<([f32; 3], [f32; 3])> = None;
    let mut lut3d_range: Option<([f32; 3], [f32; 3])> = None;
    let mut written: usize = 0;
    let mut data_started = false;

    for (line_idx, raw_line) in text.lines().enumerate() {
        let line_no = line_idx + 1;
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let first = line.as_bytes()[0];
        if first.is_ascii_alphabetic() {
            let mut parts = line.splitn(2, |c: char| c.is_ascii_whitespace());
            let kw = parts.next().unwrap_or("");
            let rest = parts.next().unwrap_or("").trim();
            match kw {
                "TITLE" => {
                    let t = if rest.starts_with('"') && rest.ends_with('"') && rest.len() >= 2 {
                        &rest[1..rest.len() - 1]
                    } else {
                        rest
                    };
                    title = Some(t.to_owned());
                }
                "LUT_1D_SIZE" => {
                    if data_started {
                        return Err(format!(
                            "Invalid .cube file: LUT_1D_SIZE appears after data on line {line_no}"
                        ));
                    }
                    if shaper_size.is_some() {
                        return Err("Invalid .cube file: LUT_1D_SIZE appears twice".into());
                    }
                    let n: usize = rest.parse().map_err(|_| {
                        format!("Invalid .cube file: bad LUT_1D_SIZE `{rest}` on line {line_no}")
                    })?;
                    if !(CUBE_MIN_SIZE..=CUBE_MAX_SHAPER_SIZE).contains(&n) {
                        return Err(format!(
                            "Invalid .cube file: LUT_1D_SIZE must be {CUBE_MIN_SIZE}..={CUBE_MAX_SHAPER_SIZE}, got {n}"
                        ));
                    }
                    shaper_size = Some(n);
                    shaper_data.resize(n * 3, 0.0);
                }
                "LUT_3D_SIZE" => {
                    if data_started {
                        return Err(format!(
                            "Invalid .cube file: LUT_3D_SIZE appears after data on line {line_no}"
                        ));
                    }
                    if lut3d_size.is_some() {
                        return Err("Invalid .cube file: LUT_3D_SIZE appears twice".into());
                    }
                    let n: usize = rest.parse().map_err(|_| {
                        format!("Invalid .cube file: bad LUT_3D_SIZE `{rest}` on line {line_no}")
                    })?;
                    if !(CUBE_MIN_SIZE..=CUBE_MAX_SIZE).contains(&n) {
                        return Err(format!(
                            "Invalid .cube file: LUT_3D_SIZE must be {CUBE_MIN_SIZE}..={CUBE_MAX_SIZE}, got {n}"
                        ));
                    }
                    lut3d_size = Some(n);
                    lut3d_data.resize(n * n * n * 3, 0.0);
                }
                "DOMAIN_MIN" => {
                    domain_min = Some(parse_domain_triple(rest, line_no)?);
                }
                "DOMAIN_MAX" => {
                    domain_max = Some(parse_domain_triple(rest, line_no)?);
                }
                "LUT_1D_INPUT_RANGE" => {
                    lut1d_range = Some(parse_input_range(rest, line_no)?);
                }
                "LUT_3D_INPUT_RANGE" => {
                    lut3d_range = Some(parse_input_range(rest, line_no)?);
                }
                _ => {}
            }
            continue;
        }
        if !(first.is_ascii_digit() || first == b'-' || first == b'+' || first == b'.') {
            continue;
        }
        if shaper_size.is_none() && lut3d_size.is_none() {
            return Err(format!(
                "Invalid .cube file: data before LUT_1D_SIZE or LUT_3D_SIZE on line {line_no}"
            ));
        }
        data_started = true;
        let nums: Vec<f32> = line
            .split_ascii_whitespace()
            .map(|tok| {
                tok.parse::<f32>().map_err(|_| {
                    format!(
                        "Invalid .cube file: expected finite float, got `{tok}` on line {line_no}"
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        for n in &nums {
            if !n.is_finite() {
                return Err(format!(
                    "Invalid .cube file: non-finite number on line {line_no}"
                ));
            }
        }
        if !nums.len().is_multiple_of(3) {
            return Err(format!(
                "Invalid .cube file: line {line_no} holds {} values, not a multiple of three",
                nums.len()
            ));
        }
        let s_entries = shaper_size.unwrap_or(0);
        for rgb in nums.as_chunks::<3>().0 {
            if written < s_entries {
                let off = written * 3;
                shaper_data[off] = rgb[0];
                shaper_data[off + 1] = rgb[1];
                shaper_data[off + 2] = rgb[2];
                written += 1;
            } else if let Some(n) = lut3d_size {
                let idx = written - s_entries;
                let total = n * n * n;
                if idx >= total {
                    return Err(format!(
                        "Invalid .cube file: extra data entries beyond declared sizes on line {line_no}"
                    ));
                }
                let target = if blue_fastest {
                    let b = idx % n;
                    let g = (idx / n) % n;
                    let r = idx / (n * n);
                    (b * n + g) * n + r
                } else {
                    idx
                };
                let off = target * 3;
                lut3d_data[off] = rgb[0];
                lut3d_data[off + 1] = rgb[1];
                lut3d_data[off + 2] = rgb[2];
                written += 1;
            } else {
                return Err(format!(
                    "Invalid .cube file: extra data entries on line {line_no}"
                ));
            }
        }
    }

    let s_entries = shaper_size.unwrap_or(0);
    let g_entries = lut3d_size.map_or(0, |n| n * n * n);
    if s_entries == 0 && g_entries == 0 {
        return Err("Invalid .cube file: missing LUT_3D_SIZE or LUT_1D_SIZE".into());
    }
    if written != s_entries + g_entries {
        return Err(format!(
            "Invalid .cube file: expected {} entries, got {written}",
            s_entries + g_entries
        ));
    }

    let shaper_min = lut1d_range.map(|r| r.0).or(domain_min).unwrap_or([0.0; 3]);
    let shaper_max = lut1d_range.map(|r| r.1).or(domain_max).unwrap_or([1.0; 3]);
    // Per Resolve / IRIDAS .cube spec, when a 1D shaper precedes a 3D LUT, DOMAIN_MIN/MAX
    // describes the shaper's input range while the 3D LUT expects normalized [0, 1] unless
    // LUT_3D_INPUT_RANGE overrides it.
    let (lut3d_min, lut3d_max) = if shaper_size.is_some() {
        (
            lut3d_range.map(|r| r.0).unwrap_or([0.0; 3]),
            lut3d_range.map(|r| r.1).unwrap_or([1.0; 3]),
        )
    } else {
        (
            lut3d_range.map(|r| r.0).or(domain_min).unwrap_or([0.0; 3]),
            lut3d_range.map(|r| r.1).or(domain_max).unwrap_or([1.0; 3]),
        )
    };

    Ok(ParsedCube {
        title,
        shaper: shaper_size.map(|size| CubeLut1D {
            size,
            domain_min: shaper_min,
            domain_max: shaper_max,
            data: shaper_data,
        }),
        lut3d: lut3d_size.map(|size| CubeLut3D {
            size: size as u32,
            domain_min: lut3d_min,
            domain_max: lut3d_max,
            data: lut3d_data,
        }),
    })
}

fn parse_input_range(rest: &str, line_no: usize) -> Result<([f32; 3], [f32; 3]), String> {
    let vals: Vec<f32> = rest
        .split_ascii_whitespace()
        .map(|tok| {
            tok.parse::<f32>().map_err(|_| {
                format!("Invalid .cube file: bad input range `{tok}` on line {line_no}")
            })
        })
        .collect::<Result<_, _>>()?;
    if vals.len() != 2 || vals.iter().any(|v| !v.is_finite()) {
        return Err(format!(
            "Invalid .cube file: INPUT_RANGE expects 2 finite numbers on line {line_no}"
        ));
    }
    Ok(([vals[0]; 3], [vals[1]; 3]))
}

fn parse_domain_triple(rest: &str, line_no: usize) -> Result<[f32; 3], String> {
    let vals: Vec<f32> = rest
        .split_ascii_whitespace()
        .map(|tok| {
            tok.parse::<f32>()
                .map_err(|_| format!("Invalid .cube file: bad domain `{tok}` on line {line_no}"))
        })
        .collect::<Result<_, _>>()?;
    if vals.len() != 3 || vals.iter().any(|v| !v.is_finite()) {
        return Err(format!(
            "Invalid .cube file: DOMAIN expects 3 finite numbers on line {line_no}"
        ));
    }
    Ok([vals[0], vals[1], vals[2]])
}

pub fn encode_look_grid_rgba16f(lut: &CubeLut3D) -> Vec<u16> {
    let count = (lut.size as usize).pow(3);
    let mut out = Vec::with_capacity(count * 4);
    for rgb in lut.data.as_chunks::<3>().0 {
        push_rgba16f(&mut out, rgb[0], rgb[1], rgb[2], 1.0);
    }
    out
}

pub fn encode_look_shaper_rgba16f(shaper: &CubeLut1D) -> Vec<u16> {
    let mut out = Vec::with_capacity(LOOK_SHAPER_SIZE * 4);
    let max_idx = (shaper.size - 1) as f32;
    for i in 0..LOOK_SHAPER_SIZE {
        let t = i as f32 / (LOOK_SHAPER_SIZE - 1) as f32;
        let mut rgb = [0.0f32; 3];
        for (c, out_c) in rgb.iter_mut().enumerate() {
            let coord = (t * max_idx).clamp(0.0, max_idx);
            let lo = (coord.floor() as usize).min(shaper.size - 2);
            let frac = coord - lo as f32;
            let v0 = shaper.data[lo * 3 + c];
            let v1 = shaper.data[(lo + 1) * 3 + c];
            *out_c = v0 + (v1 - v0) * frac;
        }
        push_rgba16f(&mut out, rgb[0], rgb[1], rgb[2], 1.0);
    }
    out
}

pub fn identity_look_shaper_rgba16f() -> Vec<u16> {
    let mut out = Vec::with_capacity(LOOK_SHAPER_SIZE * 4);
    for i in 0..LOOK_SHAPER_SIZE {
        let v = i as f32 / (LOOK_SHAPER_SIZE - 1) as f32;
        push_rgba16f(&mut out, v, v, v, 1.0);
    }
    out
}

const ASCII_ATLAS_CELL: u32 = 24;
const ASCII_ATLAS_MAX_GLYPHS: usize = 64;

pub fn ascii_atlas_ramp(params: &BTreeMap<String, Param>) -> Option<String> {
    let charset = match params.get("charSet") {
        Some(Param::Text(s)) => s.as_str(),
        _ => "ascii",
    };
    match charset {
        "ascii" => Some("@%#*+=-:. ".to_owned()),
        "dense" => Some("@WB#$oahkbn+=-:. ".to_owned()),
        "binary" => Some("01".to_owned()),
        "symbols" => Some("#@&$%*+!=;:-. ".to_owned()),
        "custom" => {
            let raw = match params.get("customChars") {
                Some(Param::Text(s)) => s.as_str(),
                _ => "EDITOR 01",
            };
            let chars: String = raw.chars().take(ASCII_ATLAS_MAX_GLYPHS).collect();
            if chars.is_empty() { None } else { Some(chars) }
        }
        _ => None,
    }
}

pub fn ascii_glyph_count(params: &BTreeMap<String, Param>) -> usize {
    ascii_atlas_ramp(params)
        .map(|r| r.chars().count())
        .unwrap_or(0)
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0, 0, 0, 0, 0, 0, 0],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x0c],
        ':' => [0x00, 0x0c, 0x0c, 0x00, 0x0c, 0x0c, 0x00],
        ';' => [0x00, 0x0c, 0x0c, 0x00, 0x0c, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        '=' => [0x00, 0x00, 0x1f, 0x00, 0x1f, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1f, 0x04, 0x04, 0x00],
        '*' => [0x00, 0x15, 0x0e, 0x1f, 0x0e, 0x15, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '#' => [0x0a, 0x0a, 0x1f, 0x0a, 0x1f, 0x0a, 0x0a],
        '%' => [0x19, 0x1a, 0x02, 0x04, 0x08, 0x0b, 0x13],
        '&' => [0x0c, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0d],
        '$' => [0x04, 0x0f, 0x14, 0x0e, 0x05, 0x1e, 0x04],
        '@' => [0x0e, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0e],
        '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1b, 0x11],
        'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        'D' => [0x1c, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1c],
        'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        'C' => [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        'A' => [0x04, 0x0a, 0x11, 0x11, 0x1f, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0e, 0x11, 0x11, 0x11, 0x0e],
        'a' => [0x00, 0x00, 0x0e, 0x01, 0x0f, 0x11, 0x0f],
        'h' => [0x10, 0x10, 0x1e, 0x11, 0x11, 0x11, 0x11],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'b' => [0x10, 0x10, 0x1e, 0x11, 0x11, 0x11, 0x1e],
        'n' => [0x00, 0x00, 0x1e, 0x11, 0x11, 0x11, 0x11],
        _ => {
            let code = ch as u32;
            let fill = ((code.wrapping_mul(2654435761)) >> 16) as u8;
            [
                (fill & 0x1f) | 0x04,
                0x15,
                0x0e,
                0x1f,
                0x0e,
                0x15,
                (fill.rotate_left(2) & 0x1f) | 0x04,
            ]
        }
    }
}

pub fn build_ascii_atlas(params: &BTreeMap<String, Param>) -> (String, u32, u32, Vec<u16>) {
    let Some(ramp) = ascii_atlas_ramp(params) else {
        return ("ascii:empty".to_owned(), 1, 1, vec![0, 0, 0, 0]);
    };
    let chars: Vec<char> = ramp.chars().take(ASCII_ATLAS_MAX_GLYPHS).collect();
    let cell = ASCII_ATLAS_CELL;
    let width = (chars.len() as u32).max(1) * cell;
    let height = cell;
    let mut out = vec![0u16; (width * height * 4) as usize];
    let one = f32_to_f16(1.0);

    for (gi, &ch) in chars.iter().enumerate() {
        let rows = glyph_5x7(ch);
        let x0 = gi as u32 * cell;
        for py in 0..cell {
            if !(3..21).contains(&py) {
                continue;
            }
            let gy = ((py - 3) * 7 / 18).min(6) as usize;
            let row_bits = rows[gy];
            for px in 4..20 {
                let gx = (px - 4) * 5 / 16;
                if (row_bits >> (4 - gx)) & 1 != 0 {
                    let idx = ((py * width + x0 + px) * 4) as usize;
                    out[idx] = one;
                    out[idx + 1] = one;
                    out[idx + 2] = one;
                    out[idx + 3] = one;
                }
            }
        }
    }

    (format!("ascii:{ramp}"), width, height, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cube_1d_and_3d_with_domain_and_comments() {
        let cube = "\
TITLE \"Test Look\"
# Leading comment
DOMAIN_MIN 0.0 0.0 0.0
DOMAIN_MAX 2.0 2.0 2.0
LUT_1D_SIZE 2
LUT_3D_SIZE 2

0.0 0.0 0.0
1.0 1.0 1.0
0.0 0.0 0.0 # inline comment
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.5 1.25 1.0
";
        let parsed = parse_cube(cube, false).expect("parse cube");
        assert_eq!(parsed.title.as_deref(), Some("Test Look"));
        let sh = parsed.shaper.as_ref().expect("1d shaper");
        assert_eq!(sh.size, 2);
        // Combined 1D shaper + 3D LUT: DOMAIN_MIN/MAX applies to the 1D shaper, 3D LUT stays [0, 1].
        assert_eq!(sh.domain_max, [2.0, 2.0, 2.0]);
        let l3 = parsed.lut3d.as_ref().expect("3d grid");
        assert_eq!(l3.size, 2);
        assert_eq!(l3.domain_max, [1.0, 1.0, 1.0]);
        assert_eq!(&l3.data[l3.data.len() - 3..], &[1.5, 1.25, 1.0]);
        assert_eq!(encode_look_grid_rgba16f(l3).len(), 2 * 2 * 2 * 4);
        assert_eq!(encode_look_shaper_rgba16f(sh).len(), LOOK_SHAPER_SIZE * 4);
    }

    #[test]
    fn curves_s_curve_lifts_highlights_and_darkens_shadows() {
        let mut params = BTreeMap::new();
        params.insert(
            "masterPoints".into(),
            Param::Text("[[0,0],[0.25,0.12],[0.75,0.88],[1,1]]".into()),
        );
        let (key, rgba16f) = build_curves_lut(&params);
        assert!(key.starts_with("curves:"));
        assert_eq!(rgba16f.len(), 256 * 4);
        let half_to_f32 = |h: u16| -> f32 {
            let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
            let exp = ((h >> 10) & 0x1f) as i32;
            let frac = f32::from(h & 0x3ff);
            sign * match exp {
                0 => frac * 2f32.powi(-24),
                31 => f32::INFINITY,
                _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
            }
        };
        let q1 = half_to_f32(rgba16f[64 * 4]);
        let q3 = half_to_f32(rgba16f[192 * 4]);
        assert!(q1 < 0.2, "shadows pulled down, got {q1}");
        assert!(q3 > 0.8, "highlights lifted up, got {q3}");
        let slope = |from_end: usize| half_to_f32(rgba16f[(255 - from_end) * 4 + 3]);
        // The end tangent of the last segment, (1 - 0.88) / 0.25, eased by the monotone spline.
        assert!(
            (0.3..0.6).contains(&slope(0)),
            "the red slope at 1.0, got {}",
            slope(0)
        );
        assert_eq!(slope(0), slope(1));
        assert_eq!(slope(0), slope(2));
        assert_eq!(half_to_f32(rgba16f[100 * 4 + 3]), 1.0);
    }

    #[test]
    fn curves_carry_their_slope_at_one_for_float32_projects() {
        let half_to_f32 = |h: u16| -> f32 {
            let exp = ((h >> 10) & 0x1f) as i32;
            let frac = f32::from(h & 0x3ff);
            match exp {
                0 => frac * 2f32.powi(-24),
                _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
            }
        };
        let (_, identity) = build_curves_lut(&BTreeMap::new());
        for from_end in 0..3 {
            assert_eq!(half_to_f32(identity[(255 - from_end) * 4 + 3]), 1.0);
        }
        let mut params = BTreeMap::new();
        params.insert("redPoints".into(), Param::Text("[[0,0],[0.8,1]]".into()));
        params.insert("bluePoints".into(), Param::Text("[[0,0],[1,0.5]]".into()));
        let (_, lut) = build_curves_lut(&params);
        let slope = |from_end: usize| half_to_f32(lut[(255 - from_end) * 4 + 3]);
        assert_eq!(slope(0), 0.0, "red is flat after its last point");
        assert_eq!(slope(1), 1.0, "green is the identity");
        assert!((slope(2) - 0.5).abs() < 1.0e-3, "blue, got {}", slope(2));
    }

    #[test]
    fn comp8_separates_1d_shaper_and_3d_lut_input_ranges() {
        // Case 1: Combined 1D + 3D with only DOMAIN_MIN / DOMAIN_MAX -> applies to shaper, 3D stays [0, 1]
        let combined_domain = "\
DOMAIN_MIN -0.1 -0.1 -0.1
DOMAIN_MAX 2.0 2.0 2.0
LUT_1D_SIZE 2
LUT_3D_SIZE 2
0.0 0.0 0.0
1.0 1.0 1.0
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
        let parsed = parse_cube(combined_domain, false).expect("parse combined domain");
        let sh = parsed.shaper.as_ref().expect("shaper");
        let l3 = parsed.lut3d.as_ref().expect("lut3d");
        assert_eq!(sh.domain_min, [-0.1, -0.1, -0.1]);
        assert_eq!(sh.domain_max, [2.0, 2.0, 2.0]);
        assert_eq!(l3.domain_min, [0.0, 0.0, 0.0]);
        assert_eq!(l3.domain_max, [1.0, 1.0, 1.0]);

        // Case 2: Explicit LUT_1D_INPUT_RANGE and LUT_3D_INPUT_RANGE
        let explicit_ranges = "\
LUT_1D_SIZE 2
LUT_1D_INPUT_RANGE -0.25 4.0
LUT_3D_SIZE 2
LUT_3D_INPUT_RANGE 0.0 2.0
0.0 0.0 0.0
2.0 2.0 2.0
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
        let parsed = parse_cube(explicit_ranges, false).expect("parse explicit ranges");
        let sh = parsed.shaper.as_ref().expect("shaper");
        let l3 = parsed.lut3d.as_ref().expect("lut3d");
        assert_eq!(sh.domain_min, [-0.25, -0.25, -0.25]);
        assert_eq!(sh.domain_max, [4.0, 4.0, 4.0]);
        assert_eq!(l3.domain_min, [0.0, 0.0, 0.0]);
        assert_eq!(l3.domain_max, [2.0, 2.0, 2.0]);

        // Case 3: 3D-only with DOMAIN_MIN / DOMAIN_MAX still applies to lut3d
        let only_3d = "\
DOMAIN_MIN 0.1 0.2 0.3
DOMAIN_MAX 1.1 1.2 1.3
LUT_3D_SIZE 2
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
        let parsed = parse_cube(only_3d, false).expect("parse 3d only");
        assert!(parsed.shaper.is_none());
        let l3 = parsed.lut3d.as_ref().expect("lut3d");
        assert_eq!(l3.domain_min, [0.1, 0.2, 0.3]);
        assert_eq!(l3.domain_max, [1.1, 1.2, 1.3]);
    }
}
