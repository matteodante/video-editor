#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod audio_plugins;
pub mod bridge_ops;
pub mod camera_track;
pub mod captions;
pub mod export_jobs;
pub mod interchange;
pub mod media_tasks;
pub mod multicam;
pub mod playback;
pub mod plugins;
pub mod preview_command;
pub mod project_ops;
pub mod render_queue;
pub mod roto;
pub mod session;
pub mod stack_guard;
pub mod tracker;
pub mod transcribe;

#[cfg(test)]
mod tests;

pub use editor_engine::api::{
    EngineApi, SmoothingMethodInfo, SmoothingParamInfo, StabilizationInspector,
    StabilizationProbeInfo,
};
pub use export_jobs::*;
pub use media_tasks::*;
pub use playback::*;
pub use project_ops::*;
pub use session::*;

use bridge_ops::{
    check_journal_recovery, discard_journal_file,
    recover_journal_snapshot as recover_journal_snapshot_file,
};
use editor_engine::scene::ClipStageProvider;
use editor_gpu::color::{ColorSpaceRegistry, InputColorSpace};
use editor_gpu::device::Gpu;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Default)]
struct ExtensionRegistry {
    color_spaces: Vec<Arc<dyn InputColorSpace>>,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    stabilization_inspector: Option<Arc<dyn StabilizationInspector>>,
}

fn extension_registry() -> &'static RwLock<ExtensionRegistry> {
    static REG: OnceLock<RwLock<ExtensionRegistry>> = OnceLock::new();
    REG.get_or_init(|| RwLock::new(ExtensionRegistry::default()))
}

pub fn register_color_space(space: Arc<dyn InputColorSpace>) {
    if let Ok(mut reg) = extension_registry().write()
        && !reg.color_spaces.iter().any(|s| s.id() == space.id())
    {
        reg.color_spaces.push(space);
    }
}

pub fn register_clip_stage_provider(provider: Arc<dyn ClipStageProvider>) {
    if let Ok(mut reg) = extension_registry().write() {
        reg.stage_provider = Some(provider);
    }
}

pub fn register_stabilization_inspector(inspector: Arc<dyn StabilizationInspector>) {
    if let Ok(mut reg) = extension_registry().write() {
        reg.stabilization_inspector = Some(inspector);
    }
}

pub fn registered_color_spaces() -> Arc<ColorSpaceRegistry> {
    let registry = ColorSpaceRegistry::with_defaults();
    if let Ok(reg) = extension_registry().read() {
        for space in &reg.color_spaces {
            registry.register(space.clone());
        }
    }
    Arc::new(registry)
}

pub fn registered_stage_provider() -> Option<Arc<dyn ClipStageProvider>> {
    extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stage_provider.clone())
}

pub fn registered_stabilization_inspector() -> Option<Arc<dyn StabilizationInspector>> {
    extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stabilization_inspector.clone())
}

#[napi(object)]
pub struct EngineFrame {
    pub n: u32,
    pub revision: u32,
    pub tick: u32,
    pub request: u32,
    pub slot: u32,
    pub generation: u32,
    pub handle: Vec<u8>,
    pub ready_ms: f64,
    pub from_cache: bool,
}

#[napi(object)]
pub struct RamCacheRangeJs {
    pub start: u32,
    pub end: u32,
}

#[napi(object)]
pub struct RamCacheStatusJs {
    pub cached_ranges: Vec<RamCacheRangeJs>,
    pub cached_frames: u32,
    pub budget_bytes: f64,
    pub used_bytes: f64,
    pub active: bool,
    pub state: String,
    pub current_frame: Option<u32>,
    pub range_start: u32,
    pub range_end: u32,
    pub total_frames: u32,
    pub version: u32,
}

#[napi(object)]
#[derive(Clone)]
pub struct PlaybackInfo {
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub project_width: Option<u32>,
    pub project_height: Option<u32>,
    pub rate_num: u32,
    pub rate_den: u32,
    pub ring: u32,
    pub pixel_format: String,
    pub adapter: String,
    pub surface_ids: Vec<u32>,
    pub scope_surface_ids: Vec<u32>,
}

#[napi(object)]
pub struct ScopeFrame {
    pub mode: String,
    pub slot: u32,
    pub generation: u32,
    pub handle: Vec<u8>,
}

pub struct EngineDevice {
    pub gpu: Gpu,
    pub(crate) errors: Arc<AtomicUsize>,
}

impl EngineDevice {
    pub fn new() -> std::result::Result<Self, String> {
        Ok(Self::counting(Gpu::new(false)?))
    }

    pub fn shared() -> std::result::Result<Self, String> {
        Ok(Self::counting(Gpu::shared(false)?))
    }

    fn counting(gpu: Gpu) -> Self {
        let errors = Arc::new(AtomicUsize::new(0));
        {
            let errors = errors.clone();
            gpu.device
                .on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
                    eprintln!("wgpu error: {e}");
                    errors.fetch_add(1, Ordering::Relaxed);
                }));
        }
        Self { gpu, errors }
    }
}

pub type ClipInfo = PlaybackInfo;
pub type EngineClip = EnginePlayback;

#[napi(object)]
#[derive(Clone)]
pub struct ViewportInfoJs {
    pub viewport_key: String,
    pub width: u32,
    pub height: u32,
    pub ring: u32,
    pub pixel_format: String,
    pub surface_ids: Vec<u32>,
}

#[napi(object)]
#[derive(Clone)]
pub struct JournalStatusJs {
    pub exists: bool,
    pub recoverable: bool,
    pub base_revision: u32,
    pub entry_count: u32,
    pub ignored_truncated_tail: bool,
    pub error: Option<String>,
    pub divergent_backup_path: Option<String>,
    pub divergent_base_revision: Option<u32>,
    pub divergent_entry_count: Option<u32>,
}

pub(crate) fn reason(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

pub(crate) fn files_of(media: Option<HashMap<String, String>>) -> HashMap<String, PathBuf> {
    media
        .unwrap_or_default()
        .into_iter()
        .map(|(id, file)| (id, PathBuf::from(file)))
        .collect()
}

#[napi(object)]
pub struct EngineCounts {
    pub threads: u32,
    pub decoders: u32,
    pub leases: u32,
}

#[napi]
pub fn gpu_device_lost() -> bool {
    Gpu::shared_lost()
}

#[napi]
pub fn engine_counts() -> EngineCounts {
    EngineCounts {
        threads: editor_engine::playback::live_threads() as u32,
        decoders: editor_media::decode::live_decoders() as u32,
        leases: editor_gpu::interop::live_leases() as u32,
    }
}

#[napi]
pub fn check_journal(journal_path: String) -> Result<JournalStatusJs> {
    let status = check_journal_recovery(Path::new(&journal_path)).map_err(reason)?;
    Ok(JournalStatusJs {
        exists: status.exists,
        recoverable: status.recoverable,
        base_revision: status.base_revision,
        entry_count: status.entry_count,
        ignored_truncated_tail: status.ignored_truncated_tail,
        error: status.error,
        divergent_backup_path: status.divergent_backup_path,
        divergent_base_revision: status.divergent_base_revision,
        divergent_entry_count: status.divergent_entry_count,
    })
}

#[napi]
pub fn recover_journal_snapshot(journal_path: String) -> Result<String> {
    recover_journal_snapshot_file(Path::new(&journal_path)).map_err(reason)
}

#[napi]
pub fn discard_journal(journal_path: String) -> Result<bool> {
    discard_journal_file(Path::new(&journal_path)).map_err(reason)
}

#[napi]
pub fn write_project_json_checked(
    destination: String,
    project_json: String,
    expected_base_revision: Option<u32>,
) -> Result<u32> {
    let rev = editor_engine::api::write_project_json_checked(
        Path::new(&destination),
        &project_json,
        expected_base_revision.map(u64::from),
    )
    .map_err(reason)?;
    Ok(rev as u32)
}

#[napi]
pub fn native_abort() {
    std::process::abort();
}
