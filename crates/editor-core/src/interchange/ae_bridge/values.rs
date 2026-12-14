use super::schema::AePath;
use crate::project::types::MaskVertex;
use serde_json::Value;

pub(super) fn ae_path_to_normalized_vertices(path: &AePath, w: f64, h: f64) -> Vec<MaskVertex> {
    let inv_w = if w.is_finite() && w > 0.0 {
        1.0 / w
    } else {
        1.0
    };
    let inv_h = if h.is_finite() && h > 0.0 {
        1.0 / h
    } else {
        1.0
    };
    let mut out = Vec::with_capacity(path.vertices.len());
    for (idx, pt) in path.vertices.iter().enumerate() {
        if pt.len() < 2 || !pt[0].is_finite() || !pt[1].is_finite() {
            continue;
        }
        let in_t = path
            .in_tangents
            .get(idx)
            .filter(|t| t.len() >= 2 && t[0].is_finite() && t[1].is_finite())
            .map(|t| [t[0] * inv_w, t[1] * inv_h])
            .unwrap_or([0.0, 0.0]);
        let out_t = path
            .out_tangents
            .get(idx)
            .filter(|t| t.len() >= 2 && t[0].is_finite() && t[1].is_finite())
            .map(|t| [t[0] * inv_w, t[1] * inv_h])
            .unwrap_or([0.0, 0.0]);
        out.push(MaskVertex {
            position: [pt[0] * inv_w, pt[1] * inv_h],
            in_handle: in_t,
            out_handle: out_t,
        });
    }
    out
}

pub(super) fn sec_to_frame(sec: f64, fps: f64) -> i64 {
    if !sec.is_finite() || !fps.is_finite() || fps <= 0.0 {
        return 0;
    }
    (sec * fps).round() as i64
}

pub(super) fn rgb_from_unit_vec(v: Option<&[f64]>) -> Option<[u8; 3]> {
    let arr = v?;
    if arr.len() < 3 {
        return None;
    }
    let to_u8 = |c: f64| {
        if !c.is_finite() {
            0
        } else if c <= 1.0 {
            (c.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            c.clamp(0.0, 255.0).round() as u8
        }
    };
    Some([to_u8(arr[0]), to_u8(arr[1]), to_u8(arr[2])])
}

pub(super) fn value_as_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

pub(super) fn value_as_first_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::Array(arr) => arr
            .first()
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite()),
        _ => None,
    }
}

pub(super) fn value_as_bool(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        _ => None,
    }
}

pub(super) fn value_as_vec2(v: Option<&Value>) -> Option<[f64; 2]> {
    let arr = v?.as_array()?;
    let x = arr.first()?.as_f64().filter(|x| x.is_finite())?;
    let y = arr.get(1)?.as_f64().filter(|x| x.is_finite())?;
    Some([x, y])
}

pub(super) fn value_as_vec3(v: Option<&Value>) -> Option<[f64; 3]> {
    let arr = v?.as_array()?;
    let x = arr.first()?.as_f64().filter(|x| x.is_finite())?;
    let y = arr.get(1)?.as_f64().filter(|x| x.is_finite())?;
    let z = arr
        .get(2)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0);
    Some([x, y, z])
}

pub(super) fn value_as_vec4(v: Option<&Value>) -> Option<[f64; 4]> {
    let arr = v?.as_array()?;
    let r = arr.first()?.as_f64().filter(|x| x.is_finite())?;
    let g = arr.get(1)?.as_f64().filter(|x| x.is_finite())?;
    let b = arr.get(2)?.as_f64().filter(|x| x.is_finite())?;
    let a = arr
        .get(3)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(1.0);
    Some([r, g, b, a])
}

pub(super) fn value_as_rgb_u8(v: Option<&Value>) -> Option<[u8; 3]> {
    let vec = value_as_vec3(v)?;
    rgb_from_unit_vec(Some(&vec))
}
