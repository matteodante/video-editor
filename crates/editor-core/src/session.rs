use std::collections::HashMap;

use crate::commands::{
    COMMAND_CATALOG, Command, InversePair, SessionDelta, SessionError, apply_inverse, execute,
};
use crate::project::Project;

const DEFAULT_MAX_HISTORY: usize = 500;

#[derive(Clone, Debug)]
pub struct Session {
    project: Project,
    revision: u64,
    undo_stacks: HashMap<Option<String>, Vec<InversePair>>,
    redo_stacks: HashMap<Option<String>, Vec<InversePair>>,
    max_history: usize,
    dirty: bool,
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
        Ok(Self::new(project, initial_revision))
    }

    pub fn project(&self) -> &Project {
        &self.project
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

    pub fn to_json(&self) -> Result<String, SessionError> {
        self.project
            .to_json()
            .map_err(|e| SessionError::Parse { reason: e.0 })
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
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        let pair = InversePair {
            undo: undo_op,
            cmd_replay: cmd,
            delta: delta.clone(),
        };
        let stack = self.undo_stacks.entry(comp_key.clone()).or_default();
        stack.push(pair);
        if stack.len() > self.max_history {
            let excess = stack.len() - self.max_history;
            stack.drain(..excess);
        }
        self.redo_stacks.remove(&comp_key);
        Ok(delta)
    }

    pub fn undo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        let comp_key = composition_id.map(str::to_owned);
        let pair = self
            .undo_stacks
            .get_mut(&comp_key)
            .and_then(Vec::pop)
            .ok_or(SessionError::EmptyStack)?;
        let mut delta = apply_inverse(&mut self.project, &pair.undo, &pair.delta.command)?;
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
        let (undo_op, mut delta) = execute(&mut self.project, &pair.cmd_replay)?;
        self.revision = self.revision.saturating_add(1);
        self.dirty = true;
        delta.revision = self.revision;
        let next_pair = InversePair {
            undo: undo_op,
            cmd_replay: pair.cmd_replay,
            delta: delta.clone(),
        };
        let stack = self.undo_stacks.entry(comp_key).or_default();
        stack.push(next_pair);
        if stack.len() > self.max_history {
            let excess = stack.len() - self.max_history;
            stack.drain(..excess);
        }
        Ok(delta)
    }
}
