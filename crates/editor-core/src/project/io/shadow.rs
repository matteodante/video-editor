use super::super::{ProjectError, ShadowPatch, ShadowPiece, ShadowRange, refuse};
use super::helpers::{object, whole_frames};
use serde::Deserialize;
use serde_json::Value;

pub(super) fn parse_shadow_removal(
    value: Option<&Value>,
    what: &str,
) -> Result<(Vec<ShadowPiece>, Vec<ShadowRange>), ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok((Vec::new(), Vec::new()));
    };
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
                .map(|value| {
                    let patch = ShadowPatch::deserialize(value)
                        .map_err(|e| refuse(format!("{p_what}: invalid patch: {e}")))?;
                    if patch.width == 0 || patch.height == 0 || patch.origins.len() as i64 != frames
                    {
                        return Err(refuse(format!(
                            "{p_what}: expected positive patch dimensions and one origin per frame"
                        )));
                    }
                    Ok(patch)
                })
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
    use crate::project::{Content, Project, tests::project};
    use serde_json::json;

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
            ("origins", json!([[1, 2]])),
            ("origins", json!([[1, 2], [-1, 0]])),
        ] {
            let value = &mut item["shadowRemoval"]["pieces"][1]["patch"][field];
            let old = std::mem::replace(value, bad);
            assert!(parse(&item).is_err());
            item["shadowRemoval"]["pieces"][1]["patch"][field] = old;
        }
    }
}
