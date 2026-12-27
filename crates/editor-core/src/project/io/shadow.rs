use super::super::{ProjectError, ShadowPatch, ShadowPiece, ShadowRange, refuse};
use super::helpers::{object, whole_frames};
use serde::Deserialize;
use serde_json::Value;

const MAX_PATCH_ORIGINS: usize = 1_000_000;
const MAX_PATCH_WIDTH: u32 = 8192;
const MAX_PATCH_HEIGHT: u32 = 2048;
const DEFAULT_MAX_SOURCE_DIM: u32 = 8192;

fn source_bounds(source_size: Option<(f64, f64)>) -> (u32, u32) {
    let dim = |v: f64| -> Option<u32> {
        if !v.is_finite() || v <= 0.0 {
            return None;
        }
        let rounded = v.round();
        if rounded < 1.0 || rounded > u32::MAX as f64 {
            return None;
        }
        Some(rounded as u32)
    };
    source_size
        .and_then(|(w, h)| Some((dim(w)?, dim(h)?)))
        .unwrap_or((DEFAULT_MAX_SOURCE_DIM, DEFAULT_MAX_SOURCE_DIM))
}

fn parse_patch(
    value: &Value,
    frames: i64,
    (max_w, max_h): (u32, u32),
    p_what: &str,
) -> Result<ShadowPatch, ProjectError> {
    let patch_obj = object(value, &format!("{p_what}'s `patch`"))?;
    let origins = patch_obj
        .get("origins")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{p_what}: `patch.origins` must be a list")))?;
    let expected = usize::try_from(frames)
        .ok()
        .filter(|&n| n <= MAX_PATCH_ORIGINS)
        .ok_or_else(|| {
            refuse(format!(
                "{p_what}: `patch.origins` exceeds maximum of {MAX_PATCH_ORIGINS} entries"
            ))
        })?;
    if origins.len() > MAX_PATCH_ORIGINS || origins.len() != expected {
        return Err(refuse(format!(
            "{p_what}: expected {expected} patch origins (at most {MAX_PATCH_ORIGINS}), got {}",
            origins.len()
        )));
    }
    let patch = ShadowPatch::deserialize(value)
        .map_err(|e| refuse(format!("{p_what}: invalid patch: {e}")))?;
    if patch.width == 0
        || patch.height == 0
        || patch.width > MAX_PATCH_WIDTH
        || patch.height > MAX_PATCH_HEIGHT
        || !patch.width.is_multiple_of(2)
        || !patch.height.is_multiple_of(2)
    {
        return Err(refuse(format!(
            "{p_what}: patch dimensions {}x{} must be positive, even, and at most {MAX_PATCH_WIDTH}x{MAX_PATCH_HEIGHT}",
            patch.width, patch.height
        )));
    }
    if patch.origins.iter().any(|&[x, y]| {
        !x.checked_add(patch.width).is_some_and(|end| end <= max_w)
            || !y.checked_add(patch.height).is_some_and(|end| end <= max_h)
    }) {
        return Err(refuse(format!(
            "{p_what}: patch origin out of bounds for {max_w}x{max_h} source"
        )));
    }
    Ok(patch)
}

pub(super) fn parse_shadow_removal(
    value: Option<&Value>,
    source_size: Option<(f64, f64)>,
    what: &str,
) -> Result<(Vec<ShadowPiece>, Vec<ShadowRange>), ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let bounds = source_bounds(source_size);
    let obj = object(v, &format!("{what}'s `shadowRemoval`"))?;
    let mut pieces = Vec::new();
    if let Some(pieces_val) = obj.get("pieces").filter(|v| !v.is_null()) {
        let arr = pieces_val
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `shadowRemoval.pieces` must be a list")))?;
        pieces.reserve(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let p_what = format!("{what}'s `shadowRemoval.pieces[{i}]`");
            let p = object(entry, &p_what)?;
            let start_frame = whole_frames(p, "startFrame", &p_what)?;
            if start_frame < 0 {
                return Err(refuse(format!(
                    "{p_what}: `startFrame` must be non-negative"
                )));
            }
            let frames = whole_frames(p, "frames", &p_what)?;
            if frames < 1 {
                return Err(refuse(format!("{p_what}: `frames` must be positive")));
            }
            let job_id = p
                .get("jobId")
                .or_else(|| p.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let path = p
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let file_name = p
                .get("fileName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let patch = p
                .get("patch")
                .filter(|v| !v.is_null())
                .map(|value| parse_patch(value, frames, bounds, &p_what))
                .transpose()?;
            pieces.push(ShadowPiece {
                patch,
                job_id,
                start_frame,
                frames,
                file_name,
                path,
            });
        }
    }
    let mut ranges = Vec::new();
    if let Some(ranges_val) = obj.get("ranges").filter(|v| !v.is_null()) {
        let arr = ranges_val
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `shadowRemoval.ranges` must be a list")))?;
        ranges.reserve(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let r_what = format!("{what}'s `shadowRemoval.ranges[{i}]`");
            let r = object(entry, &r_what)?;
            let start_frame = whole_frames(r, "startFrame", &r_what)?;
            if start_frame < 0 {
                return Err(refuse(format!(
                    "{r_what}: `startFrame` must be non-negative"
                )));
            }
            let end_frame = whole_frames(r, "endFrame", &r_what)?;
            let job_id = r
                .get("jobId")
                .or_else(|| r.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if end_frame > start_frame && !job_id.is_empty() {
                ranges.push(ShadowRange {
                    job_id,
                    start_frame,
                    end_frame,
                });
            }
        }
    }
    Ok((pieces, ranges))
}

#[cfg(test)]
mod tests {
    use super::{MAX_PATCH_ORIGINS, parse_shadow_removal};
    use crate::project::{Content, Project, tests::project};
    use serde_json::{Value, json};

    #[test]
    fn legacy_and_moving_patch_round_trip() {
        let mut item = json!({
            "id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 3,
            "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
            "shadowRemoval": {"pieces": [
                {"jobId":"old","startFrame":0,"frames":1,"fileName":"old.mp4"},
                {"jobId":"new","startFrame":1,"frames":2,"path":"new.mp4",
                 "patch":{"width":64,"height":80,"origins":[[3,4],[12,16]]}}
            ]}
        });
        let parse = |item: &serde_json::Value| Project::parse(&project(&item.to_string(), ""));
        let parsed = parse(&item).unwrap();
        let saved = parsed.to_json().unwrap();
        let json: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            json["timeline"]["items"][0]["shadowRemoval"]["pieces"],
            item["shadowRemoval"]["pieces"]
        );
        let restored = Project::parse(&saved).unwrap();
        let Content::Video { shadow_pieces, .. } = &restored.layers()[0].content else {
            panic!()
        };
        assert!(shadow_pieces[0].patch.is_none());
        assert_eq!(
            shadow_pieces[1].patch.as_ref().unwrap().origins,
            [[3, 4], [12, 16]]
        );
        for (field, bad) in [
            ("width", json!(0)),
            ("height", json!(0)),
            ("width", json!(63)),
            ("height", json!(79)),
            ("width", json!(8194)),
            ("height", json!(2050)),
            ("origins", json!([[1, 2]])),
            ("origins", json!([[1, 2], [3, 4], [5, 6]])),
            ("origins", json!([[1, 2], [-1, 0]])),
            ("origins", json!([[257, 0], [0, 0]])),
            ("origins", json!([[0, 101], [0, 0]])),
            ("origins", json!([[u32::MAX, 0], [0, 0]])),
            ("origins", json!([[0, u32::MAX], [0, 0]])),
        ] {
            let value = &mut item["shadowRemoval"]["pieces"][1]["patch"][field];
            let old = std::mem::replace(value, bad);
            assert!(parse(&item).is_err(), "expected {field} rejection");
            item["shadowRemoval"]["pieces"][1]["patch"][field] = old;
        }
    }

    #[test]
    fn validates_patch_bounds_without_source_size_and_rejects_huge_origins_before_deserialize() {
        let valid_without_size = json!({
            "pieces": [{
                "jobId": "p", "startFrame": 0, "frames": 1, "path": "p.mp4",
                "patch": {"width": 64, "height": 2048, "origins": [[8128, 6144]]}
            }]
        });
        assert!(parse_shadow_removal(Some(&valid_without_size), None, "item").is_ok());

        let oob_without_size = json!({
            "pieces": [{
                "jobId": "p", "startFrame": 0, "frames": 1, "path": "p.mp4",
                "patch": {"width": 64, "height": 2048, "origins": [[8130, 0]]}
            }]
        });
        assert!(parse_shadow_removal(Some(&oob_without_size), None, "item").is_err());

        // Non-pair entries in a huge origins array must fail on length cap before deserialization.
        let huge = json!({
            "pieces": [{
                "jobId": "dos", "startFrame": 0, "frames": MAX_PATCH_ORIGINS + 1, "path": "p.mp4",
                "patch": {
                    "width": 64,
                    "height": 64,
                    "origins": Value::Array(vec![Value::Null; MAX_PATCH_ORIGINS + 1])
                }
            }]
        });
        let err = parse_shadow_removal(Some(&huge), Some((320.0, 180.0)), "item").unwrap_err();
        assert!(
            err.to_string().contains("exceeds maximum"),
            "unexpected error: {err}"
        );

        let mismatched_huge = json!({
            "pieces": [{
                "jobId": "dos2", "startFrame": 0, "frames": 1, "path": "p.mp4",
                "patch": {
                    "width": 64,
                    "height": 64,
                    "origins": Value::Array(vec![Value::Null; MAX_PATCH_ORIGINS + 1])
                }
            }]
        });
        let err =
            parse_shadow_removal(Some(&mismatched_huge), Some((320.0, 180.0)), "item").unwrap_err();
        assert!(
            err.to_string().contains("expected 1 patch origins"),
            "unexpected error: {err}"
        );
    }
}
