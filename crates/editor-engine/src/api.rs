#[path = "api_journal.rs"]
mod api_journal;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use editor_core::commands::{Command, SessionDelta, SessionError};
use editor_core::journal::{
    JournalAction, encode_clean_journal, encode_entry, encode_header, encode_redo, encode_snapshot,
    encode_undo, recover_journal_prefix_bytes,
};
use editor_core::lottie::LottieTiming;
use editor_core::project::io::ParsedProjectDocument;
use editor_core::project::{Project, RenderProject};
use editor_core::session::Session;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;

use api_journal::{
    AppendFailure, JournalWriter, check_expected_revision, preserve_journal_before_reinit,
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
    journal_writer: JournalWriter,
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

fn canonical_or_normalized(path: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return canonical;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(canonical_parent) = std::fs::canonicalize(parent)
    {
        return canonical_parent.join(name);
    }
    path.to_path_buf()
}

fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    a == b || canonical_or_normalized(a) == canonical_or_normalized(b)
}

impl EngineApi {
    pub fn open(project_json: &str, media_files: HashMap<String, PathBuf>) -> Result<Self, String> {
        let parsed = ParsedProjectDocument::parse(project_json).map_err(|e| e.0)?;
        let initial_rev = parsed.revision().filter(|r| *r >= 1).unwrap_or(1);
        let mut session =
            Session::from_parsed_document(&parsed, initial_rev).map_err(|e| e.to_string())?;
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
            journal_writer: JournalWriter::new(),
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
        let parsed = ParsedProjectDocument::parse(project_json).map_err(|e| e.0)?;
        let initial_rev = parsed.revision().filter(|r| *r >= 1).unwrap_or(1);
        let mut session =
            Session::from_parsed_document(&parsed, initial_rev).map_err(|e| e.to_string())?;
        sync_media_into_session(&mut session, &media_files);
        let rev = session.revision();
        let canonical = session.to_json().map_err(|e| e.to_string())?;
        let header = encode_header(rev, canonical).map_err(|e| e.to_string())?;
        let notice = preserve_journal_before_reinit(&path, rev)?;
        atomic_write(&path, header.as_bytes())?;
        Ok(Self {
            session,
            journal_path: Some(path),
            journal_writer: JournalWriter::new(),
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
            journal_writer: JournalWriter::new(),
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

    fn with_session_lookups<R>(
        &mut self,
        f: impl FnOnce(&mut Session, editor_core::compose::SceneLookups<'_>) -> R,
    ) -> R {
        let bounds = crate::gltf_side_files::MediaBoundsLookup::from_project(
            self.session.project(),
            &self.media_files,
            Arc::clone(&self.gltf_bounds_cache),
        );
        let font_book = self
            .font_book
            .as_ref()
            .unwrap_or_else(|| BundledFontBook::shared());
        let measurer = crate::scene::FontMeasurer(font_book);
        f(
            &mut self.session,
            editor_core::compose::SceneLookups {
                measurer: Some(&measurer),
                model_bounds: Some(&bounds),
            },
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
        self.journal_writer.close_handle();
        self.journal_target_factory = factory;
    }

    pub fn set_journal_sync_interval(&mut self, interval: Duration) {
        self.journal_writer.set_sync_interval(interval);
    }

    pub fn flush_journal(&mut self) -> Result<(), SessionError> {
        let Some(path) = self.journal_path.clone() else {
            return Ok(());
        };
        if self.journal_sealed.is_some() {
            return Ok(());
        }
        match self.journal_writer.flush(&path) {
            Ok(()) => Ok(()),
            Err(AppendFailure::RolledBack(reason)) => Err(SessionError::Parse { reason }),
            Err(AppendFailure::Sealed(reason)) => {
                self.journal_sealed = Some(reason.clone());
                Err(SessionError::Parse { reason })
            }
        }
    }

    /// Releases the persistent OS journal file handle if this engine currently holds `path` open,
    /// flushing coalesced writes first when `flush == true`. Required before replacing, recovering,
    /// or deleting the journal file on Windows where open handles block rename/unlink.
    pub fn close_journal_handle_for(&mut self, path: &Path, flush: bool) {
        if self
            .journal_path
            .as_deref()
            .is_some_and(|open_path| paths_refer_to_same_file(open_path, path))
        {
            if flush {
                let _ = self.flush_journal();
            }
            self.journal_writer.close_handle();
        }
    }

    #[cfg(test)]
    pub(crate) fn has_open_journal_handle(&self) -> bool {
        self.journal_writer.has_open_handle()
    }

    #[cfg(test)]
    pub(crate) fn set_test_journal_writer_target(&mut self, target: Box<dyn JournalAppendTarget>) {
        self.journal_writer.set_test_target(target);
    }

    #[cfg(test)]
    pub(crate) fn expire_journal_sync_interval_for_test(&mut self) {
        self.journal_writer.expire_sync_interval_for_test();
    }

    #[cfg(test)]
    pub(crate) fn journal_has_unsynced_writes(&self) -> bool {
        self.journal_writer.is_unsynced()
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
            self.journal_writer.append(path, bytes)
        };
        #[cfg(not(test))]
        let outcome = self.journal_writer.append(path, bytes);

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
        let has_journal = self.journal_path.is_some();
        let cmd_for_journal = has_journal.then(|| cmd.clone());
        let (delta, tx) = if has_journal || may_change_cm {
            let (d, tx) = self.with_session_lookups(|session, lookups| {
                session.apply_transactional_with_lookups(cmd, base_revision, lookups)
            })?;
            (d, Some(tx))
        } else {
            let d = self.with_session_lookups(|session, lookups| {
                session.apply_with_lookups(cmd, base_revision, lookups)
            })?;
            (d, None)
        };
        if may_change_cm
            && let Some(settings) = &self.session.project().color_management
            && prev_cm.as_ref() != Some(settings)
            && let Err(reason) = settings
                .check()
                .and_then(|()| crate::color_kit::check_settings(settings))
        {
            if let Some(tx) = tx {
                self.session.rollback_apply(tx);
            }
            return Err(SessionError::Invalid { reason });
        }
        if let (Some(path), Some(cmd_for_journal)) = (self.journal_path.clone(), cmd_for_journal) {
            let next_seq = self.journal_seq.saturating_add(1);
            let write_res = encode_entry(next_seq, base_revision, cmd_for_journal)
                .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()));
            if let Err(err) = write_res {
                if let Some(tx) = tx {
                    self.session.rollback_apply(tx);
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
        let Some(path) = self.journal_path.clone() else {
            return self.session.undo(composition_id);
        };
        let scope = composition_id.map(str::to_owned);
        let (delta, tx) = self.session.undo_transactional(composition_id)?;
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
                .and_then(|canonical| encode_snapshot(next_seq, self.session.revision(), canonical))
                .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
        } else {
            encode_undo(next_seq, composition_id)
                .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
        };
        if let Err(err) = write_res {
            let rollback_res = self.with_session_lookups(|session, lookups| {
                session.rollback_undo_with_lookups(tx, lookups)
            });
            if let Err(rb_err) = rollback_res {
                let reason = format!(
                    "undo journal write failed ({err}); undo rollback replay failed ({rb_err}); journal sealed"
                );
                self.journal_sealed = Some(reason.clone());
                return Err(SessionError::Parse { reason });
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
        Ok(delta)
    }

    pub fn redo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        self.ensure_journal_writable()?;
        let Some(path) = self.journal_path.clone() else {
            return self.with_session_lookups(|session, lookups| {
                session.redo_with_lookups(composition_id, lookups)
            });
        };
        let scope = composition_id.map(str::to_owned);
        let (delta, tx) = self.with_session_lookups(|session, lookups| {
            session.redo_transactional_with_lookups(composition_id, lookups)
        })?;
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
                .and_then(|canonical| encode_snapshot(next_seq, self.session.revision(), canonical))
                .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
        } else {
            encode_redo(next_seq, composition_id)
                .and_then(|line| self.append_journal_bytes(&path, line.as_bytes()))
        };
        if let Err(err) = write_res {
            self.session.rollback_redo(tx);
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
            self.journal_writer.close_handle();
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
        let mut resolved_media = self.media_files.clone();
        for (id, raw) in &project.media {
            resolved_media
                .entry(id.clone())
                .or_insert_with(|| PathBuf::from(raw));
        }
        let node_cache = self
            .disk_cache
            .clone()
            .map(|cfg| {
                let vram = (self.memory_budget.texture_pool_bytes / 2).max(64 * 1024 * 1024);
                TwoTierNodeCache::open(vram, Some(cfg))
            })
            .transpose()?;
        let out = render_single_frame(
            gpu,
            project,
            resolved_media,
            SingleFrameRenderOptions {
                frame,
                output_width: None,
                output_height: None,
                omit_guide_layers,
                require_providers: false,
                missing_media: None,
                stage_provider: self.stage_provider.as_deref(),
                color_spaces: self.color_spaces.clone(),
                font_book: self.font_book(),
                node_cache: node_cache.as_ref(),
            },
        )?;
        Ok((out.width, out.height, out.rgba8, out.diagnostics))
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

/// Parameters for [`render_single_frame`].
pub struct SingleFrameRenderOptions<'a> {
    pub frame: i64,
    pub output_width: Option<u32>,
    pub output_height: Option<u32>,
    pub omit_guide_layers: bool,
    pub require_providers: bool,
    pub missing_media: Option<&'a dyn Fn(&str) -> String>,
    pub stage_provider: Option<&'a dyn ClipStageProvider>,
    pub color_spaces: Arc<ColorSpaceRegistry>,
    pub font_book: BundledFontBook,
    pub node_cache: Option<&'a TwoTierNodeCache>,
}

/// Output of [`render_single_frame`].
pub struct SingleFrameRenderOutput {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub layer_count: usize,
    pub diagnostics: RenderGraphDiagnostics,
    pub software_refusals: Vec<(String, String)>,
}

/// Validates and aligns single-frame render canvas and readback buffer dimensions against GPU limits.
pub fn resolve_render_dimensions(
    project_width: u32,
    project_height: u32,
    output_width: Option<u32>,
    output_height: Option<u32>,
    bpp: u32,
    max_texture_dimension_2d: u32,
    max_buffer_size: u64,
) -> Result<(u32, u32, u32, u64), String> {
    let (width, height) = match (output_width, output_height) {
        (Some(w), Some(h)) => {
            if w < 2 || h < 2 {
                return Err(format!(
                    "render_project_frame: output_width ({w}) and output_height ({h}) must both be >= 2"
                ));
            }
            (w, h)
        }
        (Some(_), None) | (None, Some(_)) => {
            return Err(
                "render_project_frame: output_width and output_height must either both be provided or both be omitted"
                    .into(),
            );
        }
        (None, None) => (project_width.max(2), project_height.max(2)),
    };

    if width > max_texture_dimension_2d || height > max_texture_dimension_2d {
        return Err(format!(
            "render_project_frame: dimensions {width}x{height} exceed GPU max_texture_dimension_2d ({max_texture_dimension_2d})"
        ));
    }

    let row_bytes = u64::from(width)
        .checked_mul(u64::from(bpp))
        .ok_or_else(|| "render_project_frame: row byte stride overflow".to_string())?;
    let padded_row_u64 = row_bytes
        .checked_next_multiple_of(256)
        .ok_or_else(|| "render_project_frame: padded row stride overflow".to_string())?;
    let padded_row = u32::try_from(padded_row_u64).map_err(|_| {
        format!("render_project_frame: padded row stride {padded_row_u64} exceeds u32::MAX")
    })?;
    let buffer_size = padded_row_u64
        .checked_mul(u64::from(height))
        .ok_or_else(|| "render_project_frame: readback buffer size overflow".to_string())?;
    if buffer_size > max_buffer_size {
        return Err(format!(
            "render_project_frame: readback buffer size {buffer_size} exceeds GPU max_buffer_size ({max_buffer_size})"
        ));
    }
    Ok((width, height, padded_row, buffer_size))
}

/// Renders one project frame through the full GPU pipeline (video, stills, text, Lottie, effects,
/// transitions, 3D, color management) and reads back tight RGBA8 pixels.
pub fn render_single_frame(
    gpu: &Gpu,
    project: &RenderProject,
    mut resolved_media: HashMap<String, PathBuf>,
    opts: SingleFrameRenderOptions<'_>,
) -> Result<SingleFrameRenderOutput, String> {
    // Match working texture format to the adapter's capabilities (`Rgba16Float` when
    // `FLOAT32_FILTERABLE` is unavailable) and widen to f32 only at CPU readback.
    let working = crate::kits::working_format_for(&gpu.device, project.working_format);
    let format = crate::export::rgba_canvas_format(&gpu.device, working);
    let bpp = crate::export::readback_bytes_per_pixel(format);
    let limits = gpu.device.limits();
    let (width, height, row, size) = resolve_render_dimensions(
        project.width,
        project.height,
        opts.output_width,
        opts.output_height,
        bpp,
        limits.max_texture_dimension_2d,
        limits.max_buffer_size,
    )?;

    let importer = Importer::new(gpu).map_err(|e| e.0)?;
    let crate::svg_targets::PreloadedFrameMedia {
        videos: videos_used,
        pictures,
        lotties: lottie_files,
    } = crate::svg_targets::preload_frame_media(
        gpu,
        project,
        opts.frame,
        &resolved_media,
        opts.missing_media,
    )?;

    let videos =
        Videos::new(&gpu.device, &gpu.queue, &importer, videos_used).with_working_format(working);
    let color = crate::color_kit::kit_for(&gpu.device, project, &videos)?;
    crate::color_kit::insert_color_config_path(project, &mut resolved_media);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, s: f64| {
        videos.frame_from_path(e, l, k, p, s)
    };
    let orig_path = |m: &str| resolved_media.get(m).cloned();
    let retime = RetimePasses::new(working);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: opts.stage_provider,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: opts.require_providers,
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let compositor = Compositor::new(&gpu.device, format, working);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool_and_color_spaces(
        &gpu.device,
        format,
        working,
        pool.clone(),
        opts.color_spaces,
    )?;
    let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
        crate::kits::plan_effects_for_color(color.as_ref(), fx, w, h, t)
    };
    let effect_kit = effects.kit_with_plan(&effect_plan);
    let texts = Texts::with_font_book(&gpu.device, format, opts.font_book);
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
        node_cache: opts.node_cache,
        svg_cache: None,
        color: color.as_ref(),
    };

    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let (placed, mut diag) = match drawer.layers_with_passes(
        &mut encoder,
        opts.frame,
        (width, height),
        opts.omit_guide_layers,
        Default::default(),
        Some(&scene_passes),
    ) {
        Ok(p) => p,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(format!("frame {}: {e}", opts.frame));
        }
    };
    let resolved = match drawer.resolve(&placed) {
        Ok(r) => r,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(e);
        }
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("single frame render canvas"),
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
    if let Err(e) = drawer.composite_frame(
        &mut encoder,
        &canvas,
        &resolved,
        crate::color_kit::OutputTarget::Sdr,
    ) {
        drop(encoder);
        videos.abandon();
        return Err(e);
    }
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("single frame readback"),
        size,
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
    if let Some(cache) = opts.node_cache {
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
    let rgba_f32 = crate::export::decode_rgba_readback_to_f32(format, &data, width, height, row);
    let rgba8: Vec<u8> = rgba_f32
        .into_iter()
        .map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect();
    let layer_count = resolved.len();
    drop(data);
    buffer.unmap();
    let software_refusals = videos
        .refusals()
        .into_iter()
        .map(|(id, refusal)| (id.to_owned(), refusal.to_owned()))
        .collect();
    Ok(SingleFrameRenderOutput {
        width,
        height,
        rgba8,
        layer_count,
        diagnostics: diag,
        software_refusals,
    })
}

impl Drop for EngineApi {
    fn drop(&mut self) {
        let _ = self.flush_journal();
    }
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
