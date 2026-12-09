use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::commands::{Command, SessionDelta, SessionError};
use editor_core::journal::{
    JournalAction, JournalEntry, decode_journal, encode_clean_journal, encode_entry, encode_header,
    encode_redo, encode_undo, recover_journal,
};
use editor_core::lottie::LottieTiming;
use editor_core::project::{Content, Project};
use editor_core::session::Session;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;

use crate::disk_cache::DiskCacheConfig;
use crate::export::{
    ExportHooks, ExportOptions, ExportProgress, ExportSummary, export_project_with_hooks,
};
use crate::kits::{Effects, Texts, Transitions};
use crate::lottie::LottieKit;
use crate::playback::{Delivered, Playback, ProjectSetup};
pub use crate::ram_cache::MemoryBudget;
use crate::ram_cache::PreviewRamCache;
use crate::render_graph::{RenderGraphDiagnostics, TwoTierNodeCache};
use crate::retime::RetimePasses;
use crate::scene::{ClipStageProvider, FrameDrawer, VideoKit, place};
use crate::video::Videos;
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
    media_files: HashMap<String, PathBuf>,
    color_spaces: Arc<ColorSpaceRegistry>,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    stabilization_inspector: Option<Arc<dyn StabilizationInspector>>,
    memory_budget: MemoryBudget,
    disk_cache: Option<DiskCacheConfig>,
    active_ram_cache: std::sync::Mutex<Option<std::sync::Weak<std::sync::Mutex<PreviewRamCache>>>>,
}

impl EngineApi {
    pub fn open(project_json: &str, media_files: HashMap<String, PathBuf>) -> Result<Self, String> {
        let session = Session::from_json(project_json, 1).map_err(|e| e.to_string())?;
        Ok(Self::from_session(session, media_files))
    }

    pub fn from_session(session: Session, media_files: HashMap<String, PathBuf>) -> Self {
        Self {
            session,
            journal_path: None,
            journal_seq: 0,
            media_files,
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            stabilization_inspector: None,
            memory_budget: MemoryBudget::default(),
            disk_cache: None,
            active_ram_cache: std::sync::Mutex::new(None),
        }
    }

    pub fn open_with_journal(
        project_json: &str,
        journal_path: impl AsRef<Path>,
        media_files: HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        let path = journal_path.as_ref().to_path_buf();
        let session = Session::from_json(project_json, 1).map_err(|e| e.to_string())?;
        let canonical = session.to_json().map_err(|e| e.to_string())?;
        let header = encode_header(session.revision(), canonical).map_err(|e| e.to_string())?;
        atomic_write(&path, header.as_bytes())?;
        Ok(Self {
            session,
            journal_path: Some(path),
            journal_seq: 0,
            media_files,
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            stabilization_inspector: None,
            memory_budget: MemoryBudget::default(),
            disk_cache: None,
            active_ram_cache: std::sync::Mutex::new(None),
        })
    }

    pub fn recover_from_journal(
        journal_path: impl AsRef<Path>,
        media_files: HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        let path = journal_path.as_ref().to_path_buf();
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("read journal {}: {e}", path.display()))?;
        let decoded = decode_journal(&text).map_err(|e| e.to_string())?;
        let session = recover_journal(&text).map_err(|e| e.to_string())?;
        if decoded.ignored_truncated_tail || !text.ends_with('\n') {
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
            })
            .max()
            .unwrap_or(0);
        Ok(Self {
            session,
            journal_path: Some(path),
            journal_seq: seq,
            media_files,
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            stabilization_inspector: None,
            memory_budget: MemoryBudget::default(),
            disk_cache: None,
            active_ram_cache: std::sync::Mutex::new(None),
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

    pub fn revision(&self) -> u64 {
        self.session.revision()
    }

    pub fn media_files(&self) -> &HashMap<String, PathBuf> {
        &self.media_files
    }

    pub fn extend_media_files(&mut self, extra: HashMap<String, PathBuf>) {
        self.media_files.extend(extra);
    }

    pub fn apply(
        &mut self,
        cmd: Command,
        base_revision: Option<u64>,
    ) -> Result<SessionDelta, SessionError> {
        let cmd_for_journal = cmd.clone();
        let snapshot = self.journal_path.as_ref().map(|_| self.session.clone());
        let delta = self.session.apply(cmd, base_revision)?;
        if let Some(path) = &self.journal_path {
            let next_seq = self.journal_seq.saturating_add(1);
            let write_res =
                encode_entry(next_seq, base_revision, cmd_for_journal).and_then(|line| {
                    append_synced(path, line.as_bytes())
                        .map_err(|reason| SessionError::Parse { reason })
                });
            if let Err(err) = write_res {
                if let Some(prev) = snapshot {
                    self.session = prev;
                }
                return Err(err);
            }
            self.journal_seq = next_seq;
        }
        Ok(delta)
    }

    pub fn undo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        let snapshot = self.journal_path.as_ref().map(|_| self.session.clone());
        let delta = self.session.undo(composition_id)?;
        if let Some(path) = &self.journal_path {
            let next_seq = self.journal_seq.saturating_add(1);
            let write_res = encode_undo(next_seq, composition_id).and_then(|line| {
                append_synced(path, line.as_bytes())
                    .map_err(|reason| SessionError::Parse { reason })
            });
            if let Err(err) = write_res {
                if let Some(prev) = snapshot {
                    self.session = prev;
                }
                return Err(err);
            }
            self.journal_seq = next_seq;
        }
        Ok(delta)
    }

    pub fn redo(&mut self, composition_id: Option<&str>) -> Result<SessionDelta, SessionError> {
        let snapshot = self.journal_path.as_ref().map(|_| self.session.clone());
        let delta = self.session.redo(composition_id)?;
        if let Some(path) = &self.journal_path {
            let next_seq = self.journal_seq.saturating_add(1);
            let write_res = encode_redo(next_seq, composition_id).and_then(|line| {
                append_synced(path, line.as_bytes())
                    .map_err(|reason| SessionError::Parse { reason })
            });
            if let Err(err) = write_res {
                if let Some(prev) = snapshot {
                    self.session = prev;
                }
                return Err(err);
            }
            self.journal_seq = next_seq;
        }
        Ok(delta)
    }

    pub fn save_project(&mut self, destination: impl AsRef<Path>) -> Result<(), String> {
        let dest = destination.as_ref();
        let _lock = acquire_project_lock(dest)?;
        let raw_json = self.session.to_json().map_err(|e| e.to_string())?;
        let mut out_val: serde_json::Value =
            serde_json::from_str(&raw_json).map_err(|e| format!("parse session json: {e}"))?;
        if let Ok(existing_str) = std::fs::read_to_string(dest)
            && let Ok(existing_val) = serde_json::from_str::<serde_json::Value>(&existing_str)
        {
            editor_core::project::merge_non_engine_metadata(&mut out_val, &existing_val);
        }
        if let Some(obj) = out_val.as_object_mut() {
            obj.insert(
                "revision".into(),
                serde_json::json!(self.session.revision()),
            );
        }
        let mut formatted = serde_json::to_string_pretty(&out_val)
            .map_err(|e| format!("format project json: {e}"))?;
        formatted.push('\n');
        atomic_write(dest, formatted.as_bytes())?;
        self.session.mark_clean();
        if let Some(jpath) = &self.journal_path {
            let header =
                encode_header(self.session.revision(), raw_json).map_err(|e| e.to_string())?;
            atomic_write(jpath, header.as_bytes())?;
            self.journal_seq = 0;
        }
        Ok(())
    }

    pub fn smoothing_methods(&self) -> Result<Vec<SmoothingMethodInfo>, String> {
        let inspector = self
            .stabilization_inspector
            .as_ref()
            .ok_or_else(|| "no stabilization inspector registered".to_owned())?;
        inspector.smoothing_methods()
    }

    pub fn probe_stabilization(&self, path: &Path) -> Result<StabilizationProbeInfo, String> {
        let inspector = self
            .stabilization_inspector
            .as_ref()
            .ok_or_else(|| "no stabilization inspector registered".to_owned())?;
        inspector.probe_clip(path)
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
        let playback = Playback::spawn_project_with_budget(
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
            self.memory_budget,
            on_frame,
        )
        .map_err(|e| format!("{e:?}"))?;
        if let Ok(mut slot) = self.active_ram_cache.lock() {
            *slot = playback.ram_cache_handle().map(|c| Arc::downgrade(&c));
        }
        Ok(playback)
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
        };
        export_project_with_hooks(
            gpu,
            self.session.project(),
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
        let project = self.session.project();
        let importer = Importer::new(gpu).map_err(|e| e.0)?;
        let mut resolved_media = self.media_files.clone();
        for (id, raw) in &project.media {
            resolved_media
                .entry(id.clone())
                .or_insert_with(|| PathBuf::from(raw));
        }

        let mut videos_used = HashMap::new();
        let mut pictures = HashMap::new();
        let mut lottie_files = HashMap::new();
        let all_layers = project.layers().iter().chain(
            project
                .compositions
                .values()
                .flat_map(|c| c.timeline.layers()),
        );
        for layer in all_layers {
            match &layer.content {
                Content::Video { media_id, .. } => {
                    if let Some(file) = resolved_media.get(media_id) {
                        videos_used.insert(media_id.clone(), file.clone());
                    }
                }
                Content::Image { media_id } => {
                    if !pictures.contains_key(media_id)
                        && let Some(file) = resolved_media.get(media_id)
                    {
                        let (rgba, size) = editor_media::picture::read_png(file)?;
                        pictures.insert(
                            media_id.clone(),
                            (Picture::upload(&gpu.device, &gpu.queue, &rgba, size), size),
                        );
                    }
                }
                Content::Lottie { media_id, .. } => {
                    if let Some(file) = resolved_media.get(media_id) {
                        lottie_files.insert(media_id.clone(), file.clone());
                    }
                }
                _ => {}
            }
        }

        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, videos_used);
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, s: f64| {
            videos.frame_from_path(e, l, k, p, s)
        };
        let orig_path = |m: &str| videos.original_path(m);
        let format = wgpu::TextureFormat::Rgba32Float;
        let retime = RetimePasses::new(wgpu::TextureFormat::Rgba16Float);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: Some(&frame_from_path),
            original_path: Some(&orig_path),
            resolved_path: None,
            stages: None,
            queue: Some(&gpu.queue),
            retime: Some(&retime),
        };
        let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
        let compositor = Compositor::new(&gpu.device, format);
        let pool = compositor.pool().clone();
        let effects = Effects::with_pool(&gpu.device, format, pool.clone())?;
        let effect_kit = effects.kit();
        let texts = Texts::new(&gpu.device, format);
        let text_kit = texts.kit(&gpu.queue);
        let lotties = LottieKit::new(lottie_files);
        let lottie_frames =
            |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
                lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
            };
        let transitions = Transitions::with_pool(&gpu.device, format, pool.clone())?;
        let transition_kit = transitions.kit();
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
        };

        let (width, height) = (project.width, project.height);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let (placed, mut diag) = match drawer.layers_with_diagnostics(
            &mut encoder,
            frame,
            (width, height),
            omit_guide_layers,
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
        compositor.encode_layers(
            &gpu.device,
            &mut encoder,
            &canvas,
            project.background,
            &resolved,
        );
        let row = (width * 16).next_multiple_of(256);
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
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width * 4 {
                let at = (y * row + x * 4) as usize;
                let bytes = [data[at], data[at + 1], data[at + 2], data[at + 3]];
                let v = f32::from_le_bytes(bytes) * 255.0;
                pixels.push(v.round().clamp(0.0, 255.0) as u8);
            }
        }
        drop(data);
        Ok((width, height, pixels, diag))
    }
}

pub(crate) fn _journal_entry_marker(_: JournalEntry) {}

/// Acquire an exclusive advisory OS lock on `<path>.lock` to serialize writers.
pub fn acquire_project_lock(path: &Path) -> Result<std::fs::File, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create lock dir {}: {e}", parent.display()))?;
    }
    let mut lock_os = path.as_os_str().to_os_string();
    lock_os.push(".lock");
    let lock_path = PathBuf::from(lock_os);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("open project lock {}: {e}", lock_path.display()))?;
    file.lock()
        .map_err(|e| format!("lock project {}: {e}", lock_path.display()))?;
    Ok(file)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let tmp_name = format!(
        "{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("create temp file {}: {e}", tmp_path.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("write temp file {}: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("sync temp file {}: {e}", tmp_path.display()))?;
    }
    std::fs::rename(&tmp_path, path)
        .map_err(|e| format!("rename {} -> {}: {e}", tmp_path.display(), path.display()))
}

fn append_synced(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open journal {}: {e}", path.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("append journal {}: {e}", path.display()))?;
    file.sync_data()
        .map_err(|e| format!("sync journal {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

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
            },
            None,
        )
        .expect("apply");
        api.save_project(&dest).expect("save");

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&dest).expect("read saved"))
                .expect("valid json");
        assert_eq!(saved["schemaVersion"], "2.1");
        assert_eq!(saved["revision"], 2);
        assert_eq!(saved["id"], "proj-save");
        assert_eq!(saved["name"], "Save Test");
        assert_eq!(saved["description"], "Preserve me");
        assert_eq!(saved["timeline"]["zoomLevel"], 1.75);
        assert_eq!(saved["timeline"]["tracks"][0]["height"], 88);
        assert_eq!(saved["metadata"]["width"], 1920);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
