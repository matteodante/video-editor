use std::sync::Arc;

use crate::commands::dispatch::sidecars::{
    command_may_remove_entities, command_touches_extension_overlays, inverse_may_remove_entities,
};
use crate::commands::dispatch::{
    collect_command_scopes, collect_undo_removed_compositions, collect_undo_replaced_compositions,
};
use crate::commands::types::{InversePair, RedoCompositionSnapshot, RedoCompositionState};
use crate::commands::{
    Command, SessionDelta, SessionError, apply_inverse, execute_with_lookups,
    validate_timeline_invariants,
};
use crate::compose::SceneLookups;
use crate::project::Project;
use crate::ui_meta::ExtensionOverlayMap;

use super::Session;

/// Lightweight rollback token for [`Session::apply_transactional_with_lookups`].
///
/// Captures only evicted/cleared stack pointers and revision flags (zero `Project` or `Session`
/// clone on the happy path). Dropping the token commits the mutation.
pub struct ApplyTransaction {
    comp_key: Option<String>,
    prev_revision: u64,
    prev_dirty: bool,
    prev_warnings_len: usize,
    evicted_undo: Vec<Arc<InversePair>>,
    cleared_redos: Vec<(Option<String>, Vec<Arc<InversePair>>)>,
    prev_extension_overlays: Option<ExtensionOverlayMap>,
}

/// Lightweight rollback token for [`Session::undo_transactional`].
pub struct UndoTransaction {
    comp_key: Option<String>,
    prev_revision: u64,
    prev_dirty: bool,
    prev_warnings_len: usize,
    prev_scope_revs: Vec<(Option<String>, u64)>,
    cleared_cross_redos: Vec<(Option<String>, Vec<Arc<InversePair>>)>,
    prev_extension_overlays: Option<ExtensionOverlayMap>,
}

/// Lightweight rollback token for [`Session::redo_transactional_with_lookups`].
pub struct RedoTransaction {
    comp_key: Option<String>,
    prev_revision: u64,
    prev_dirty: bool,
    prev_warnings_len: usize,
    prev_scope_revs: Vec<(Option<String>, u64)>,
    evicted_undo: Vec<Arc<InversePair>>,
    cleared_cross_redos: Vec<(Option<String>, Vec<Arc<InversePair>>)>,
    prev_extension_overlays: Option<ExtensionOverlayMap>,
    saved_redo_state: Option<Box<RedoCompositionState>>,
    /// Only populated for rare redos that overlay nested compositions (`redo_state.compositions`).
    prev_project_for_overlay: Option<Project>,
}

impl Session {
    pub fn apply_transactional_with_lookups(
        &mut self,
        cmd: Command,
        base_revision: Option<u64>,
        lookups: SceneLookups<'_>,
    ) -> Result<(SessionDelta, ApplyTransaction), SessionError> {
        if let Some(expected) = base_revision
            && expected != self.revision
        {
            return Err(SessionError::RevisionConflict {
                expected,
                actual: self.revision,
            });
        }
        let comp_key = cmd.composition_id().map(str::to_owned);
        let prev_revision = self.revision;
        let prev_dirty = self.dirty;
        let prev_warnings_len = self.project.warnings.len();
        let prev_extension_overlays = (!self.extension_overlays.is_empty()
            && (command_may_remove_entities(&cmd) || command_touches_extension_overlays(&cmd)))
        .then(|| self.extension_overlays.clone());

        let (undo_op, mut delta) = execute_with_lookups(&mut self.project, &cmd, lookups)?;
        let (old_shadow_removals, old_ui_meta) = self.sync_sidecars(&cmd, &undo_op);
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        let mut touched_scopes = Vec::new();
        let mut deleted_comp_ids = Vec::new();
        collect_command_scopes(&cmd, &undo_op, &mut touched_scopes, &mut deleted_comp_ids);
        let preserved_comp_states = self.record_preserved_comp_states(&undo_op, &comp_key);
        let scope_prev_revs = self.advance_direct_scope_revisions(&cmd, &comp_key, self.revision);
        let stashed = self.take_comp_stacks(&deleted_comp_ids, &comp_key);
        let pair = InversePair {
            undo: undo_op,
            cmd_replay: cmd,
            delta: delta.clone(),
            old_shadow_removals,
            old_ui_meta,
            stashed_comp_stacks: stashed,
            preserved_comp_states,
            redo_state: None,
            applied_revision: self.revision,
            scope_prev_revs,
        };
        let evicted_undo = self.push_undo_returning_evicted(comp_key.clone(), pair);
        let mut cleared_redos = Vec::new();
        if let Some(stack) = self.redo_stacks.remove(&comp_key) {
            cleared_redos.push((comp_key.clone(), stack));
        }
        for scope in touched_scopes {
            if let Some(stack) = self.redo_stacks.remove(&scope) {
                cleared_redos.push((scope, stack));
            }
        }
        Ok((
            delta,
            ApplyTransaction {
                comp_key,
                prev_revision,
                prev_dirty,
                prev_warnings_len,
                evicted_undo,
                cleared_redos,
                prev_extension_overlays,
            },
        ))
    }

    /// Atomically reverts a committed [`ApplyTransaction`] via its inverse op without having
    /// cloned the `Session` beforehand.
    pub fn rollback_apply(&mut self, tx: ApplyTransaction) {
        let Some(pair_arc) = self.undo_stacks.get_mut(&tx.comp_key).and_then(Vec::pop) else {
            return;
        };
        if !tx.evicted_undo.is_empty() {
            let stack = self.undo_stacks.entry(tx.comp_key.clone()).or_default();
            let mut restored = tx.evicted_undo;
            restored.append(stack);
            *stack = restored;
        } else if self
            .undo_stacks
            .get(&tx.comp_key)
            .is_some_and(Vec::is_empty)
        {
            self.undo_stacks.remove(&tx.comp_key);
        }
        let pair = Arc::unwrap_or_clone(pair_arc);
        let inv_res = apply_inverse(&mut self.project, &pair.undo, &pair.delta.command);
        debug_assert!(
            inv_res.is_ok(),
            "rollback_apply inverse failed: {inv_res:?}"
        );
        if !pair.old_shadow_removals.is_empty() {
            self.shadow_removals.apply_diff(&pair.old_shadow_removals);
        }
        if let Some(diff) = &pair.old_ui_meta {
            self.ui_meta.apply_diff(diff);
        }
        if let Some(ov) = tx.prev_extension_overlays {
            self.extension_overlays = ov;
        }
        if !pair.stashed_comp_stacks.is_empty() {
            self.restore_comp_stacks(pair.stashed_comp_stacks, &tx.comp_key);
        }
        for (scope, prev_rev) in &pair.scope_prev_revs {
            self.set_scope_rev(scope.clone(), *prev_rev);
        }
        for (scope, stack) in tx.cleared_redos {
            self.redo_stacks.insert(scope, stack);
        }
        self.revision = tx.prev_revision;
        self.dirty = tx.prev_dirty;
        self.project.warnings.truncate(tx.prev_warnings_len);
    }

    pub fn undo_transactional(
        &mut self,
        composition_id: Option<&str>,
    ) -> Result<(SessionDelta, UndoTransaction), SessionError> {
        let comp_key = composition_id.map(str::to_owned);
        let mut pair = self
            .undo_stacks
            .get_mut(&comp_key)
            .and_then(Vec::pop)
            .map(Arc::unwrap_or_clone)
            .ok_or(SessionError::EmptyStack)?;
        let mut removed_comps = Vec::new();
        collect_undo_removed_compositions(&pair.undo, &mut removed_comps);
        let pre_undo_own_rev = self.scope_rev(&comp_key);
        for (scope, _) in &pair.scope_prev_revs {
            if scope
                .as_deref()
                .is_some_and(|cid| !self.project.compositions.contains_key(cid))
            {
                continue;
            }
            let actual_rev = self.scope_rev(scope);
            if actual_rev != pair.applied_revision {
                let caused_by_removed_comp = scope == &comp_key
                    && !removed_comps.is_empty()
                    && self.is_rev_chain_only_from_comps(
                        scope,
                        actual_rev,
                        pair.applied_revision,
                        &removed_comps,
                    );
                if !caused_by_removed_comp {
                    self.undo_stacks
                        .entry(comp_key)
                        .or_default()
                        .push(Arc::new(pair));
                    return Err(SessionError::Invalid {
                        reason: "cannot undo edit because another timeline has newer changes; undo those changes first".into(),
                    });
                }
            }
        }
        let prev_revision = self.revision;
        let prev_dirty = self.dirty;
        let prev_warnings_len = self.project.warnings.len();
        let prev_scope_revs: Vec<(Option<String>, u64)> = pair
            .scope_prev_revs
            .iter()
            .map(|(s, _)| (s.clone(), self.scope_rev(s)))
            .collect();
        let may_remove = inverse_may_remove_entities(&pair.undo);
        let prev_extension_overlays = (!self.extension_overlays.is_empty() && may_remove)
            .then(|| self.extension_overlays.clone());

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
                        wrappers: crate::commands::composition_fps::snapshot_redo_wrappers(
                            &self.project,
                            &self.ui_meta,
                            cid,
                        ),
                        was_removed: false,
                    })
            })
            .collect();
        let shadow_before_undo = (!pre_undo_comps.is_empty() && !self.shadow_removals.is_empty())
            .then(|| self.shadow_removals.clone());

        let mut delta = match apply_inverse(&mut self.project, &pair.undo, &pair.delta.command) {
            Ok(d) => d,
            Err(err) => {
                self.undo_stacks
                    .entry(comp_key)
                    .or_default()
                    .push(Arc::new(pair));
                return Err(err);
            }
        };
        if !pair.old_shadow_removals.is_empty() {
            self.shadow_removals.apply_diff(&pair.old_shadow_removals);
        }
        if may_remove && !self.shadow_removals.is_empty() {
            self.shadow_removals.prune_missing(&self.project);
        }
        if let Some(diff) = &pair.old_ui_meta {
            self.ui_meta.apply_diff(diff);
        }
        if may_remove && !self.ui_meta.is_empty() {
            self.ui_meta.prune_missing(&self.project);
        }
        if may_remove && !self.extension_overlays.is_empty() {
            self.extension_overlays.prune_missing(&self.project);
        }
        if !pair.stashed_comp_stacks.is_empty() {
            let stashed = std::mem::take(&mut pair.stashed_comp_stacks);
            self.restore_comp_stacks(stashed, &comp_key);
        }

        let mut redo_state = RedoCompositionState::default();
        if !pre_undo_comps.is_empty() {
            let mut split_targets = Vec::with_capacity(pre_undo_comps.len());
            for mut snap in pre_undo_comps {
                let removed = !self.project.compositions.contains_key(&snap.id);
                snap.was_removed = removed;
                if !removed {
                    snap.extension_overlays = ExtensionOverlayMap::default();
                }
                let (keep_depth, keep_scope_rev) = if removed {
                    (0, 0)
                } else {
                    pair.preserved_comp_states
                        .iter()
                        .find(|(id, _, _)| id == &snap.id)
                        .map_or((0, 0), |(_, depth, rev)| (*depth, *rev))
                };
                split_targets.push((snap.id.clone(), keep_depth, keep_scope_rev));
                redo_state.compositions.push(snap);
            }
            redo_state.comp_stacks = self.take_comp_stacks_from(&split_targets, &comp_key);
        }
        if pre_undo_own_rev != pair.applied_revision {
            redo_state.restored_own_scope_rev = Some(pre_undo_own_rev);
        }
        if let Some(before_shadow) = shadow_before_undo {
            redo_state.shadow_removals = self.shadow_removals.diff_to_revert(&before_shadow);
        }
        pair.redo_state = if !redo_state.compositions.is_empty()
            || !redo_state.shadow_removals.is_empty()
            || !redo_state.comp_stacks.is_empty()
            || redo_state.restored_own_scope_rev.is_some()
        {
            Some(Box::new(redo_state))
        } else {
            None
        };

        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        let mut cleared_cross_redos = Vec::new();
        for (scope, prev_rev) in &pair.scope_prev_revs {
            self.set_scope_rev(scope.clone(), *prev_rev);
            if scope != &comp_key
                && let Some(stack) = self.redo_stacks.remove(scope)
            {
                cleared_cross_redos.push((scope.clone(), stack));
            }
        }
        self.redo_stacks
            .entry(comp_key.clone())
            .or_default()
            .push(Arc::new(pair));
        Ok((
            delta,
            UndoTransaction {
                comp_key,
                prev_revision,
                prev_dirty,
                prev_warnings_len,
                prev_scope_revs,
                cleared_cross_redos,
                prev_extension_overlays,
            },
        ))
    }

    pub fn rollback_undo_with_lookups(
        &mut self,
        tx: UndoTransaction,
        lookups: SceneLookups<'_>,
    ) -> Result<(), SessionError> {
        let (_, rtx) = match self.redo_transactional_with_lookups(tx.comp_key.as_deref(), lookups) {
            Ok(res) => res,
            Err(err) => {
                debug_assert!(false, "rollback_undo_with_lookups replay failed: {err}");
                return Err(err);
            }
        };
        for (scope, stack) in rtx.cleared_cross_redos {
            self.redo_stacks.insert(scope, stack);
        }
        for (scope, rev) in tx.prev_scope_revs {
            self.set_scope_rev(scope, rev);
        }
        for (scope, stack) in tx.cleared_cross_redos {
            self.redo_stacks.insert(scope, stack);
        }
        if let Some(ov) = tx.prev_extension_overlays {
            self.extension_overlays = ov;
        }
        self.revision = tx.prev_revision;
        self.dirty = tx.prev_dirty;
        self.project.warnings.truncate(tx.prev_warnings_len);
        Ok(())
    }

    pub fn redo_transactional_with_lookups(
        &mut self,
        composition_id: Option<&str>,
        lookups: SceneLookups<'_>,
    ) -> Result<(SessionDelta, RedoTransaction), SessionError> {
        let comp_key = composition_id.map(str::to_owned);
        let pair = self
            .redo_stacks
            .get_mut(&comp_key)
            .and_then(Vec::pop)
            .map(Arc::unwrap_or_clone)
            .ok_or(SessionError::EmptyStack)?;
        for (scope, expected_prev_rev) in &pair.scope_prev_revs {
            if scope != &comp_key && self.scope_rev(scope) != *expected_prev_rev {
                self.redo_stacks
                    .entry(comp_key)
                    .or_default()
                    .push(Arc::new(pair));
                return Err(SessionError::Invalid {
                    reason:
                        "cannot redo cross-scope edit because another timeline has newer changes"
                            .into(),
                });
            }
        }
        let prev_revision = self.revision;
        let prev_dirty = self.dirty;
        let prev_warnings_len = self.project.warnings.len();
        let prev_scope_revs: Vec<(Option<String>, u64)> = pair
            .scope_prev_revs
            .iter()
            .map(|(s, _)| (s.clone(), self.scope_rev(s)))
            .collect();
        let has_overlay_comps = pair
            .redo_state
            .as_ref()
            .is_some_and(|rs| !rs.compositions.is_empty());
        let has_redo_overlays = pair.redo_state.as_ref().is_some_and(|rs| {
            rs.compositions
                .iter()
                .any(|s| !s.extension_overlays.is_empty())
        });
        let prev_extension_overlays = (has_overlay_comps
            || has_redo_overlays
            || (!self.extension_overlays.is_empty()
                && (command_may_remove_entities(&pair.cmd_replay)
                    || command_touches_extension_overlays(&pair.cmd_replay))))
        .then(|| self.extension_overlays.clone());
        let saved_redo_state = pair.redo_state.clone();

        let existed_before_redo: Vec<String> = pair
            .redo_state
            .as_ref()
            .map(|rs| {
                rs.compositions
                    .iter()
                    .filter(|s| self.project.compositions.contains_key(&s.id))
                    .map(|s| s.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let project_before_redo = has_overlay_comps.then(|| self.project.clone());
        let (undo_op, mut delta) =
            match execute_with_lookups(&mut self.project, &pair.cmd_replay, lookups) {
                Ok(res) => res,
                Err(err) => {
                    self.redo_stacks
                        .entry(comp_key)
                        .or_default()
                        .push(Arc::new(pair));
                    return Err(err);
                }
            };

        let mut overlaid_comp_ids: Vec<String> = Vec::new();
        if let Some(rs) = pair.redo_state.as_ref()
            && !rs.compositions.is_empty()
        {
            let mut touched_wrapper_scopes: Vec<Option<String>> = Vec::new();
            let mut restored_wrapper_kf = false;
            for snap in &rs.compositions {
                if self.project.compositions.contains_key(&snap.id) {
                    self.project
                        .compositions
                        .insert(snap.id.clone(), snap.comp.clone());
                    let (scopes, kf) =
                        crate::commands::composition_fps::apply_redo_wrappers_project(
                            &mut self.project,
                            &snap.wrappers,
                        );
                    for s in scopes {
                        if !touched_wrapper_scopes.contains(&s) {
                            touched_wrapper_scopes.push(s);
                        }
                    }
                    restored_wrapper_kf |= kf;
                    overlaid_comp_ids.push(snap.id.clone());
                }
            }
            if restored_wrapper_kf
                && !delta
                    .changes
                    .contains(&crate::commands::ChangeKind::Keyframes)
            {
                delta.changes.push(crate::commands::ChangeKind::Keyframes);
            }
            let validate_res = self
                .validate_overlaid_compositions(&overlaid_comp_ids)
                .and_then(|()| {
                    for scope in &touched_wrapper_scopes {
                        let tl = match scope.as_deref() {
                            None => &self.project.timeline,
                            Some(cid) => match self.project.compositions.get(cid) {
                                Some(c) => &c.timeline,
                                None => continue,
                            },
                        };
                        validate_timeline_invariants(tl, scope.as_deref())?;
                    }
                    Ok(())
                });
            if let Err(err) = validate_res {
                if let Some(prev_project) = project_before_redo {
                    self.project = prev_project;
                }
                self.redo_stacks
                    .entry(comp_key)
                    .or_default()
                    .push(Arc::new(pair));
                return Err(err);
            }
        }

        let (old_shadow_removals, old_ui_meta) = self.sync_sidecars_with_redo(
            &pair.cmd_replay,
            &undo_op,
            pair.redo_state.as_deref(),
            &overlaid_comp_ids,
            &existed_before_redo,
        );

        let mut touched_scopes = Vec::new();
        let mut deleted_comp_ids = Vec::new();
        collect_command_scopes(
            &pair.cmd_replay,
            &undo_op,
            &mut touched_scopes,
            &mut deleted_comp_ids,
        );
        let preserved_comp_states = self.record_preserved_comp_states(&undo_op, &comp_key);
        let scope_token = pair.applied_revision;
        let scope_prev_revs =
            self.advance_direct_scope_revisions(&pair.cmd_replay, &comp_key, scope_token);
        let stashed = self.take_comp_stacks(&deleted_comp_ids, &comp_key);
        let mut cleared_cross_redos = Vec::new();
        for scope in touched_scopes {
            if scope != comp_key
                && !scope
                    .as_deref()
                    .is_some_and(|id| overlaid_comp_ids.iter().any(|oid| oid == id))
                && let Some(stack) = self.redo_stacks.remove(&scope)
            {
                cleared_cross_redos.push((scope, stack));
            }
        }
        if let Some(rs) = pair.redo_state {
            self.restore_comp_stacks(rs.comp_stacks, &comp_key);
            if let Some(own_rev) = rs.restored_own_scope_rev {
                self.set_scope_rev(comp_key.clone(), own_rev);
            }
        }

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
            preserved_comp_states,
            redo_state: None,
            applied_revision: scope_token,
            scope_prev_revs,
        };
        let evicted_undo = self.push_undo_returning_evicted(comp_key.clone(), next_pair);
        Ok((
            delta,
            RedoTransaction {
                comp_key,
                prev_revision,
                prev_dirty,
                prev_warnings_len,
                prev_scope_revs,
                evicted_undo,
                cleared_cross_redos,
                prev_extension_overlays,
                saved_redo_state,
                prev_project_for_overlay: project_before_redo,
            },
        ))
    }

    pub fn rollback_redo(&mut self, tx: RedoTransaction) {
        let Some(pair_arc) = self.undo_stacks.get_mut(&tx.comp_key).and_then(Vec::pop) else {
            return;
        };
        if !tx.evicted_undo.is_empty() {
            let stack = self.undo_stacks.entry(tx.comp_key.clone()).or_default();
            let mut restored = tx.evicted_undo;
            restored.append(stack);
            *stack = restored;
        } else if self
            .undo_stacks
            .get(&tx.comp_key)
            .is_some_and(Vec::is_empty)
        {
            self.undo_stacks.remove(&tx.comp_key);
        }
        let mut pair = Arc::unwrap_or_clone(pair_arc);
        if let Some(prev_project) = tx.prev_project_for_overlay {
            self.project = prev_project;
        } else {
            let inv_res = apply_inverse(&mut self.project, &pair.undo, &pair.delta.command);
            debug_assert!(inv_res.is_ok(), "rollback_redo inverse failed: {inv_res:?}");
        }
        if !pair.old_shadow_removals.is_empty() {
            self.shadow_removals.apply_diff(&pair.old_shadow_removals);
        }
        if let Some(diff) = &pair.old_ui_meta {
            self.ui_meta.apply_diff(diff);
        }
        if let Some(ov) = tx.prev_extension_overlays {
            self.extension_overlays = ov;
        }
        if !pair.stashed_comp_stacks.is_empty() {
            let stashed = std::mem::take(&mut pair.stashed_comp_stacks);
            self.restore_comp_stacks(stashed, &tx.comp_key);
        }
        if let Some(rs) = &tx.saved_redo_state
            && !rs.comp_stacks.is_empty()
        {
            let targets: Vec<(String, usize, u64)> = rs
                .comp_stacks
                .iter()
                .map(|s| {
                    let keep = pair
                        .preserved_comp_states
                        .iter()
                        .find(|(id, _, _)| id == &s.id)
                        .map_or((0, 0), |(_, depth, rev)| (*depth, *rev));
                    (s.id.clone(), keep.0, keep.1)
                })
                .collect();
            let _ = self.take_comp_stacks_from(&targets, &tx.comp_key);
        }
        pair.redo_state = tx.saved_redo_state;
        for (scope, rev) in tx.prev_scope_revs {
            self.set_scope_rev(scope, rev);
        }
        for (scope, stack) in tx.cleared_cross_redos {
            self.redo_stacks.insert(scope, stack);
        }
        self.revision = tx.prev_revision;
        self.dirty = tx.prev_dirty;
        self.project.warnings.truncate(tx.prev_warnings_len);
        self.redo_stacks
            .entry(tx.comp_key)
            .or_default()
            .push(Arc::new(pair));
    }
}
