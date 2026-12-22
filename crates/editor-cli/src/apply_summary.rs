use editor_core::commands::SessionDelta;
use std::collections::HashSet;

pub const SUMMARY_CHANGED_ITEMS_CAP: usize = 50;
pub const SUMMARY_WARNINGS_CAP: usize = 50;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplySummaryResult {
    pub revision: u64,
    pub written: bool,
    pub commands_applied: usize,
    pub changed_item_ids: Vec<String>,
    pub changed_item_count: usize,
    pub changed_item_ids_truncated: bool,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub warnings_truncated: bool,
}

pub fn summarize_apply(
    revision: u64,
    written: bool,
    deltas: &[SessionDelta],
    project_warnings: &[String],
) -> ApplySummaryResult {
    let mut seen_items = HashSet::new();
    let mut changed_item_ids = Vec::new();
    let mut changed_item_count = 0usize;

    let mut seen_warnings = HashSet::new();
    let mut warnings = Vec::new();
    let mut warnings_truncated = false;
    let mut push_warning = |msg: String| {
        if !seen_warnings.insert(msg.clone()) {
            return;
        }
        if warnings.len() < SUMMARY_WARNINGS_CAP {
            warnings.push(msg);
        } else {
            warnings_truncated = true;
        }
    };

    for warning in project_warnings {
        push_warning(warning.clone());
    }

    for delta in deltas {
        for item_id in &delta.affected_item_ids {
            if seen_items.insert(item_id.as_str()) {
                changed_item_count += 1;
                if changed_item_ids.len() < SUMMARY_CHANGED_ITEMS_CAP {
                    changed_item_ids.push(item_id.clone());
                }
            }
        }
        for breakage in &delta.transition_breakages {
            push_warning(format!(
                "transition `{}`: {}",
                breakage.transition_id, breakage.message
            ));
        }
        for warning in &delta.warnings {
            push_warning(warning.clone());
        }
    }

    ApplySummaryResult {
        revision,
        written,
        commands_applied: deltas.len(),
        changed_item_ids,
        changed_item_count,
        changed_item_ids_truncated: changed_item_count > SUMMARY_CHANGED_ITEMS_CAP,
        warnings,
        warnings_truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::commands::{TransitionBreakage, TransitionBreakageReason};

    fn delta_with_items(items: &[&str]) -> SessionDelta {
        SessionDelta {
            revision: 2,
            command: "patchItems".into(),
            composition_id: None,
            changes: Vec::new(),
            affected_item_ids: items.iter().map(|s| (*s).to_owned()).collect(),
            affected_frame_ranges: Vec::new(),
            transition_breakages: Vec::new(),
            split_origins: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn summarize_apply_caps_changed_items_preserves_order_and_collects_warnings() {
        let mut deltas = Vec::new();
        for i in 0..80 {
            deltas.push(delta_with_items(&[&format!("item-{i}"), "item-0"]));
        }
        deltas[0].transition_breakages.push(TransitionBreakage {
            transition_id: "tr-1".into(),
            reason: TransitionBreakageReason::ClipDeleted,
            message: "Transition removed: clip deleted".into(),
            affected_clip_ids: vec!["item-0".into()],
        });
        deltas[1]
            .warnings
            .push("text item `item-1`: fontWeight 100 maps to normal (400)".into());

        let summary = summarize_apply(81, true, &deltas, &["ignored unknown key".into()]);
        assert_eq!(summary.revision, 81);
        assert!(summary.written);
        assert_eq!(summary.commands_applied, 80);
        assert_eq!(summary.changed_item_count, 80);
        assert_eq!(summary.changed_item_ids.len(), SUMMARY_CHANGED_ITEMS_CAP);
        assert!(summary.changed_item_ids_truncated);
        assert_eq!(summary.changed_item_ids[0], "item-0");
        assert_eq!(summary.changed_item_ids[49], "item-49");
        assert_eq!(
            summary.warnings,
            vec![
                "ignored unknown key".to_owned(),
                "transition `tr-1`: Transition removed: clip deleted".to_owned(),
                "text item `item-1`: fontWeight 100 maps to normal (400)".to_owned(),
            ]
        );
        assert!(!summary.warnings_truncated);

        let json = serde_json::to_value(&summary).expect("serialize summary");
        assert!(json.get("delta").is_none());
        assert!(json.get("deltas").is_none());
        assert!(
            json.get("errors").is_none(),
            "ApplySummaryResult must not emit an always-empty `errors` field"
        );
        assert_eq!(json["commandsApplied"], 80);
        assert_eq!(json["changedItemCount"], 80);
        assert_eq!(json["changedItemIdsTruncated"], true);
    }

    #[test]
    fn summarize_apply_uncapped_reports_not_truncated() {
        let deltas = vec![delta_with_items(&["b", "a"]), delta_with_items(&["a", "c"])];
        let summary = summarize_apply(3, false, &deltas, &[]);
        assert_eq!(summary.commands_applied, 2);
        assert_eq!(summary.changed_item_ids, vec!["b", "a", "c"]);
        assert_eq!(summary.changed_item_count, 3);
        assert!(!summary.changed_item_ids_truncated);
        assert!(summary.warnings.is_empty());
    }
}
