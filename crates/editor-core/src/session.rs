use std::collections::HashMap;
use std::sync::Arc;

use crate::commands::dispatch::sidecars::{
    apply_shadow_removals_step, apply_ui_meta_step, command_can_add_shadow_removals,
    command_can_add_ui_meta, sync_extension_overlays_on_command,
};
use crate::commands::dispatch::{
    collect_command_scopes, collect_direct_item_scopes, collect_existing_replaced_compositions,
    collect_undo_removed_compositions, collect_undo_replaced_compositions,
};
use crate::commands::types::{CompStackSnapshot, RedoCompositionSnapshot, RedoCompositionState};
use crate::commands::{
    COMMAND_CATALOG, Command, InverseOp, InversePair, SessionDelta, SessionError, apply_inverse,
    execute_with_lookups, validate_timeline_invariants,
};
use crate::compose::SceneLookups;
use crate::project::Project;
use crate::project::io::{
    ShadowRemovalDiff, ShadowRemovalMap, extract_ui_meta_from_project_json,
    save_session_project_json, serialize_session_project, validate_extension_overlay,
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
        if let Some(expected) = base_revision
            && expected != self.revision
        {
            return Err(SessionError::RevisionConflict {
                expected,
                actual: self.revision,
            });
        }
        let comp_key = cmd.composition_id().map(str::to_owned);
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
        self.push_undo(comp_key.clone(), pair);
        self.redo_stacks.remove(&comp_key);
        for scope in touched_scopes {
            self.redo_stacks.remove(&scope);
        }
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
        for (scope, prev_rev) in &pair.scope_prev_revs {
            self.set_scope_rev(scope.clone(), *prev_rev);
            if scope != &comp_key {
                self.redo_stacks.remove(scope);
            }
        }
        self.redo_stacks
            .entry(comp_key)
            .or_default()
            .push(Arc::new(pair));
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
        let project_before_redo = pair
            .redo_state
            .as_ref()
            .is_some_and(|rs| !rs.compositions.is_empty())
            .then(|| self.project.clone());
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
        self.push_undo(comp_key, next_pair);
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
                            crate::commands::composition_fps::apply_redo_wrappers_ui_meta(
                                &mut self.ui_meta,
                                &snap.wrappers,
                            );
                            if snap.was_removed
                                && !existed_before_redo.iter().any(|id| id == &snap.id)
                            {
                                self.extension_overlays
                                    .restore_composition(&snap.id, &snap.extension_overlays);
                            }
                        }
                    }
                }
                self.ui_meta.prune_missing(&self.project);
                self.extension_overlays.prune_missing(&self.project);
                self.ui_meta.diff_to_revert(&before)
            } else {
                if !self.extension_overlays.is_empty() {
                    sync_extension_overlays_on_command(&mut self.extension_overlays, cmd);
                    self.extension_overlays.prune_missing(&self.project);
                }
                None
            };
        (old_shadow_removals, old_ui_meta)
    }

    fn push_undo(&mut self, comp_key: Option<String>, pair: InversePair) {
        let stack = self.undo_stacks.entry(comp_key).or_default();
        stack.push(Arc::new(pair));
        if stack.len() > self.max_history {
            let excess = stack.len() - self.max_history;
            stack.drain(..excess);
        }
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
        Arc::make_mut(&mut s.undo_stacks.get_mut(&None).unwrap()[0]).undo =
            InverseOp::RestoreMove {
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

        let mut bad_redo =
            Arc::unwrap_or_clone(s.undo_stacks.get_mut(&None).unwrap().pop().unwrap());
        bad_redo.cmd_replay = Command::MoveItem {
            composition_id: None,
            item_id: "missing-item".into(),
            new_from: 20,
            new_track_id: None,
        };
        s.redo_stacks
            .entry(None)
            .or_default()
            .push(Arc::new(bad_redo));
        assert_eq!(s.redo_depth(None), 1);
        assert!(s.redo(None).is_err());
        assert_eq!(
            s.redo_depth(None),
            1,
            "failed redo must push popped pair back onto redo_stacks"
        );
    }
}
