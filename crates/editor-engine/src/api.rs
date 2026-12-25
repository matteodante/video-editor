#[path = "api_journal.rs"]
mod api_journal;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::commands::{Command, SessionDelta, SessionError};
use editor_core::journal::{
    JournalAction, encode_clean_journal, encode_entry, encode_header, encode_redo, encode_snapshot,
    encode_undo, recover_journal_prefix_bytes,
};
use editor_core::lottie::LottieTiming;
use editor_core::project::{Project, RenderProject};
use editor_core::session::Session;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;

use api_journal::{
    AppendFailure, append_synced_with_rollback, check_expected_revision, parse_initial_revision,
    preserve_journal_before_reinit,
};
#[cfg(test)]
use api_journal::{JournalAppendTarget, append_record_to_target};
pub use api_journal::{
    JournalRecoveryNotice, acquire_project_lock, atomic_write, find_divergent_journal_backup,
    quarantine_journal_bytes, write_project_json_checked,
};

#[cfg(test)]
pub(crate) type TestJournalTargetFactory =
    Arc<dyn Fn(&Path) -> std::io::Result<Box<dyn JournalAppendTarget>> + Send + Sync>;

use crate::disk_cache::DiskCacheConfig;
use crate::export::{
    ExportHooks, ExportOptions, ExportProgress, ExportSummary, export_project_with_hooks,
};
use crate::fonts::{BundledFontBook, FontProvider};
use crate::kits::{Effects, Texts, Transitions};
use crate::lottie::LottieKit;
use crate::playback::{Delivered, Playback, ProjectSetup};
pub use crate::ram_cache::MemoryBudget;
use crate::ram_cache::PreviewRamCache;
use crate::render_graph::{RenderGraphDiagnostics, TwoTierNodeCache};
use crate::retime::RetimePasses;
use crate::scene::{ClipStageProvider, FrameDrawer, VideoKit, place};
use crate::video::Videos;
use crate::viewer::{MediaViewerSpec, viewer_budget};
use editor_gpu::viewport::FramePresenter;

#[derive(Clone, Debug)]
pub struct SmoothingParamInfo {
    pub name: String,
    pub description: String,
    pub default_number: Option<f64>,
    pub default_bool: Option<bool>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SmoothingMethodInfo {
    pub name: String,
    pub params: Vec<SmoothingParamInfo>,
}

#[derive(Clone, Debug)]
pub struct StabilizationProbeInfo {
    pub status: String,
    pub error: Option<String>,
    pub lens_name: Option<String>,
    pub lens_profile_json: Option<String>,
    pub frame_count: i64,
    pub input_width: u32,
    pub input_height: u32,
    pub fps: f64,
}

pub trait StabilizationInspector: Send + Sync {
    fn smoothing_methods(&self) -> std::result::Result<Vec<SmoothingMethodInfo>, String>;
    fn probe_clip(&self, path: &Path) -> std::result::Result<StabilizationProbeInfo, String>;
}

/// Transport-agnostic engine coordinator owning an authoritative [`Session`],
/// optional atomic crash-recovery journal on disk, and extension hooks.
pub struct EngineApi {
    session: Session,
    journal_path: Option<PathBuf>,
    journal_seq: u64,
    last_persisted_revision: u64,
    journal_checkpointed: bool,
    journal_sealed: Option<String>,
    last_journal_notice: Option<JournalRecoveryNotice>,
    post_checkpoint_undo_depth: HashMap<Option<String>, usize>,
    post_checkpoint_redo_depth: HashMap<Option<String>, usize>,
    #[cfg(test)]
    journal_target_factory: Option<TestJournalTargetFactory>,
    media_files: HashMap<String, PathBuf>,
    color_spaces: Arc<ColorSpaceRegistry>,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    stabilization_inspector: Option<Arc<dyn StabilizationInspector>>,
    font_book: Option<BundledFontBook>,
    memory_budget: MemoryBudget,
    disk_cache: Option<DiskCacheConfig>,
    active_ram_cache: std::sync::Mutex<Option<std::sync::Weak<std::sync::Mutex<PreviewRamCache>>>>,
    gltf_bounds_cache: Arc<crate::gltf_side_files::GltfBoundsCache>,
}

fn sync_media_into_session(session: &mut Session, media_files: &HashMap<String, PathBuf>) {
    if media_files.is_empty() {
        return;
    }
    session.set_media_paths(
        media_files
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned())),
    );
}

impl EngineApi {
    pub fn open(project_json: &str, media_files: HashMap<String, PathBuf>) -> Result<Self, String> {
        let initial_rev = parse_initial_revision(project_json);
        let mut session =
            Session::from_json(project_json, initial_rev).map_err(|e| e.to_string())?;
        sync_media_into_session(&mut session, &media_files);
        Ok(Self::from_session(session, media_files))
    }

    pub fn from_session(session: Session, media_files: HashMap<String, PathBuf>) -> Self {
        let rev = session.revision();
        let mut session = session;
        sync_media_into_session(&mut session, &media_files);
        Self {
            session,
            journal_path: None,
            journal_seq: 0,
            last_persisted_revision: rev,
            journal_checkpointed: false,
            journal_sealed: None,
            last_journal_notice: None,
            post_checkpoint_undo_depth: HashMap::new(),
            post_checkpoint_redo_depth: HashMap::new(),
            #[cfg(test)]
            journal_target_factory: None,
            media_files,
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            stabilization_inspector: None,
            font_book: None,
            memory_budget: MemoryBudget::default(),
            disk_cache: None,
            active_ram_cache: std::sync::Mutex::new(None),
            gltf_bounds_cache: Arc::new(crate::gltf_side_files::GltfBoundsCache::new()),
        }
    }

    pub fn open_with_journal(
        project_json: &str,
        journal_path: impl AsRef<Path>,
        media_files: HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        let path = journal_path.as_ref().to_path_buf();
        let initial_rev = parse_initial_revision(project_json);
        let mut session =
            Session::from_json(project_json, initial_rev).map_err(|e| e.to_string())?;
        sync_media_into_session(&mut session, &media_files);
        let rev = session.revision();
        let canonical = session.to_json().map_err(|e| e.to_string())?;
        let header = encode_header(rev, canonical).map_err(|e| e.to_string())?;
        let notice = preserve_journal_before_reinit(&path, rev)?;
        atomic_write(&path, header.as_bytes())?;
        Ok(Self {
            session,
            journal_path: Some(path),
            journal_seq: 0,
            last_persisted_revision: rev,
            journal_checkpointed: false,
            journal_sealed: None,
            last_journal_notice: notice,
            post_checkpoint_undo_depth: HashMap::new(),
            post_checkpoint_redo_depth: HashMap::new(),
            #[cfg(test)]
            journal_target_factory: None,
            media_files,
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            stabilization_inspector: None,
            font_book: None,
            memory_budget: MemoryBudget::default(),
            disk_cache: None,
            active_ram_cache: std::sync::Mutex::new(None),
            gltf_bounds_cache: Arc::new(crate::gltf_side_files::GltfBoundsCache::new()),
        })
    }

    pub fn recover_from_journal(
        journal_path: impl AsRef<Path>,
        media_files: HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        let path = journal_path.as_ref().to_path_buf();
        let bytes =
            std::fs::read(&path).map_err(|e| format!("read journal {}: {e}", path.display()))?;
        let recovered = recover_journal_prefix_bytes(&bytes).map_err(|e| e.to_string())?;
        let mut session = recovered.session;
        let decoded = recovered.decoded;
        sync_media_into_session(&mut session, &media_files);
        let mut last_journal_notice = None;
        if recovered.partial || decoded.ignored_truncated_tail {
            let quarantined = quarantine_journal_bytes(&path, &bytes)?;
            let clean = encode_clean_journal(&decoded).map_err(|e| e.to_string())?;
            atomic_write(&path, clean.as_bytes())?;
            last_journal_notice = Some(JournalRecoveryNotice {
                partial_recovery: true,
                reason: recovered.corruption_reason,
                quarantined_path: Some(quarantined),
            });
        } else if !bytes.ends_with(b"\n") {
            let clean = encode_clean_journal(&decoded).map_err(|e| e.to_string())?;
            atomic_write(&path, clean.as_bytes())?;
        }
        let seq = decoded
            .records
            .iter()
            .map(|rec| match rec {
                JournalAction::Entry(e) => e.seq,
                JournalAction::Undo(u) => u.seq,
                JournalAction::Redo(r) => r.seq,
                JournalAction::Snapshot(s) => s.seq,
            })
            .max()
            .unwrap_or(0);
        let mut checkpointed = false;
        let mut undo_depth: HashMap<Option<String>, usize> = HashMap::new();
        let mut redo_depth: HashMap<Option<String>, usize> = HashMap::new();
        for rec in &decoded.records {
            match rec {
                JournalAction::Snapshot(_) => {
                    checkpointed = true;
                    undo_depth.clear();
                    redo_depth.clear();
                }
                JournalAction::Entry(e) => {
                    let key = e.command.composition_id().map(str::to_owned);
                    let entry = undo_depth.entry(key.clone()).or_insert(0);
                    *entry = entry.saturating_add(1);
                    redo_depth.remove(&key);
                }
                JournalAction::Undo(u) => {
                    if let Some(d) = undo_depth.get_mut(&u.composition_id)
                        && *d > 0
                    {
                        *d -= 1;
                    }
                    let r = redo_depth.entry(u.composition_id.clone()).or_insert(0);
                    *r = r.saturating_add(1);
                }
                JournalAction::Redo(r) => {
                    if let Some(d) = redo_depth.get_mut(&r.composition_id)
                        && *d > 0
                    {
                        *d -= 1;
                    }
                    let u = undo_depth.entry(r.composition_id.clone()).or_insert(0);
                    *u = u.saturating_add(1);
                }
            }
        }
        Ok(Self {
            session,
            journal_path: Some(path),
            journal_seq: seq,
            last_persisted_revision: decoded.header.base_revision,
            journal_checkpointed: checkpointed,
            journal_sealed: None,
            last_journal_notice,
            post_checkpoint_undo_depth: undo_depth,
            post_checkpoint_redo_depth: redo_depth,
            #[cfg(test)]
            journal_target_factory: None,
            media_files,
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            stabilization_inspector: None,
            font_book: None,
            memory_budget: MemoryBudget::default(),
            disk_cache: None,
            active_ram_cache: std::sync::Mutex::new(None),
            gltf_bounds_cache: Arc::new(crate::gltf_side_files::GltfBoundsCache::new()),
        })
    }

    pub fn with_color_spaces(mut self, color_spaces: Arc<ColorSpaceRegistry>) -> Self {
        self.color_spaces = color_spaces;
        self
    }

    pub fn with_stage_provider(mut self, provider: Option<Arc<dyn ClipStageProvider>>) -> Self {
        self.stage_provider = provider;
        self
    }

    pub fn with_stabilization_inspector(
        mut self,
        inspector: Option<Arc<dyn StabilizationInspector>>,
    ) -> Self {
        self.stabilization_inspector = inspector;
        self
    }

    /// Injects a custom [`FontProvider`] (e.g. in-memory or sandboxed) so this engine instance has
    /// no desktop filesystem coupling.
    pub fn with_font_provider(mut self, provider: Arc<dyn FontProvider>) -> Self {
        self.font_book = Some(BundledFontBook::from_provider(provider));
        self
    }

    /// Injects a pre-built [`BundledFontBook`] directly.
    pub fn with_font_book(mut self, font_book: BundledFontBook) -> Self {
        self.font_book = Some(font_book);
        self
    }

    fn resolved_font_book(&self) -> &BundledFontBook {
        self.font_book
            .as_ref()
            .unwrap_or_else(|| BundledFontBook::shared())
    }

    pub fn font_book(&self) -> BundledFontBook {
        self.resolved_font_book().clone()
    }

    pub fn with_memory_budget(mut self, budget: MemoryBudget) -> Self {
        self.memory_budget = budget;
        self
    }

    pub fn with_disk_cache(mut self, config: DiskCacheConfig) -> Self {
        self.disk_cache = Some(config);
        self
    }

    pub fn memory_budget(&self) -> MemoryBudget {
        self.memory_budget
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn project(&self) -> &Project {
        self.session.project()
    }

    /// Resolves glTF mesh bounds by `media_id` for `project` using the session's media map.
    pub fn model_bounds_lookup(
        &self,
        project: &Project,
    ) -> crate::gltf_side_files::MediaBoundsLookup {
        crate::gltf_side_files::MediaBoundsLookup::from_project(
            project,
            &self.media_files,
            Arc::clone(&self.gltf_bounds_cache),
        )
    }

    /// The project as `cmd` would leave it; nothing of it is kept or written to the journal.
    pub fn preview(&self, cmd: &Command) -> Result<Project, SessionError> {
        let measurer = crate::scene::FontMeasurer(self.resolved_font_book());
        let bounds = self.model_bounds_lookup(self.session.project());
        self.session.preview_with_lookups(
            cmd,
            editor_core::compose::SceneLookups {
                measurer: Some(&measurer),
                model_bounds: Some(&bounds),
            },
        )
    }

    /// What the expression on `property` of `item` gives at `frame` of composition `comp` (the
    /// root timeline for `None`), with text measured in the bundled fonts so `sourceRectAtTime()`
    /// answers as it does when the frame draws. `None` when the item has no such expression.
    pub fn expression_report(
        &self,
        comp: Option<&str>,
        item: &str,
        property: &editor_types::property::PropertyId,
        frame: f64,
    ) -> Option<editor_core::graph::ExpressionReport> {
        let measurer = crate::scene::FontMeasurer(self.resolved_font_book());
        let project = self.session.project();
        let scene = match comp {
            None => editor_core::compose::Scene::root(project).measured(Some(&measurer)),
            Some(id) => editor_core::compose::Scene::composition(project, id, Some(&measurer))?,
        };
        editor_core::graph::expression_report(&scene, item, property, frame, scene.fps)
    }

    /// The session's project as it draws: Motion Graphics Template instances expanded
    /// (`RenderProject::from_project`).
    fn render_project(&self) -> RenderProject {
        self.session.project().clone().into_render()
    }

    pub fn revision(&self) -> u64 {
        self.session.revision()
    }

    pub fn last_persisted_revision(&self) -> u64 {
        self.last_persisted_revision
    }

    pub fn is_journal_sealed(&self) -> bool {
        self.journal_sealed.is_some()
    }

    pub fn journal_sealed_reason(&self) -> Option<&str> {
        self.journal_sealed.as_deref()
    }

    pub fn last_journal_notice(&self) -> Option<&JournalRecoveryNotice> {
        self.last_journal_notice.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn set_test_journal_target_factory(
        &mut self,
        factory: Option<TestJournalTargetFactory>,
    ) {
        self.journal_target_factory = factory;
    }

    fn ensure_journal_writable(&self) -> Result<(), SessionError> {
        if let Some(reason) = &self.journal_sealed {
            return Err(SessionError::Parse {
                reason: format!("journal is sealed after an unrecoverable write error: {reason}"),
            });
        }
        Ok(())
    }

    fn append_journal_bytes(&mut self, path: &Path, bytes: &[u8]) -> Result<(), SessionError> {
        #[cfg(test)]
        let outcome = if let Some(factory) = &self.journal_target_factory {
            match factory(path) {
                Ok(mut target) => append_record_to_target(path, target.as_mut(), bytes),
                Err(e) => Err(AppendFailure::RolledBack(format!(
                    "open journal {}: {e}",
                    path.display()
                ))),
            }
        } else {
            append_synced_with_rollback(path, bytes)
        };
        #[cfg(not(test))]
        let outcome = append_synced_with_rollback(path, bytes);

        match outcome {
            Ok(()) => Ok(()),
            Err(AppendFailure::RolledBack(reason)) => Err(SessionError::Parse { reason }),
            Err(AppendFailure::Sealed(reason)) => {
                self.journal_sealed = Some(reason.clone());
                Err(SessionError::Parse { reason })
            }
        }
    }

    pub fn media_files(&self) -> &HashMap<String, PathBuf> {
        &self.media_files
    }

    pub fn extend_media_files(&mut self, extra: HashMap<String, PathBuf>) {
        sync_media_into_session(&mut self.session, &extra);
        self.media_files.extend(extra);
    }

    fn validate_command_ocio_pre(cmd: &Command) -> Result<(), SessionError> {
        match cmd {
            Command::SetProjectMetadata {
                color_management: Some(Some(settings)),
                ..
            } => settings
                .check()
                .and_then(|()| crate::color_kit::check_settings(settings))
                .map_err(|reason| SessionError::Invalid { reason }),
            Command::Batch { commands, .. } => {
                for sub in commands {
                    Self::validate_command_ocio_pre(sub)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn command_may_change_color_management(cmd: &Command) -> bool {
        match cmd {
            Command::SetProjectMetadata {
                color_management: Some(_),
                ..
            } => true,
            Command::Batch { commands, .. } => commands
                .iter()
                .any(Self::command_may_change_color_management),
            _ => false,
        }
    }

    pub fn apply(
        &mut self,
        cmd: Command,
        base_revision: Option<u64>,
    ) -> Result<SessionDelta, SessionError> {
        self.ensure_journal_writable()?;
        // The config behind a colour management setting must load and hold its names before the
        // project names it — including when nested inside `Command::Batch`.
        Self::validate_command_ocio_pre(&cmd)?;
        let may_change_cm = Self::command_may_change_color_management(&cmd);
        let prev_cm = may_change_cm
            .then(|| self.session.project().color_management.clone())
            .flatten();
        let scope = cmd.composition_id().map(str::to_owned);
        let cmd_for_journal = cmd.clone();
        let snapshot = (self.journal_path.is_some() || may_change_cm).then(|| self.session.clone());
        let bounds = self.model_bounds_lookup(self.session.project());
        let font_book: &dyn crate::text::FontBook = self
            .font_book
            .as_ref()
            .unwrap_or_else(|| crate::fonts::BundledFontBook::shared());
        let measurer = crate::scene::FontMeasurer(font_book);
        let delta = self.session.apply_with_lookups(
            cmd,
            base_revision,
            editor_core::compose::SceneLookups {
                measurer: Some(&measurer),
                model_bounds: Some(&bounds),
            },
        )?;
        if may_change_cm
            && let Some(settings) = &self.session.project().color_management
            && prev_cm.as_ref() != Some(settings)
            && let Err(reason) = settings
                .check()
                .and_then(|()| crate::color_kit::check_settings(settings))
        {
            if let Some(prev) = snapshot {
                self.session = prev;
            }
            return Err(SessionError::Invalid { reason });
        }
        if let Some(path) = self.journal_path.clone() {
            let next_seq = self.journal_seq.saturating_add(1);
            let write_res = encode_entry(next_seq, base_revision, cmd_for_journal)
                .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()));
            if let Err(err) = write_res {
                if let Some(prev) = snapshot {
                    self.session = prev;
                }
                return Err(err);
            }
            self.journal_seq = next_seq;
            if self.journal_checkpointed {
                let d = self
                    .post_checkpoint_undo_depth
                    .entry(scope.clone())
                    .or_insert(0);
                *d = d.saturating_add(1);
                self.post_checkpoint_redo_depth.remove(&scope);
            }
        }
        Ok(delta)
    }

    pub fn undo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        self.ensure_journal_writable()?;
        let scope = composition_id.map(str::to_owned);
        let snapshot = self.journal_path.as_ref().map(|_| self.session.clone());
        let delta = self.session.undo(composition_id)?;
        if let Some(path) = self.journal_path.clone() {
            let next_seq = self.journal_seq.saturating_add(1);
            let post_depth = self
                .post_checkpoint_undo_depth
                .get(&scope)
                .copied()
                .unwrap_or(0);
            let needs_snapshot = self.journal_checkpointed && post_depth == 0;
            let write_res = if needs_snapshot {
                self.session
                    .to_json()
                    .and_then(|canonical| {
                        encode_snapshot(next_seq, self.session.revision(), canonical)
                    })
                    .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
            } else {
                encode_undo(next_seq, composition_id)
                    .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
            };
            if let Err(err) = write_res {
                if let Some(prev) = snapshot {
                    self.session = prev;
                }
                return Err(err);
            }
            self.journal_seq = next_seq;
            if needs_snapshot {
                self.post_checkpoint_undo_depth.clear();
                self.post_checkpoint_redo_depth.clear();
            } else if self.journal_checkpointed {
                if let Some(d) = self.post_checkpoint_undo_depth.get_mut(&scope) {
                    *d = d.saturating_sub(1);
                }
                let r = self.post_checkpoint_redo_depth.entry(scope).or_insert(0);
                *r = r.saturating_add(1);
            }
        }
        Ok(delta)
    }

    pub fn redo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        self.ensure_journal_writable()?;
        let scope = composition_id.map(str::to_owned);
        let snapshot = self.journal_path.as_ref().map(|_| self.session.clone());
        let bounds = self.model_bounds_lookup(self.session.project());
        let font_book: &dyn crate::text::FontBook = self
            .font_book
            .as_ref()
            .unwrap_or_else(|| crate::fonts::BundledFontBook::shared());
        let measurer = crate::scene::FontMeasurer(font_book);
        let delta = self.session.redo_with_lookups(
            composition_id,
            editor_core::compose::SceneLookups {
                measurer: Some(&measurer),
                model_bounds: Some(&bounds),
            },
        )?;
        if let Some(path) = self.journal_path.clone() {
            let next_seq = self.journal_seq.saturating_add(1);
            let post_depth = self
                .post_checkpoint_redo_depth
                .get(&scope)
                .copied()
                .unwrap_or(0);
            let needs_snapshot = self.journal_checkpointed && post_depth == 0;
            let write_res = if needs_snapshot {
                self.session
                    .to_json()
                    .and_then(|canonical| {
                        encode_snapshot(next_seq, self.session.revision(), canonical)
                    })
                    .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
            } else {
                encode_redo(next_seq, composition_id)
                    .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
            };
            if let Err(err) = write_res {
                if let Some(prev) = snapshot {
                    self.session = prev;
                }
                return Err(err);
            }
            self.journal_seq = next_seq;
            if needs_snapshot {
                self.post_checkpoint_undo_depth.clear();
                self.post_checkpoint_redo_depth.clear();
            } else if self.journal_checkpointed {
                if let Some(d) = self.post_checkpoint_redo_depth.get_mut(&scope) {
                    *d = d.saturating_sub(1);
                }
                let u = self.post_checkpoint_undo_depth.entry(scope).or_insert(0);
                *u = u.saturating_add(1);
            }
        }
        Ok(delta)
    }

    pub fn set_item_extension_overlay(
        &mut self,
        composition_id: Option<&str>,
        item_id: &str,
        key: &str,
        value_json: Option<&str>,
    ) -> Result<(), SessionError> {
        self.session
            .set_item_extension_overlay(composition_id, item_id, key, value_json)
    }

    pub fn save_project(&mut self, destination: impl AsRef<Path>) -> Result<(), String> {
        self.save_project_checked(destination, None, None)
            .map(|_| ())
    }

    pub fn save_project_checked(
        &mut self,
        destination: impl AsRef<Path>,
        expected_base_revision: Option<u64>,
        ui_metadata_json: Option<&str>,
    ) -> Result<u64, String> {
        let dest = destination.as_ref();
        let _lock = acquire_project_lock(dest)?;
        let existing = std::fs::read_to_string(dest).ok();
        check_expected_revision(existing.as_deref(), expected_base_revision)?;
        let raw_json = self.session.to_json().map_err(|e| e.to_string())?;
        let formatted = self
            .session
            .saved_project_json(existing.as_deref(), ui_metadata_json)
            .map_err(|e| e.to_string())?;
        atomic_write(dest, formatted.as_bytes())?;
        self.session.mark_clean();
        self.last_persisted_revision = self.session.revision();
        if let Some(jpath) = &self.journal_path {
            let header =
                encode_header(self.session.revision(), raw_json).map_err(|e| e.to_string())?;
            atomic_write(jpath, header.as_bytes())?;
            self.journal_seq = 0;
            self.journal_checkpointed = true;
            self.journal_sealed = None;
            self.last_journal_notice = None;
            self.post_checkpoint_undo_depth.clear();
            self.post_checkpoint_redo_depth.clear();
        }
        Ok(self.session.revision())
    }

    pub fn smoothing_methods(&self) -> Result<Vec<SmoothingMethodInfo>, String> {
        self.stabilization_inspector
            .as_ref()
            .ok_or_else(|| "no stabilization inspector registered".to_owned())?
            .smoothing_methods()
    }

    pub fn probe_stabilization(&self, path: &Path) -> Result<StabilizationProbeInfo, String> {
        self.stabilization_inspector
            .as_ref()
            .ok_or_else(|| "no stabilization inspector registered".to_owned())?
            .probe_clip(path)
    }

    pub fn spawn_playback<P, F>(
        &self,
        gpu: Gpu,
        size: Option<(u32, u32)>,
        presenter: P,
        on_frame: F,
    ) -> Result<Playback<P>, String>
    where
        P: FramePresenter + Send + 'static,
        P::Delivery: Send + 'static,
        F: FnMut(Delivered<P::Delivery>) + Send + 'static,
    {
        let mut files = self.media_files.clone();
        for (id, raw) in &self.session.project().media {
            files
                .entry(id.clone())
                .or_insert_with(|| PathBuf::from(raw));
        }
        let playback = Playback::spawn_project_with_budget_and_fonts(
            gpu,
            ProjectSetup {
                project: self.session.project().clone(),
                files,
                pictures: HashMap::new(),
                size,
                stage_provider: self.stage_provider.clone(),
                disk_cache: self.disk_cache.clone(),
            },
            presenter,
            self.color_spaces.clone(),
            self.memory_budget,
            self.font_book.clone(),
            on_frame,
        )
        .map_err(|e| format!("{e:?}"))?;
        if let Ok(mut slot) = self.active_ram_cache.lock() {
            *slot = playback.ram_cache_handle().map(|c| Arc::downgrade(&c));
        }
        Ok(playback)
    }

    /// Plays one media file on its own native playback (the Source Monitor and the trim monitors). It touches no
    /// program state: the viewer gets its own small memory budget, and the export never reads its RAM cache.
    pub fn spawn_media_viewer<P, F>(
        gpu: Gpu,
        spec: &MediaViewerSpec,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        stage_provider: Option<Arc<dyn ClipStageProvider>>,
        on_frame: F,
    ) -> Result<Playback<P>, String>
    where
        P: FramePresenter + Send + 'static,
        P::Delivery: Send + 'static,
        F: FnMut(Delivered<P::Delivery>) + Send + 'static,
    {
        let project = spec.project()?;
        let budget = viewer_budget(MemoryBudget::for_gpu(&gpu));
        Playback::spawn_media_viewer(
            gpu,
            ProjectSetup {
                project,
                files: spec.files(),
                pictures: HashMap::new(),
                size: Some(spec.render_size()),
                stage_provider,
                disk_cache: None,
            },
            presenter,
            color_spaces,
            budget,
            spec.has_audio,
            on_frame,
        )
        .map_err(|e| e.0)
    }

    pub fn export(
        &self,
        gpu: &Gpu,
        range: std::ops::Range<i64>,
        out: &Path,
        options: &ExportOptions,
        cancel: &std::sync::atomic::AtomicBool,
        on_progress: impl FnMut(ExportProgress),
    ) -> Result<ExportSummary, String> {
        let mut files = self.media_files.clone();
        for (id, raw) in &self.session.project().media {
            files
                .entry(id.clone())
                .or_insert_with(|| PathBuf::from(raw));
        }
        let preview_ram_cache = self
            .active_ram_cache
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|w| w.upgrade()));
        let hooks = ExportHooks {
            color_spaces: self.color_spaces.clone(),
            stage_provider: self.stage_provider.clone(),
            memory_budget: Some(self.memory_budget),
            preview_ram_cache,
            font_book: self.font_book.clone(),
        };
        export_project_with_hooks(
            gpu,
            &self.render_project(),
            files,
            range,
            out,
            options,
            &hooks,
            cancel,
            on_progress,
        )
    }

    /// Renders a single project frame to tight RGBA8 bytes (`width * height * 4`).
    pub fn render_frame_rgba(
        &self,
        gpu: &Gpu,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let (w, h, pixels, _) =
            self.render_frame_rgba_with_diagnostics(gpu, frame, omit_guide_layers)?;
        Ok((w, h, pixels))
    }

    /// Renders a single project frame and returns RenderGraph + two-tier cache diagnostics.
    pub fn render_frame_rgba_with_diagnostics(
        &self,
        gpu: &Gpu,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<(u32, u32, Vec<u8>, RenderGraphDiagnostics), String> {
        let project = self.render_project();
        self.render_frame_rgba_for_render_project(gpu, &project, frame, omit_guide_layers)
    }

    fn render_frame_rgba_for_render_project(
        &self,
        gpu: &Gpu,
        project: &RenderProject,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<(u32, u32, Vec<u8>, RenderGraphDiagnostics), String> {
        let importer = Importer::new(gpu).map_err(|e| e.0)?;
        let mut resolved_media = self.media_files.clone();
        for (id, raw) in &project.media {
            resolved_media
                .entry(id.clone())
                .or_insert_with(|| PathBuf::from(raw));
        }

        let crate::svg_targets::PreloadedFrameMedia {
            videos: videos_used,
            pictures,
            lotties: lottie_files,
        } = crate::svg_targets::preload_frame_media(gpu, project, frame, &resolved_media, None)?;

        // Match working texture format to the adapter's capabilities (`Rgba16Float` when
        // `FLOAT32_FILTERABLE` is unavailable) and widen to f32 only at CPU readback.
        let working = crate::kits::working_format_for(&gpu.device, project.working_format);
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, videos_used)
            .with_working_format(working);
        let color = crate::color_kit::kit_for(&gpu.device, project, &videos)?;
        crate::color_kit::insert_color_config_path(project, &mut resolved_media);
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, s: f64| {
            videos.frame_from_path(e, l, k, p, s)
        };
        let orig_path = |m: &str| resolved_media.get(m).cloned();
        let format = crate::export::rgba_canvas_format(&gpu.device, working);
        let retime = RetimePasses::new(working);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: Some(&frame_from_path),
            original_path: Some(&orig_path),
            resolved_path: None,
            stages: self.stage_provider.as_deref(),
            queue: Some(&gpu.queue),
            retime: Some(&retime),
            require_providers: false,
        };
        let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
        let compositor = Compositor::new(&gpu.device, format, working);
        let pool = compositor.pool().clone();
        let effects = Effects::with_pool_and_color_spaces(
            &gpu.device,
            format,
            working,
            pool.clone(),
            self.color_spaces.clone(),
        )?;
        let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
            crate::kits::plan_effects_for_color(color.as_ref(), fx, w, h, t)
        };
        let effect_kit = effects.kit_with_plan(&effect_plan);
        let texts = Texts::with_font_book(&gpu.device, format, self.font_book());
        let text_kit = texts.kit(&gpu.queue);
        let lotties = LottieKit::new(lottie_files);
        let lottie_frames =
            |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
                lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
            };
        let transitions = Transitions::with_pool(&gpu.device, format, working, pool.clone())?;
        let transition_kit = transitions.kit();
        let scene_passes =
            crate::render_graph::PersistentScenePasses::new(format, working, pool.clone());
        let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, format, pool);
        let node_cache = self
            .disk_cache
            .clone()
            .map(|cfg| {
                let vram = (self.memory_budget.texture_pool_bytes / 2).max(64 * 1024 * 1024);
                TwoTierNodeCache::open(vram, Some(cfg))
            })
            .transpose()?;
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project,
            pictures: &picture_of,
            place: &place,
            text: Some(&text_kit),
            lottie: Some(&lottie_frames),
            transitions: Some(&transition_kit),
            effects: Some(&effect_kit),
            pin: Some(&pin),
            video: Some(&kit),
            media_paths: Some(&resolved_media),
            node_cache: node_cache.as_ref(),
            svg_cache: None,
            color: color.as_ref(),
        };

        let (width, height) = (project.width, project.height);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let (placed, mut diag) = match drawer.layers_with_passes(
            &mut encoder,
            frame,
            (width, height),
            omit_guide_layers,
            Default::default(),
            Some(&scene_passes),
        ) {
            Ok(p) => p,
            Err(e) => {
                drop(encoder);
                videos.abandon();
                return Err(format!("frame {frame}: {e}"));
            }
        };
        let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("api render canvas"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let resolved = drawer.resolve(&placed)?;
        drawer.composite_frame(
            &mut encoder,
            &canvas,
            &resolved,
            crate::color_kit::OutputTarget::Sdr,
        )?;
        let bpp = crate::export::readback_bytes_per_pixel(format);
        let row = (width * bpp).next_multiple_of(256);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("api render readback"),
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            canvas.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            canvas.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        texts.after_submit();
        videos.retire(&gpu.queue);
        if let Some(cache) = &node_cache {
            cache.flush_pending_disk_writes(&gpu.device)?;
            let (vram_bytes, ssd_bytes) = cache.snapshot_sizes();
            diag.vram_bytes = vram_bytes;
            diag.ssd_bytes = ssd_bytes;
        }
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| format!("readback recv: {e}"))?
            .map_err(|e| format!("readback map: {e}"))?;
        let data = slice.get_mapped_range().map_err(|e| format!("{e:?}"))?;
        let rgba_f32 =
            crate::export::decode_rgba_readback_to_f32(format, &data, width, height, row);
        let pixels: Vec<u8> = rgba_f32
            .into_iter()
            .map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
            .collect();
        drop(data);
        Ok((width, height, pixels, diag))
    }

    /// Collects all media, LUTs, local OCIO config, and sidecars referenced by this session's
    /// project into a self-contained portable directory.
    pub fn collect_project_files(
        &self,
        options: &crate::project_collect::CollectOptions,
    ) -> Result<crate::project_collect::CollectSummary, String> {
        let project_json = self.session.to_json().map_err(|e| e.to_string())?;
        crate::project_collect::collect_project_files(&project_json, &self.media_files, options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// The fields of a saved project file these tests read back.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SavedFile {
        schema_version: String,
        revision: u64,
        id: Option<String>,
        name: Option<String>,
        description: Option<String>,
        #[serde(default)]
        media: HashMap<String, String>,
        metadata: SavedMetadata,
        timeline: SavedTimeline,
    }

    #[derive(serde::Deserialize)]
    struct SavedMetadata {
        width: u32,
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SavedTimeline {
        zoom_level: Option<f64>,
        tracks: Vec<SavedTrack>,
    }

    #[derive(serde::Deserialize)]
    struct SavedTrack {
        name: Option<String>,
        height: Option<u32>,
    }

    fn read_saved(path: &Path) -> SavedFile {
        serde_json::from_str(&std::fs::read_to_string(path).expect("read saved"))
            .expect("a saved project file")
    }

    #[test]
    fn save_project_preserves_existing_ui_metadata_and_writes_revision() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-engine-save-meta-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("project.json");
        let initial = r##"{
  "schemaVersion": "2.1",
  "id": "proj-save",
  "name": "Save Test",
  "description": "Preserve me",
  "createdAt": 1700000000000,
  "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "zoomLevel": 1.75,
    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 88, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
    "items": [],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
        std::fs::write(&dest, initial).expect("write initial");

        let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
        api.apply(
            Command::SetProjectMetadata {
                width: Some(1920),
                height: None,
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
            None,
        )
        .expect("apply");
        api.save_project(&dest).expect("save");

        let saved = read_saved(&dest);
        assert_eq!(saved.schema_version, "2.1");
        assert_eq!(saved.revision, 2);
        assert_eq!(saved.id.as_deref(), Some("proj-save"));
        assert_eq!(saved.name.as_deref(), Some("Save Test"));
        assert_eq!(saved.description.as_deref(), Some("Preserve me"));
        assert_eq!(saved.timeline.zoom_level, Some(1.75));
        assert_eq!(saved.timeline.tracks[0].height, Some(88));
        assert_eq!(saved.metadata.width, 1920);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_and_open_with_journal_preserve_persisted_revision() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-engine-rev-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let jpath = dir.join("session.journal.ndjson");
        let raw = r##"{
  "schemaVersion": "2.1",
  "revision": 7,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
        let api1 = EngineApi::open(raw, HashMap::new()).expect("open");
        assert_eq!(api1.revision(), 7);
        assert_eq!(api1.last_persisted_revision(), 7);

        let api2 = EngineApi::open_with_journal(raw, &jpath, HashMap::new()).expect("open journal");
        assert_eq!(api2.revision(), 7);
        assert_eq!(api2.last_persisted_revision(), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extend_media_files_persists_new_media_on_save() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-engine-media-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("project.json");
        let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
        std::fs::write(&dest, initial).expect("write");
        let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
        let mut extra = HashMap::new();
        extra.insert("m-new".to_owned(), PathBuf::from("/tmp/new-clip.mp4"));
        api.extend_media_files(extra);
        api.save_project(&dest).expect("save");
        let saved = read_saved(&dest);
        assert_eq!(
            saved.media.get("m-new").map(String::as_str),
            Some("/tmp/new-clip.mp4")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_after_save_checkpoint_is_recoverable_and_survives_subsequent_edits_and_redo() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-engine-undo-ckpt-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("project.json");
        let jpath = dir.join("session.journal.ndjson");
        let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": {
    "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
    "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
    "transitions": [], "keyframes": [], "compositions": []
  }
}"##;
        let mut api = EngineApi::open_with_journal(initial, &jpath, HashMap::new()).expect("open");
        api.apply(
            Command::SetProjectMetadata {
                width: Some(1920),
                height: None,
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
            Some(1),
        )
        .expect("edit 1");
        api.save_project(&dest).expect("save checkpoint");

        // Undo pre-checkpoint edit, then apply a post-checkpoint edit, then undo that too.
        api.undo(None).expect("undo pre-checkpoint");
        assert_eq!(api.project().width, 1280);
        api.apply(
            Command::SetGuide {
                composition_id: None,
                item_id: "s0".into(),
                is_guide: true,
            },
            None,
        )
        .expect("post edit");
        api.undo(None).expect("undo post edit");

        let recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
        assert_eq!(recovered.project().width, 1280);
        assert!(!recovered.project().timeline.layers()[0].is_guide);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_project_checked_rejects_stale_revision_after_concurrent_mcp_edit_and_merges_ui_metadata()
     {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-engine-checked-save-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("project.json");
        let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 2,
  "id": "p-chk",
  "name": "Initial",
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": {
    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }],
    "items": [], "transitions": [], "keyframes": [], "compositions": []
  }
}"##;
        std::fs::write(&dest, initial).expect("write initial");

        let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
        let ui_overlay = r##"{
  "id": "p-chk",
  "name": "Renamed UI",
  "updatedAt": 9999,
  "timeline": {
    "zoomLevel": 2.5,
    "tracks": [{ "id": "t0", "name": "Video 1", "height": 96 }]
  }
}"##;
        let saved_rev = api
            .save_project_checked(&dest, Some(2), Some(ui_overlay))
            .expect("checked save succeeds at matching rev 2");
        assert_eq!(saved_rev, 2);
        let saved = read_saved(&dest);
        assert_eq!(saved.name.as_deref(), Some("Renamed UI"));
        assert_eq!(saved.timeline.zoom_level, Some(2.5));
        assert_eq!(saved.timeline.tracks[0].name.as_deref(), Some("V1"));

        // Simulate external MCP bump on disk from revision 2 -> 3.
        let disk = std::fs::read_to_string(&dest).expect("read");
        let bumped = editor_core::project::io::saved_project_json(&disk, None, None, 3)
            .expect("the same document at revision 3");
        std::fs::write(&dest, bumped).expect("mcp bump");

        let conflict = api
            .save_project_checked(&dest, Some(api.last_persisted_revision()), Some(ui_overlay))
            .expect_err("stale save must fail");
        assert!(conflict.contains("revisionConflict"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_api_accepts_injected_font_provider_without_desktop_scan() {
        let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 640, "height": 360, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
        let api = EngineApi::open(initial, HashMap::new())
            .expect("open")
            .with_font_provider(Arc::new(crate::fonts::NoopFontProvider));
        assert_eq!(api.font_book().family_count(), 0);
        assert!(api.font_book().available_families().is_empty());
    }

    #[test]
    fn gpu_02_render_frame_rgba_succeeds_on_3d_scene_without_float32_filterable() {
        let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_FILTERABLE)
            .expect("GPU without FLOAT32_FILTERABLE");
        let project = r##"{
  "schemaVersion": "2.1",
  "id": "p-3d-no-f32",
  "name": "3D No F32",
  "metadata": { "width": 64, "height": 36, "fps": 30, "backgroundColor": "#101010" },
  "timeline": {
    "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
    "items": [{
      "id": "plane", "type": "shape", "trackId": "t1",
      "from": 0, "durationInFrames": 30,
      "shapeType": "rectangle", "fillColor": "#e04030",
      "transform": { "x": 0, "y": 0, "width": 40, "height": 24, "rotation": 0, "opacity": 1 },
      "transform3d": { "is3d": true, "position": [0, 0, 0], "rotation": [0, 25, 0] }
    }],
    "transitions": [], "keyframes": [], "compositions": []
  }
}"##;
        let api = EngineApi::open(project, HashMap::new()).expect("open");
        let (w, h, rgba) = api
            .render_frame_rgba(&gpu, 0, false)
            .expect("3D render must succeed on Rgba16Float fallback without FLOAT32_FILTERABLE");
        assert_eq!((w, h), (64, 36));
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|px| px[0] > 180),
            "3D red plane must render visibly on Rgba16Float fallback"
        );
    }

    #[test]
    fn gpu_03_live_frame_drawer_executes_warp_wasm_shape_modifiers_and_particles() {
        let gpu = Gpu::new(true).expect("GPU");
        let base_json = |extra_item: &str, extra_fx: &str, extra_meta: &str| -> String {
            format!(
                r##"{{
  "schemaVersion": "2.1",
  "id": "gpu03-live",
  "name": "GPU03 Live",
  "metadata": {{ "width": 64, "height": 36, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
    "items": [{{
      "id": "s1", "type": "shape", "trackId": "t1",
      "from": 0, "durationInFrames": 30,
      "shapeType": "rectangle", "fillColor": "#808080",
      "transform": {{ "x": -16, "y": 0, "width": 16, "height": 16, "rotation": 0, "opacity": 1 }}
      {extra_fx}
      {extra_meta}
    }} {extra_item}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
            )
        };
        let render = |json: &str| -> Vec<u8> {
            let api = EngineApi::open(json, HashMap::new()).expect("open");
            api.render_frame_rgba(&gpu, 10, false).expect("render").2
        };

        let baseline = render(&base_json("", "", ""));

        // 1. Shape modifiers (`repeater`) wired in live FrameDrawer (`scene/`).
        let repeated = render(&base_json(
            "",
            "",
            r##", "metadata": { "shapeModifiers": [{ "kind": "repeater", "copies": 3, "position": [16, 0] }] }"##,
        ));
        assert_ne!(
            repeated, baseline,
            "shapeModifiers repeater must alter live rendered pixels"
        );

        // 2. WarpPass (`gpu-bezier-warp`) wired in live FrameDrawer via Command::AddEffect.
        let mut warp_api = EngineApi::open(&base_json("", "", ""), HashMap::new()).expect("open");
        warp_api
            .session
            .apply(
                editor_core::commands::Command::AddEffect {
                    composition_id: None,
                    item_id: "s1".to_owned(),
                    effect_id: "w1".to_owned(),
                    kind: "gpu-bezier-warp".to_owned(),
                    params: std::collections::BTreeMap::from([
                        ("topLeftX".to_owned(), 0.25.into()),
                        ("topLeftY".to_owned(), 0.25.into()),
                        ("bottomRightX".to_owned(), 0.75.into()),
                        ("bottomRightY".to_owned(), 0.75.into()),
                    ]),
                },
                None,
            )
            .expect("add warp effect");
        let warped = warp_api
            .render_frame_rgba(&gpu, 10, false)
            .expect("render warp")
            .2;
        assert_ne!(
            warped, baseline,
            "gpu-bezier-warp must execute through WarpPass in live FrameDrawer"
        );

        // 3. WasmPluginPool (`wasm.org.editor.wasm.tint_gain`) wired in live FrameDrawer via Command::AddEffect.
        let mut wasm_api = EngineApi::open(&base_json("", "", ""), HashMap::new()).expect("open");
        wasm_api
            .session
            .apply(
                editor_core::commands::Command::AddEffect {
                    composition_id: None,
                    item_id: "s1".to_owned(),
                    effect_id: "p1".to_owned(),
                    kind: "wasm.org.editor.wasm.tint_gain".to_owned(),
                    params: std::collections::BTreeMap::from([("gain".to_owned(), 1.8.into())]),
                },
                None,
            )
            .expect("add wasm effect");
        let wasm_tinted = wasm_api
            .render_frame_rgba(&gpu, 10, false)
            .expect("render wasm")
            .2;
        assert_ne!(
            wasm_tinted, baseline,
            "wasm.org.editor.wasm.tint_gain must execute through WasmPluginPool in live FrameDrawer"
        );

        // 4. ParticlePass wired into live 3D scene bin (`render_graph/scene3d.rs`).
        let mut pspec = editor_core::particles::ParticleSystemSpec {
            birth_rate: 200.0,
            max_particles: 128,
            initial_speed: 0.0,
            ..Default::default()
        };
        pspec.visual.size_over_life = vec![(0.0, 16.0), (1.0, 16.0)];
        pspec.visual.color_over_life =
            vec![(0.0, [1.0, 0.2, 0.1, 1.0]), (1.0, [1.0, 0.2, 0.1, 1.0])];
        let pspec_json = serde_json::to_string(&pspec).expect("serialize particleSystem");
        let particle_layer = format!(
            r##", {{
      "id": "em1", "type": "shape", "trackId": "t1",
      "from": 0, "durationInFrames": 30,
      "shapeType": "rectangle", "fillColor": "#000000",
      "transform": {{ "x": 0, "y": 0, "width": 2, "height": 2, "rotation": 0, "opacity": 1 }},
      "transform3d": {{ "is3d": true, "position": [0, 0, 0] }},
      "metadata": {{ "particleSystem": {pspec_json} }}
    }}"##
        );
        let with_particles = render(&base_json(&particle_layer, "", ""));
        assert!(
            with_particles
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[0] > 180 && px[2] < 80),
            "3D particleSystem must render orange-red particles through ParticlePass in live FrameDrawer"
        );
    }

    #[test]
    fn batch_with_invalid_ocio_color_management_is_rejected_without_mutating_session() {
        let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
        let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
        let mut bad_cm = editor_core::project::ColorManagement::aces();
        bad_cm.view = "Nonexistent View That Fails OCIO".to_owned();

        let err = api
            .apply(
                Command::Batch {
                    composition_id: None,
                    cross_scope: false,
                    commands: vec![
                        Command::SetProjectMetadata {
                            width: Some(1920),
                            height: None,
                            fps: None,
                            background: None,
                            master_bus_db: None,
                            working_format: None,
                            color_management: None,
                        },
                        Command::SetProjectMetadata {
                            width: None,
                            height: None,
                            fps: None,
                            background: None,
                            master_bus_db: None,
                            working_format: None,
                            color_management: Some(Some(bad_cm)),
                        },
                    ],
                },
                Some(1),
            )
            .expect_err("invalid OCIO color management nested inside Batch must be rejected");
        assert!(matches!(err, SessionError::Invalid { .. }));
        assert_eq!(api.revision(), 1);
        assert_eq!(api.project().width, 1280);
        assert!(api.project().color_management.is_none());
    }

    #[test]
    fn open_with_journal_preserves_divergent_journal_and_allows_recovery() {
        let dir = std::env::temp_dir().join(format!(
            "editor-engine-divergent-journal-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let jpath = dir.join("session.journal.ndjson");

        let v1 = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
        let mut api = EngineApi::open_with_journal(v1, &jpath, HashMap::new()).expect("open v1");
        api.apply(
            Command::SetProjectMetadata {
                width: Some(1920),
                height: Some(1080),
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
            Some(1),
        )
        .expect("unsaved local edit");
        drop(api);
        let original_journal_bytes = std::fs::read(&jpath).expect("read original journal");

        // External tool advances project.json on disk to revision 5 before restart.
        let v5 = r##"{
  "schemaVersion": "2.1",
  "revision": 5,
  "metadata": { "width": 3840, "height": 2160, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
        let reopened = EngineApi::open_with_journal(v5, &jpath, HashMap::new()).expect("open v5");
        assert_eq!(reopened.revision(), 5);
        assert_eq!(reopened.project().width, 3840);
        drop(reopened);

        let expected_backup = dir.join("session.journal.conflict-r1.ndjson");
        assert!(expected_backup.exists(), "divergent backup must be written");
        assert_eq!(
            std::fs::read(&expected_backup).expect("read backup"),
            original_journal_bytes
        );

        let found = find_divergent_journal_backup(&jpath).expect("backup discoverable");
        assert_eq!(found.0, expected_backup);
        assert_eq!(found.1, 1);
        assert_eq!(found.2, 1);

        let recovered =
            EngineApi::recover_from_journal(&expected_backup, HashMap::new()).expect("recover");
        assert_eq!(recovered.project().width, 1920);
        assert_eq!(recovered.project().height, 1080);

        // A second divergent journal at the same base revision must not clobber the first backup.
        let mut api2 =
            EngineApi::open_with_journal(v1, &jpath, HashMap::new()).expect("open v1 #2");
        api2.apply(
            Command::SetProjectMetadata {
                width: Some(2560),
                height: Some(1440),
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
            Some(1),
        )
        .expect("unsaved local edit #2");
        drop(api2);
        let _ = EngineApi::open_with_journal(v5, &jpath, HashMap::new()).expect("open v5 #2");
        let second_backup = dir.join("session.journal.conflict-r1-2.ndjson");
        assert!(
            second_backup.exists(),
            "second backup must get unique suffix"
        );
        let recovered2 =
            EngineApi::recover_from_journal(&second_backup, HashMap::new()).expect("recover #2");
        assert_eq!(recovered2.project().width, 2560);
        let recovered1_still =
            EngineApi::recover_from_journal(&expected_backup, HashMap::new()).expect("recover #1");
        assert_eq!(recovered1_still.project().width, 1920);

        // Truncation mid-UTF-8 multi-byte character on the final line must still preserve and recover
        // all preceding valid journal edits.
        let mut truncated = original_journal_bytes.clone();
        truncated.extend_from_slice(b"deadbeef\t{\"kind\":\"entry\",\"partial\":\"caff");
        truncated.push(0xc3); // first byte of UTF-8 'è' truncated at EOF
        std::fs::write(&jpath, &truncated).expect("write mid-utf8 truncated journal");
        let _ = EngineApi::open_with_journal(v5, &jpath, HashMap::new()).expect("open v5 #3");
        let third_backup = dir.join("session.journal.conflict-r1-3.ndjson");
        assert!(
            third_backup.exists(),
            "mid-UTF-8 truncated divergent journal must still be preserved"
        );
        let recovered3 =
            EngineApi::recover_from_journal(&third_backup, HashMap::new()).expect("recover #3");
        assert_eq!(recovered3.project().width, 1920);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_project_json_checked_blocks_on_project_lock_and_rejects_stale_revision() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-engine-checked-fallback-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("project.json");
        let make_doc = |rev: u64, name: &str| {
            format!(
                r##"{{"schemaVersion":"2.1","revision":{rev},"id":"p-fallback","name":"{name}","metadata":{{"width":1280,"height":720,"fps":30}},"timeline":{{"tracks":[],"items":[],"transitions":[],"keyframes":[],"compositions":[]}}}}"##
            )
        };
        std::fs::write(&dest, make_doc(1, "Initial")).expect("write rev 1");

        let lock = acquire_project_lock(&dest).expect("acquire project lock");
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let finished_clone = finished.clone();
        let dest_clone = dest.clone();
        let stale_payload = make_doc(1, "Stale Local Fallback");

        let handle = std::thread::spawn(move || {
            let result = write_project_json_checked(&dest_clone, &stale_payload, Some(1));
            finished_clone.store(true, std::sync::atomic::Ordering::SeqCst);
            result
        });

        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(
            !finished.load(std::sync::atomic::Ordering::SeqCst),
            "fallback checked write must block while project.json.lock is held"
        );

        atomic_write(&dest, make_doc(2, "External CLI Rev 2").as_bytes()).expect("write rev 2");
        drop(lock);

        let err = handle
            .join()
            .expect("worker thread join")
            .expect_err("stale fallback write must fail with revision conflict");
        assert!(
            err.contains("revision conflict: expected 1, found 2"),
            "unexpected error: {err}"
        );
        assert!(err.contains("\"code\":\"revisionConflict\""));

        let after_conflict = read_saved(&dest);
        assert_eq!(after_conflict.revision, 2);
        assert_eq!(after_conflict.name.as_deref(), Some("External CLI Rev 2"));

        let next_rev = write_project_json_checked(&dest, &make_doc(3, "Confirmed Rev 3"), Some(2))
            .expect("matching expected revision succeeds");
        assert_eq!(next_rev, 3);
        let after_ok = read_saved(&dest);
        assert_eq!(after_ok.revision, 3);
        assert_eq!(after_ok.name.as_deref(), Some("Confirmed Rev 3"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
