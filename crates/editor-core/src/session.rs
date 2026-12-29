#[path = "session_tx.rs"]
mod session_tx;

use std::collections::HashMap;
use std::sync::Arc;

pub use session_tx::{ApplyTransaction, RedoTransaction, UndoTransaction};

use crate::commands::dispatch::sidecars::{
    apply_shadow_removals_step, apply_ui_meta_step, command_can_add_shadow_removals,
    command_can_add_ui_meta, command_may_remove_entities, command_touches_extension_overlays,
    command_touches_shadow_removals, command_touches_ui_meta, sync_extension_overlays_on_command,
};
use crate::commands::dispatch::{
    collect_direct_item_scopes, collect_existing_replaced_compositions,
};
use crate::commands::types::{CompStackSnapshot, RedoCompositionState};
use crate::commands::{
    COMMAND_CATALOG, Command, InverseOp, InversePair, SessionDelta, SessionError,
    execute_with_lookups, validate_timeline_invariants,
};
use crate::compose::SceneLookups;
use crate::project::Project;
use crate::project::io::{
    ParsedProjectDocument, ShadowRemovalDiff, ShadowRemovalMap, save_session_project_json,
    save_session_project_json_with_prior_value, serialize_session_delta_patch,
    serialize_session_project, validate_extension_overlay,
};
use crate::ui_meta::{ExtensionOverlayMap, SessionUiMeta, UiMetaDiff, item_exists_in_project};

const DEFAULT_MAX_HISTORY: usize = 500;

#[derive(Clone, Debug)]
pub struct Session {
    project: Project,
    revision: u64,
    undo_stacks: HashMap<Option<String>, Vec<Arc<InversePair>>>,
    redo_stacks: HashMap<Option<String>, Vec<Arc<InversePair>>>,
    max_history: usize,
    dirty: bool,
    shadow_removals: ShadowRemovalMap,
    ui_meta: SessionUiMeta,
    extension_overlays: ExtensionOverlayMap,
    scope_revisions: HashMap<Option<String>, u64>,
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
            scope_revisions: HashMap::new(),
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
        let parsed =
            ParsedProjectDocument::parse(json).map_err(|e| SessionError::Parse { reason: e.0 })?;
        Self::from_parsed_document(&parsed, initial_revision)
    }

    /// Constructs a [`Session`] from an already-parsed [`ParsedProjectDocument`] in a single JSON
    /// parse pass (project model, shadow removals, and UI display metadata).
    pub fn from_parsed_document(
        doc: &ParsedProjectDocument,
        initial_revision: u64,
    ) -> Result<Self, SessionError> {
        let project = doc
            .parse_project()
            .map_err(|e| SessionError::Parse { reason: e.0 })?;
        let mut session = Self::new(project, initial_revision);
        session.shadow_removals = doc.extract_shadow_removals();
        session.ui_meta = doc.extract_ui_meta();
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

    pub fn has_extension_overlays(&self) -> bool {
        !self.extension_overlays.is_empty()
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

    /// Serializes a compact incremental JSON patch for single-scope, in-place item updates, or
    /// returns `None` when the UI should project a full snapshot instead.
    pub fn delta_patch_json(&self, delta: &SessionDelta) -> Option<String> {
        let comp_key = delta.composition_id.clone();
        // Match `delta.revision` (NOT `applied_revision`, which retains the original scope token on
        // `redo()` and therefore never equals the newly incremented redo `delta.revision`).
        let active_pair = self
            .undo_stacks
            .get(&comp_key)
            .and_then(|s| s.last())
            .filter(|p| p.delta.revision == delta.revision)
            .or_else(|| self.redo_stacks.get(&comp_key).and_then(|s| s.last()));
        if active_pair.is_some_and(|p| p.scope_prev_revs.len() > 1) {
            return None;
        }
        serialize_session_delta_patch(
            &self.project,
            &self.shadow_removals,
            &self.ui_meta,
            &self.extension_overlays,
            delta,
            active_pair.map(|p| &p.cmd_replay),
        )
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

    pub fn saved_project_json_with_prior(
        &self,
        prior: Option<&ParsedProjectDocument>,
        editor: Option<&str>,
    ) -> Result<String, SessionError> {
        save_session_project_json_with_prior_value(
            &self.project,
            &self.shadow_removals,
            &self.ui_meta,
            &self.extension_overlays,
            prior.map(ParsedProjectDocument::as_value),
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
        let stack_bytes = |map: &HashMap<Option<String>, Vec<Arc<InversePair>>>| -> usize {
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
        self.apply_with_lookups(cmd, base_revision, SceneLookups::default())
    }

    pub fn apply_with_lookups(
        &mut self,
        cmd: Command,
        base_revision: Option<u64>,
        lookups: SceneLookups<'_>,
    ) -> Result<SessionDelta, SessionError> {
        let (delta, _tx) = self.apply_transactional_with_lookups(cmd, base_revision, lookups)?;
        Ok(delta)
    }

    /// The project as `cmd` would leave it. The session keeps nothing of it: no revision, no undo
    /// step.
    pub fn preview(&self, cmd: &Command) -> Result<Project, SessionError> {
        self.preview_with_lookups(cmd, SceneLookups::default())
    }

    /// Like [`Self::preview`], supplying optional font and 3D model-bounds lookups.
    pub fn preview_with_lookups(
        &self,
        cmd: &Command,
        lookups: SceneLookups<'_>,
    ) -> Result<Project, SessionError> {
        let mut project = self.project.clone();
        execute_with_lookups(&mut project, cmd, lookups)?;
        Ok(project)
    }

    pub fn undo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        let (delta, _tx) = self.undo_transactional(composition_id)?;
        Ok(delta)
    }

    pub fn redo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        self.redo_with_lookups(composition_id, SceneLookups::default())
    }

    pub fn redo_with_lookups(
        &mut self,
        composition_id: Option<&str>,
        lookups: SceneLookups<'_>,
    ) -> Result<SessionDelta, SessionError> {
        let (delta, _tx) = self.redo_transactional_with_lookups(composition_id, lookups)?;
        Ok(delta)
    }

    fn scope_rev(&self, scope: &Option<String>) -> u64 {
        self.scope_revisions.get(scope).copied().unwrap_or(0)
    }

    fn set_scope_rev(&mut self, scope: Option<String>, rev: u64) {
        if rev == 0 {
            self.scope_revisions.remove(&scope);
        } else {
            self.scope_revisions.insert(scope, rev);
        }
    }

    fn is_rev_chain_only_from_comps(
        &self,
        scope: &Option<String>,
        mut cur_rev: u64,
        target_rev: u64,
        allowed_comps: &[String],
    ) -> bool {
        let max_hops = self
            .max_history
            .saturating_mul(allowed_comps.len().max(1))
            .saturating_add(1);
        for _ in 0..max_hops {
            if cur_rev == target_rev {
                return true;
            }
            let prev = allowed_comps.iter().find_map(|cid| {
                self.undo_stacks
                    .get(&Some(cid.clone()))?
                    .iter()
                    .find_map(|entry| {
                        (entry.applied_revision == cur_rev)
                            .then(|| {
                                entry
                                    .scope_prev_revs
                                    .iter()
                                    .find(|(s, _)| s == scope)
                                    .map(|(_, prev_rev)| *prev_rev)
                            })
                            .flatten()
                    })
            });
            let Some(next_rev) = prev else {
                return false;
            };
            cur_rev = next_rev;
        }
        cur_rev == target_rev
    }

    fn advance_direct_scope_revisions(
        &mut self,
        cmd: &Command,
        comp_key: &Option<String>,
        new_rev: u64,
    ) -> Vec<(Option<String>, u64)> {
        let mut scopes = vec![comp_key.clone()];
        collect_direct_item_scopes(cmd, &mut scopes);
        let prev_revs: Vec<(Option<String>, u64)> = scopes
            .iter()
            .map(|s| (s.clone(), self.scope_rev(s)))
            .collect();
        for scope in scopes {
            self.scope_revisions.insert(scope, new_rev);
        }
        prev_revs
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

    fn record_preserved_comp_states(
        &self,
        undo_op: &InverseOp,
        active_key: &Option<String>,
    ) -> Vec<(String, usize, u64)> {
        let mut existing = Vec::new();
        collect_existing_replaced_compositions(undo_op, &mut existing);
        existing
            .into_iter()
            .filter_map(|cid| {
                let key = Some(cid.clone());
                if &key == active_key {
                    return None;
                }
                let depth = self.undo_stacks.get(&key).map_or(0, Vec::len);
                let scope_rev = self.scope_rev(&key);
                (depth > 0 || scope_rev != 0).then_some((cid, depth, scope_rev))
            })
            .collect()
    }

    fn take_comp_stacks(
        &mut self,
        comp_ids: &[String],
        active_key: &Option<String>,
    ) -> Vec<CompStackSnapshot> {
        let targets: Vec<(String, usize, u64)> =
            comp_ids.iter().map(|id| (id.clone(), 0, 0)).collect();
        self.take_comp_stacks_from(&targets, active_key)
    }

    fn take_comp_stacks_from(
        &mut self,
        targets: &[(String, usize, u64)],
        active_key: &Option<String>,
    ) -> Vec<CompStackSnapshot> {
        let mut out = Vec::new();
        for (cid, keep_depth, keep_scope_rev) in targets {
            let key = Some(cid.clone());
            if &key == active_key {
                continue;
            }
            let saved_scope_rev = self.scope_rev(&key);
            let undo = if *keep_depth == 0 {
                self.undo_stacks.remove(&key).unwrap_or_default()
            } else if let Some(stack) = self.undo_stacks.get_mut(&key) {
                let split_at = (*keep_depth).min(stack.len());
                let taken = stack.split_off(split_at);
                if stack.is_empty() {
                    self.undo_stacks.remove(&key);
                }
                taken
            } else {
                Vec::new()
            };
            let redo = self.redo_stacks.remove(&key).unwrap_or_default();
            self.set_scope_rev(key, *keep_scope_rev);
            if !undo.is_empty() || !redo.is_empty() || saved_scope_rev != 0 {
                out.push(CompStackSnapshot {
                    id: cid.clone(),
                    undo,
                    redo,
                    scope_rev: saved_scope_rev,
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
                let dst = self.undo_stacks.entry(key.clone()).or_default();
                dst.extend(stack.undo);
                if dst.len() > self.max_history {
                    let excess = dst.len() - self.max_history;
                    dst.drain(..excess);
                }
            }
            if !stack.redo.is_empty() {
                self.redo_stacks.insert(key.clone(), stack.redo);
            }
            self.set_scope_rev(key, stack.scope_rev);
        }
    }

    fn sync_sidecars(
        &mut self,
        cmd: &Command,
        undo_op: &InverseOp,
    ) -> (ShadowRemovalDiff, Option<Box<UiMetaDiff>>) {
        self.sync_sidecars_with_redo(cmd, undo_op, None, &[], &[])
    }

    fn sync_sidecars_with_redo(
        &mut self,
        cmd: &Command,
        undo_op: &InverseOp,
        redo_state: Option<&RedoCompositionState>,
        overlaid_comp_ids: &[String],
        existed_before_redo: &[String],
    ) -> (ShadowRemovalDiff, Option<Box<UiMetaDiff>>) {
        let has_redo_shadow = redo_state.is_some_and(|rs| !rs.shadow_removals.is_empty());
        let has_redo_comps = !overlaid_comp_ids.is_empty();
        let may_remove = command_may_remove_entities(cmd);
        let run_shadow = (!self.shadow_removals.is_empty()
            && command_touches_shadow_removals(cmd, undo_op))
            || command_can_add_shadow_removals(cmd)
            || has_redo_shadow;
        let old_shadow_removals = if run_shadow {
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
            if may_remove || has_redo_comps {
                self.shadow_removals.prune_missing(&self.project);
            }
            self.shadow_removals.diff_to_revert(&before)
        } else {
            ShadowRemovalDiff::default()
        };
        let run_ui_meta = (!self.ui_meta.is_empty() && command_touches_ui_meta(cmd, undo_op))
            || command_can_add_ui_meta(cmd)
            || has_redo_comps;
        let old_ui_meta = if run_ui_meta {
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
                        crate::commands::composition_fps::apply_redo_wrappers_ui_meta(
                            &mut self.ui_meta,
                            &snap.wrappers,
                        );
                        if snap.was_removed && !existed_before_redo.iter().any(|id| id == &snap.id)
                        {
                            self.extension_overlays
                                .restore_composition(&snap.id, &snap.extension_overlays);
                        }
                    }
                }
            }
            if may_remove || has_redo_comps {
                self.ui_meta.prune_missing(&self.project);
                self.extension_overlays.prune_missing(&self.project);
            }
            self.ui_meta.diff_to_revert(&before)
        } else {
            if !self.extension_overlays.is_empty()
                && (command_touches_extension_overlays(cmd) || may_remove)
            {
                sync_extension_overlays_on_command(&mut self.extension_overlays, cmd);
                if may_remove {
                    self.extension_overlays.prune_missing(&self.project);
                }
            }
            None
        };
        (old_shadow_removals, old_ui_meta)
    }

    fn push_undo_returning_evicted(
        &mut self,
        comp_key: Option<String>,
        pair: InversePair,
    ) -> Vec<Arc<InversePair>> {
        let stack = self.undo_stacks.entry(comp_key).or_default();
        stack.push(Arc::new(pair));
        if stack.len() > self.max_history {
            let excess = stack.len() - self.max_history;
            stack.drain(..excess).collect()
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
