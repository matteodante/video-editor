use std::collections::HashMap;

use crate::commands::dispatch::{collect_command_scopes, collect_undo_replaced_compositions};
use crate::commands::types::{CompStackSnapshot, RedoCompositionSnapshot, RedoCompositionState};
use crate::commands::{
    COMMAND_CATALOG, Command, InverseOp, InversePair, SessionDelta, SessionError, apply_inverse,
    execute, validate_timeline_invariants,
};
use crate::project::Project;
use crate::project::io::{
    ShadowRemovalDiff, ShadowRemovalMap, apply_set_ui_meta, extract_ui_meta_from_project_json,
    save_session_project_json, serialize_session_project, update_ui_meta_from_composition_json,
    update_ui_meta_from_imported_template, update_ui_meta_from_insert_items_json,
    update_ui_meta_from_item_keyframes_json, update_ui_meta_from_patch_items_json,
    update_ui_meta_from_tracks_json, validate_extension_overlay,
};
use crate::ui_meta::{ExtensionOverlayMap, SessionUiMeta, UiMetaDiff, item_exists_in_project};

const DEFAULT_MAX_HISTORY: usize = 500;

#[derive(Clone, Debug)]
pub struct Session {
    project: Project,
    revision: u64,
    undo_stacks: HashMap<Option<String>, Vec<InversePair>>,
    redo_stacks: HashMap<Option<String>, Vec<InversePair>>,
    max_history: usize,
    dirty: bool,
    shadow_removals: ShadowRemovalMap,
    ui_meta: SessionUiMeta,
    extension_overlays: ExtensionOverlayMap,
}

impl Session {
    pub fn new(project: Project, initial_revision: u64) -> Self {
        Self {
            project,
            revision: initial_revision,
            undo_stacks: HashMap::new(),
            redo_stacks: HashMap::new(),
            max_history: DEFAULT_MAX_HISTORY,
            dirty: false,
            shadow_removals: ShadowRemovalMap::default(),
            ui_meta: SessionUiMeta::default(),
            extension_overlays: ExtensionOverlayMap::default(),
        }
    }

    pub fn set_max_history(&mut self, max_history: usize) {
        self.max_history = max_history.max(1);
        for stack in self.undo_stacks.values_mut() {
            if stack.len() > self.max_history {
                let excess = stack.len() - self.max_history;
                stack.drain(..excess);
            }
        }
    }

    pub fn from_json(json: &str, initial_revision: u64) -> Result<Self, SessionError> {
        let project = Project::parse(json).map_err(|e| SessionError::Parse { reason: e.0 })?;
        let mut session = Self::new(project, initial_revision);
        session.shadow_removals = ShadowRemovalMap::from_project_json(json);
        session.ui_meta = extract_ui_meta_from_project_json(json);
        session.ui_meta.prune_missing(&session.project);
        Ok(session)
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn ui_meta(&self) -> &SessionUiMeta {
        &self.ui_meta
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    pub fn set_media_paths(&mut self, extra: impl IntoIterator<Item = (String, String)>) {
        self.project.media.extend(extra);
    }

    pub fn set_item_extension_overlay(
        &mut self,
        composition_id: Option<&str>,
        item_id: &str,
        key: &str,
        value_json: Option<&str>,
    ) -> Result<(), SessionError> {
        if let Some(cid) = composition_id
            && !self.project.compositions.contains_key(cid)
        {
            return Err(SessionError::NotFound {
                what: format!("composition `{cid}`"),
            });
        }
        if !item_exists_in_project(&self.project, composition_id, item_id) {
            return Err(SessionError::NotFound {
                what: format!("item `{item_id}`"),
            });
        }
        let normalized = validate_extension_overlay(key, value_json)?;
        if self
            .extension_overlays
            .set(composition_id, item_id, key, normalized)
        {
            self.dirty = true;
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, SessionError> {
        serialize_session_project(
            &self.project,
            &self.shadow_removals,
            &self.ui_meta,
            &self.extension_overlays,
        )
        .map_err(|reason| SessionError::Parse { reason })
    }

    pub fn saved_project_json(
        &self,
        prior: Option<&str>,
        editor: Option<&str>,
    ) -> Result<String, SessionError> {
        save_session_project_json(
            &self.project,
            &self.shadow_removals,
            &self.ui_meta,
            &self.extension_overlays,
            prior,
            editor,
            self.revision,
        )
        .map_err(|reason| SessionError::Parse { reason })
    }

    pub fn catalog() -> &'static [crate::commands::CommandMeta] {
        COMMAND_CATALOG
    }

    pub fn undo_depth(&self, composition_id: Option<&str>) -> usize {
        self.undo_stacks
            .get(&composition_id.map(str::to_owned))
            .map_or(0, Vec::len)
    }

    pub fn redo_depth(&self, composition_id: Option<&str>) -> usize {
        self.redo_stacks
            .get(&composition_id.map(str::to_owned))
            .map_or(0, Vec::len)
    }

    /// Approximate heap bytes retained by all undo/redo entries (for telemetry & budget tests).
    pub fn estimated_history_bytes(&self) -> usize {
        let stack_bytes = |map: &HashMap<Option<String>, Vec<InversePair>>| -> usize {
            map.values()
                .flat_map(|v| v.iter())
                .map(|entry| {
                    std::mem::size_of::<InversePair>()
                        + entry.delta.command.len()
                        + entry
                            .delta
                            .affected_item_ids
                            .iter()
                            .map(|s| s.capacity() + std::mem::size_of::<String>())
                            .sum::<usize>()
                })
                .sum()
        };
        stack_bytes(&self.undo_stacks) + stack_bytes(&self.redo_stacks)
    }

    pub fn apply(
        &mut self,
        cmd: Command,
        base_revision: Option<u64>,
    ) -> Result<SessionDelta, SessionError> {
        if let Some(expected) = base_revision
            && expected != self.revision
        {
            return Err(SessionError::RevisionConflict {
                expected,
                actual: self.revision,
            });
        }
        let comp_key = cmd.composition_id().map(str::to_owned);
        let (undo_op, mut delta) = execute(&mut self.project, &cmd)?;
        let (old_shadow_removals, old_ui_meta) = self.sync_sidecars(&cmd, &undo_op);
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        let mut touched_scopes = Vec::new();
        let mut deleted_comp_ids = Vec::new();
        collect_command_scopes(&cmd, &undo_op, &mut touched_scopes, &mut deleted_comp_ids);
        let stashed = self.take_comp_stacks(&deleted_comp_ids, &comp_key);
        let pair = InversePair {
            undo: undo_op,
            cmd_replay: cmd,
            delta: delta.clone(),
            old_shadow_removals,
            old_ui_meta,
            stashed_comp_stacks: stashed,
            redo_state: None,
        };
        self.push_undo(comp_key.clone(), pair);
        self.redo_stacks.remove(&comp_key);
        for scope in touched_scopes {
            self.redo_stacks.remove(&scope);
        }
        Ok(delta)
    }

    pub fn undo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        let comp_key = composition_id.map(str::to_owned);
        let mut pair = self
            .undo_stacks
            .get_mut(&comp_key)
            .and_then(Vec::pop)
            .ok_or(SessionError::EmptyStack)?;
        let mut candidate_comp_ids = Vec::new();
        collect_undo_replaced_compositions(&pair.undo, &mut candidate_comp_ids);
        let pre_undo_comps: Vec<RedoCompositionSnapshot> = candidate_comp_ids
            .iter()
            .filter_map(|cid| {
                self.project
                    .compositions
                    .get(cid)
                    .map(|comp| RedoCompositionSnapshot {
                        id: cid.clone(),
                        comp: comp.clone(),
                        ui_meta: self.ui_meta.snapshot_composition(cid),
                        extension_overlays: self.extension_overlays.snapshot_composition(cid),
                    })
            })
            .collect();
        let shadow_before_undo = (!pre_undo_comps.is_empty() && !self.shadow_removals.is_empty())
            .then(|| self.shadow_removals.clone());

        let mut delta = match apply_inverse(&mut self.project, &pair.undo, &pair.delta.command) {
            Ok(d) => d,
            Err(err) => {
                self.undo_stacks.entry(comp_key).or_default().push(pair);
                return Err(err);
            }
        };
        if !pair.old_shadow_removals.is_empty() {
            self.shadow_removals.apply_diff(&pair.old_shadow_removals);
        }
        if !self.shadow_removals.is_empty() {
            self.shadow_removals.prune_missing(&self.project);
        }
        if let Some(diff) = &pair.old_ui_meta {
            self.ui_meta.apply_diff(diff);
        }
        if !self.ui_meta.is_empty() {
            self.ui_meta.prune_missing(&self.project);
        }
        if !self.extension_overlays.is_empty() {
            self.extension_overlays.prune_missing(&self.project);
        }
        if !pair.stashed_comp_stacks.is_empty() {
            let stashed = std::mem::take(&mut pair.stashed_comp_stacks);
            self.restore_comp_stacks(stashed, &comp_key);
        }

        let mut redo_state = RedoCompositionState::default();
        if !pre_undo_comps.is_empty() {
            let replaced_ids: Vec<String> = pre_undo_comps.iter().map(|s| s.id.clone()).collect();
            redo_state.comp_stacks = self.take_comp_stacks(&replaced_ids, &comp_key);
            redo_state.compositions = pre_undo_comps;
        }
        if let Some(before_shadow) = shadow_before_undo {
            redo_state.shadow_removals = self.shadow_removals.diff_to_revert(&before_shadow);
        }
        pair.redo_state = if !redo_state.compositions.is_empty()
            || !redo_state.shadow_removals.is_empty()
            || !redo_state.comp_stacks.is_empty()
        {
            Some(Box::new(redo_state))
        } else {
            None
        };

        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        self.redo_stacks.entry(comp_key).or_default().push(pair);
        Ok(delta)
    }

    pub fn redo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        let comp_key = composition_id.map(str::to_owned);
        let pair = self
            .redo_stacks
            .get_mut(&comp_key)
            .and_then(Vec::pop)
            .ok_or(SessionError::EmptyStack)?;
        let project_before_redo = pair
            .redo_state
            .as_ref()
            .is_some_and(|rs| !rs.compositions.is_empty())
            .then(|| self.project.clone());
        let (undo_op, mut delta) = match execute(&mut self.project, &pair.cmd_replay) {
            Ok(res) => res,
            Err(err) => {
                self.redo_stacks.entry(comp_key).or_default().push(pair);
                return Err(err);
            }
        };

        let mut overlaid_comp_ids: Vec<String> = Vec::new();
        if let Some(rs) = pair.redo_state.as_ref()
            && !rs.compositions.is_empty()
        {
            for snap in &rs.compositions {
                if self.project.compositions.contains_key(&snap.id) {
                    self.project
                        .compositions
                        .insert(snap.id.clone(), snap.comp.clone());
                    overlaid_comp_ids.push(snap.id.clone());
                }
            }
            if let Err(err) = self.validate_overlaid_compositions(&overlaid_comp_ids) {
                if let Some(prev_project) = project_before_redo {
                    self.project = prev_project;
                }
                self.redo_stacks.entry(comp_key).or_default().push(pair);
                return Err(err);
            }
        }

        let (old_shadow_removals, old_ui_meta) = self.sync_sidecars_with_redo(
            &pair.cmd_replay,
            &undo_op,
            pair.redo_state.as_deref(),
            &overlaid_comp_ids,
        );

        let mut touched_scopes = Vec::new();
        let mut deleted_comp_ids = Vec::new();
        collect_command_scopes(
            &pair.cmd_replay,
            &undo_op,
            &mut touched_scopes,
            &mut deleted_comp_ids,
        );
        for scope in touched_scopes {
            if scope != comp_key
                && !scope
                    .as_deref()
                    .is_some_and(|id| overlaid_comp_ids.iter().any(|oid| oid == id))
            {
                self.redo_stacks.remove(&scope);
            }
        }
        if let Some(rs) = pair.redo_state {
            self.restore_comp_stacks(rs.comp_stacks, &comp_key);
        }
        let stashed = self.take_comp_stacks(&deleted_comp_ids, &comp_key);

        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        let next_pair = InversePair {
            undo: undo_op,
            cmd_replay: pair.cmd_replay,
            delta: delta.clone(),
            old_shadow_removals,
            old_ui_meta,
            stashed_comp_stacks: stashed,
            redo_state: None,
        };
        self.push_undo(comp_key, next_pair);
        Ok(delta)
    }

    fn validate_overlaid_compositions(&self, comp_ids: &[String]) -> Result<(), SessionError> {
        if comp_ids.is_empty() {
            return Ok(());
        }
        self.project
            .refuse_cycles()
            .map_err(|e| SessionError::Invalid { reason: e.0 })?;
        for cid in comp_ids {
            if let Some(comp) = self.project.compositions.get(cid) {
                validate_timeline_invariants(&comp.timeline, Some(cid))?;
            }
        }
        Ok(())
    }

    fn take_comp_stacks(
        &mut self,
        comp_ids: &[String],
        active_key: &Option<String>,
    ) -> Vec<CompStackSnapshot> {
        let mut out = Vec::new();
        for cid in comp_ids {
            let key = Some(cid.clone());
            let undo = if &key != active_key {
                self.undo_stacks.remove(&key).unwrap_or_default()
            } else {
                Vec::new()
            };
            let redo = if &key != active_key {
                self.redo_stacks.remove(&key).unwrap_or_default()
            } else {
                Vec::new()
            };
            if !undo.is_empty() || !redo.is_empty() {
                out.push(CompStackSnapshot {
                    id: cid.clone(),
                    undo,
                    redo,
                });
            }
        }
        out
    }

    fn restore_comp_stacks(&mut self, stacks: Vec<CompStackSnapshot>, active_key: &Option<String>) {
        for stack in stacks {
            if !self.project.compositions.contains_key(&stack.id) {
                continue;
            }
            let key = Some(stack.id);
            if &key == active_key {
                continue;
            }
            if !stack.undo.is_empty() {
                self.undo_stacks.insert(key.clone(), stack.undo);
            }
            if !stack.redo.is_empty() {
                self.redo_stacks.insert(key, stack.redo);
            }
        }
    }

    fn sync_sidecars(
        &mut self,
        cmd: &Command,
        undo_op: &InverseOp,
    ) -> (ShadowRemovalDiff, Option<Box<UiMetaDiff>>) {
        self.sync_sidecars_with_redo(cmd, undo_op, None, &[])
    }

    fn sync_sidecars_with_redo(
        &mut self,
        cmd: &Command,
        undo_op: &InverseOp,
        redo_state: Option<&RedoCompositionState>,
        overlaid_comp_ids: &[String],
    ) -> (ShadowRemovalDiff, Option<Box<UiMetaDiff>>) {
        let has_redo_shadow = redo_state.is_some_and(|rs| !rs.shadow_removals.is_empty());
        let has_redo_comps = !overlaid_comp_ids.is_empty();
        let old_shadow_removals = if !self.shadow_removals.is_empty()
            || command_can_add_shadow_removals(cmd)
            || has_redo_shadow
        {
            let before = self.shadow_removals.clone();
            apply_shadow_removals_step(
                &mut self.shadow_removals,
                cmd,
                undo_op,
                &self.project,
                overlaid_comp_ids,
            );
            if let Some(rs) = redo_state
                && !rs.shadow_removals.is_empty()
            {
                self.shadow_removals.apply_diff(&rs.shadow_removals);
            }
            self.shadow_removals.prune_missing(&self.project);
            self.shadow_removals.diff_to_revert(&before)
        } else {
            ShadowRemovalDiff::default()
        };
        let old_ui_meta =
            if !self.ui_meta.is_empty() || command_can_add_ui_meta(cmd) || has_redo_comps {
                let before = self.ui_meta.clone();
                apply_ui_meta_step(
                    &mut self.ui_meta,
                    &mut self.extension_overlays,
                    cmd,
                    undo_op,
                    &self.project,
                );
                if let Some(rs) = redo_state {
                    for snap in &rs.compositions {
                        if overlaid_comp_ids.iter().any(|id| id == &snap.id) {
                            self.ui_meta.restore_composition(&snap.id, &snap.ui_meta);
                            self.extension_overlays
                                .restore_composition(&snap.id, &snap.extension_overlays);
                        }
                    }
                }
                self.ui_meta.prune_missing(&self.project);
                self.extension_overlays.prune_missing(&self.project);
                self.ui_meta.diff_to_revert(&before)
            } else {
                if !self.extension_overlays.is_empty() {
                    sync_extension_overlays_on_command(&mut self.extension_overlays, cmd);
                }
                if let Some(rs) = redo_state {
                    for snap in &rs.compositions {
                        if overlaid_comp_ids.iter().any(|id| id == &snap.id) {
                            self.extension_overlays
                                .restore_composition(&snap.id, &snap.extension_overlays);
                        }
                    }
                }
                if !self.extension_overlays.is_empty() {
                    self.extension_overlays.prune_missing(&self.project);
                }
                None
            };
        (old_shadow_removals, old_ui_meta)
    }

    fn push_undo(&mut self, comp_key: Option<String>, pair: InversePair) {
        let stack = self.undo_stacks.entry(comp_key).or_default();
        stack.push(pair);
        if stack.len() > self.max_history {
            let excess = stack.len() - self.max_history;
            stack.drain(..excess);
        }
    }
}

fn command_can_add_shadow_removals(cmd: &Command) -> bool {
    match cmd {
        Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::UpsertComposition { .. }
        | Command::ImportTemplatePackage { .. } => true,
        Command::Batch { commands, .. } => commands.iter().any(command_can_add_shadow_removals),
        _ => false,
    }
}

fn command_can_add_ui_meta(cmd: &Command) -> bool {
    match cmd {
        Command::SetTimelineInOut { .. }
        | Command::SetUiMeta { .. }
        | Command::SetTracks { .. }
        | Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::UpsertComposition { .. }
        | Command::ImportTemplatePackage { .. } => true,
        Command::Batch { commands, .. } => commands.iter().any(command_can_add_ui_meta),
        _ => false,
    }
}

fn apply_ui_meta_step(
    ui_meta: &mut SessionUiMeta,
    overlays: &mut ExtensionOverlayMap,
    cmd: &Command,
    undo_op: &InverseOp,
    project: &Project,
) {
    if let (Command::Batch { commands, .. }, InverseOp::RestoreBatch { steps, .. }) = (cmd, undo_op)
    {
        for (sub_cmd, (sub_undo, _)) in commands.iter().zip(steps.iter()) {
            apply_ui_meta_step(ui_meta, overlays, sub_cmd, sub_undo, project);
        }
        return;
    }
    match cmd {
        Command::SetTimelineInOut {
            composition_id,
            in_point,
            out_point,
            auto_mark,
        } => {
            ui_meta.set_in_out(
                composition_id.as_deref(),
                *in_point,
                *out_point,
                auto_mark.clone(),
            );
        }
        Command::SetUiMeta {
            composition_id,
            tracks_json,
            items_json,
            composition_json,
            separated_vector_properties_json,
        } => {
            apply_set_ui_meta(
                ui_meta,
                composition_id.as_deref(),
                tracks_json.as_deref(),
                items_json.as_deref(),
                composition_json.as_deref(),
                separated_vector_properties_json.as_deref(),
            );
        }
        Command::SetTracks {
            composition_id,
            tracks_json,
            ..
        } => {
            update_ui_meta_from_tracks_json(ui_meta, composition_id.as_deref(), tracks_json);
        }
        Command::InsertItems {
            composition_id,
            items_json,
            ..
        } => {
            update_ui_meta_from_insert_items_json(ui_meta, composition_id.as_deref(), items_json);
        }
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => {
            update_ui_meta_from_patch_items_json(
                ui_meta,
                overlays,
                composition_id.as_deref(),
                patches_json,
            );
        }
        Command::UpsertComposition {
            composition_json, ..
        } => {
            update_ui_meta_from_composition_json(ui_meta, composition_json);
        }
        Command::ImportTemplatePackage { package_json } => {
            if let InverseOp::RemoveImportedTemplate { compositions, .. } = undo_op {
                update_ui_meta_from_imported_template(ui_meta, package_json, compositions);
            }
        }
        Command::SetItemKeyframes {
            composition_id,
            item_id,
            keyframes_json,
        } => {
            update_ui_meta_from_item_keyframes_json(
                ui_meta,
                composition_id.as_deref(),
                item_id,
                keyframes_json.as_deref(),
            );
        }
        Command::SetKeyframe {
            composition_id,
            item_id,
            property,
            ..
        } => {
            if matches!(property.as_str(), "position" | "scale" | "anchor") {
                ui_meta.clear_separated_vector_property(
                    composition_id.as_deref(),
                    item_id,
                    property,
                );
            }
        }
        Command::DuplicateItems {
            composition_id,
            copies,
            ..
        } => {
            for copy in copies {
                ui_meta.clone_for_duplicate(
                    composition_id.as_deref(),
                    &copy.source_id,
                    &copy.new_id,
                );
            }
        }
        Command::DeleteSourceRanges { composition_id, .. } => {
            ui_meta.inherit_by_origin(composition_id.as_deref(), project);
        }
        _ => {}
    }
    match undo_op {
        InverseOp::RestoreSplit {
            composition_id,
            left_item_id,
            right_item_id,
            ..
        } => ui_meta.clone_for_split(composition_id.as_deref(), left_item_id, right_item_id),
        InverseOp::RestoreNleEdit {
            composition_id,
            undo,
        } => {
            for (src_id, new_id) in &undo.split_origins {
                ui_meta.clone_for_split(composition_id.as_deref(), src_id, new_id);
            }
        }
        _ => {}
    }
}

fn sync_extension_overlays_on_command(overlays: &mut ExtensionOverlayMap, cmd: &Command) {
    match cmd {
        Command::Batch { commands, .. } => {
            for sub in commands {
                sync_extension_overlays_on_command(overlays, sub);
            }
        }
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => {
            let mut scratch = SessionUiMeta::default();
            update_ui_meta_from_patch_items_json(
                &mut scratch,
                overlays,
                composition_id.as_deref(),
                patches_json,
            );
        }
        _ => {}
    }
}

fn apply_shadow_removals_step(
    map: &mut ShadowRemovalMap,
    cmd: &Command,
    undo_op: &InverseOp,
    project: &Project,
    overlaid_comp_ids: &[String],
) {
    if let (Command::Batch { commands, .. }, InverseOp::RestoreBatch { steps, .. }) = (cmd, undo_op)
    {
        for (sub_cmd, (sub_undo, _)) in commands.iter().zip(steps.iter()) {
            apply_shadow_removals_step(map, sub_cmd, sub_undo, project, overlaid_comp_ids);
        }
        return;
    }
    match cmd {
        Command::InsertItems {
            composition_id,
            items_json,
            ..
        } => map.update_from_items_json(composition_id.as_deref(), items_json),
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => map.update_from_patch_items_json(composition_id.as_deref(), patches_json),
        Command::UpsertComposition {
            composition_json, ..
        } => {
            let is_overlaid = matches!(
                undo_op,
                InverseOp::RestoreUpsertedComposition { id, .. }
                    if overlaid_comp_ids.iter().any(|oid| oid == id)
            );
            if !is_overlaid {
                map.update_from_composition_json(composition_json);
            }
        }
        Command::DuplicateItems {
            composition_id,
            copies,
            ..
        } => {
            for copy in copies {
                map.clone_for_split(composition_id.as_deref(), &copy.source_id, &copy.new_id);
            }
        }
        Command::DeleteSourceRanges { composition_id, .. } => {
            map.inherit_by_origin(composition_id.as_deref(), project);
        }
        _ => {}
    }
    match undo_op {
        InverseOp::RestoreSplit {
            composition_id,
            left_item_id,
            right_item_id,
            ..
        } => map.clone_for_split(composition_id.as_deref(), left_item_id, right_item_id),
        InverseOp::RestoreNleEdit {
            composition_id,
            undo,
        } => {
            for (src_id, new_id) in &undo.split_origins {
                map.clone_for_split(composition_id.as_deref(), src_id, new_id);
            }
            if !undo.join_merges.is_empty() {
                map.merge_for_join(composition_id.as_deref(), &undo.join_merges);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::commands::InverseOp;

    #[test]
    fn undo_and_redo_restore_popped_entry_on_error() {
        let doc = r#"{
            "schemaVersion": "2.1",
            "id": "p-undo-err",
            "name": "UndoErr",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "order": 0, "visible": true }],
                "items": [{ "id": "i1", "type": "image", "trackId": "t0", "from": 0, "durationInFrames": 30, "mediaId": "m0" }]
            }
        }"#;
        let mut s = Session::from_json(doc, 1).unwrap();
        s.apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "i1".into(),
                new_from: 10,
                new_track_id: None,
            },
            None,
        )
        .unwrap();
        assert_eq!(s.undo_depth(None), 1);

        // Corrupt the undo target so apply_inverse returns Err(NotFound): stack entry must be restored!
        s.undo_stacks.get_mut(&None).unwrap()[0].undo = InverseOp::RestoreMove {
            composition_id: None,
            item_id: "missing-item".into(),
            old_from: 0,
            old_track_id: "t0".into(),
        };
        assert!(s.undo(None).is_err());
        assert_eq!(
            s.undo_depth(None),
            1,
            "failed undo must push popped pair back onto undo_stacks"
        );

        // Same for redo: failed execute must push popped pair back onto redo_stacks!
        let mut bad_redo = s.undo_stacks.get_mut(&None).unwrap().pop().unwrap();
        bad_redo.cmd_replay = Command::MoveItem {
            composition_id: None,
            item_id: "missing-item".into(),
            new_from: 20,
            new_track_id: None,
        };
        s.redo_stacks.entry(None).or_default().push(bad_redo);
        assert_eq!(s.redo_depth(None), 1);
        assert!(s.redo(None).is_err());
        assert_eq!(
            s.redo_depth(None),
            1,
            "failed redo must push popped pair back onto redo_stacks"
        );
    }
}
