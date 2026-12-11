//! N-API bridge seam and host extension registry for [`RotoProvider`] and [`InpaintProvider`],
//! plus opt-in SAM 2 ONNX model-store inspection and SHA-256 verified `.part` installation.

use std::sync::{Arc, OnceLock, RwLock};

use editor_engine::inpaint::InpaintProvider;
use editor_engine::roto::{ModelStore, RotoPromptSet, RotoProvider, SAM2_HIERA_TINY};
use napi::bindgen_prelude::*;
use napi_derive::napi;

#[derive(Default)]
struct RotoExtensionRegistry {
    roto_provider: Option<Arc<dyn RotoProvider>>,
    inpaint_provider: Option<Arc<dyn InpaintProvider>>,
}

fn roto_registry() -> &'static RwLock<RotoExtensionRegistry> {
    static REG: OnceLock<RwLock<RotoExtensionRegistry>> = OnceLock::new();
    REG.get_or_init(|| RwLock::new(RotoExtensionRegistry::default()))
}

/// Registers a host-provided [`RotoProvider`] (local or cloud) in place of the default SAM 2 provider.
pub fn register_roto_provider(provider: Arc<dyn RotoProvider>) {
    if let Ok(mut reg) = roto_registry().write() {
        reg.roto_provider = Some(provider);
    }
}

/// Returns the registered host [`RotoProvider`], if any.
pub fn registered_roto_provider() -> Option<Arc<dyn RotoProvider>> {
    roto_registry()
        .read()
        .ok()
        .and_then(|reg| reg.roto_provider.clone())
}

/// Registers a host-provided [`InpaintProvider`] (local or cloud object/wire removal).
pub fn register_inpaint_provider(provider: Arc<dyn InpaintProvider>) {
    if let Ok(mut reg) = roto_registry().write() {
        reg.inpaint_provider = Some(provider);
    }
}

/// Returns the registered host [`InpaintProvider`], if any.
pub fn registered_inpaint_provider() -> Option<Arc<dyn InpaintProvider>> {
    roto_registry()
        .read()
        .ok()
        .and_then(|reg| reg.inpaint_provider.clone())
}

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[napi(object)]
pub struct RotoModelFileJs {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub bytes: f64,
}

#[napi(object)]
pub struct RotoModelStatusJs {
    pub id: String,
    pub label: String,
    pub licence: String,
    pub installed: bool,
    pub missing: Vec<String>,
    pub download_bytes: f64,
    pub installed_bytes: f64,
    pub path: String,
    pub files: Vec<RotoModelFileJs>,
}

#[napi(object)]
pub struct RotoCapabilitiesJs {
    pub default_model_id: String,
    pub custom_roto_provider_id: Option<String>,
    pub inpaint_provider_id: Option<String>,
    pub inpaint_provider_name: Option<String>,
    pub inpaint_provider_remote: bool,
}

/// Reports opt-in SAM 2.1 Hiera Tiny ONNX model installation status without touching the network.
#[napi(js_name = "rotoModelStatus")]
pub fn roto_model_status(models_root: String) -> RotoModelStatusJs {
    let store = ModelStore::new(models_root);
    let m = &SAM2_HIERA_TINY;
    let status = store.status(m);
    RotoModelStatusJs {
        id: m.id.to_owned(),
        label: m.label.to_owned(),
        licence: m.licence.to_owned(),
        installed: status.installed,
        missing: status.missing.iter().map(|s| (*s).to_owned()).collect(),
        download_bytes: status.download_bytes as f64,
        installed_bytes: status.installed_bytes as f64,
        path: status.path.to_string_lossy().into_owned(),
        files: m
            .files
            .iter()
            .map(|f| RotoModelFileJs {
                name: f.name.to_owned(),
                url: f.url.to_owned(),
                sha256: f.sha256.to_owned(),
                bytes: f.bytes as f64,
            })
            .collect(),
    }
}

/// Verifies a user-downloaded `.part` file for the pinned SAM 2.1 Hiera Tiny manifest against its
/// exact byte size and SHA-256 checksum, then atomically moves it into place.
#[napi(js_name = "rotoInstallModelPart")]
pub fn roto_install_model_part(models_root: String, file_name: String) -> Result<()> {
    let store = ModelStore::new(models_root);
    let file = SAM2_HIERA_TINY
        .file(&file_name)
        .ok_or_else(|| reason(format!("unknown SAM 2 model file `{file_name}`")))?;
    store.install_part(&SAM2_HIERA_TINY, file).map_err(reason)
}

/// Removes the locally installed SAM 2.1 Hiera Tiny ONNX model folder.
#[napi(js_name = "rotoRemoveModel")]
pub fn roto_remove_model(models_root: String) -> Result<bool> {
    let store = ModelStore::new(models_root);
    store.remove(&SAM2_HIERA_TINY).map_err(reason)
}

/// Computes the deterministic cache hash of a JSON-encoded [`RotoPromptSet`].
#[napi(js_name = "rotoPromptHash")]
pub fn roto_prompt_hash(prompts_json: String) -> Result<String> {
    let prompts: RotoPromptSet = serde_json::from_str(&prompts_json).map_err(reason)?;
    Ok(format!("{:016x}", prompts.deterministic_hash()))
}

/// Returns active pluggable roto and inpaint provider capabilities.
#[napi(js_name = "rotoCapabilities")]
pub fn roto_capabilities() -> RotoCapabilitiesJs {
    let custom_roto = registered_roto_provider();
    let inpaint = registered_inpaint_provider();
    RotoCapabilitiesJs {
        default_model_id: SAM2_HIERA_TINY.id.to_owned(),
        custom_roto_provider_id: custom_roto.map(|p| p.id().to_owned()),
        inpaint_provider_id: inpaint.as_ref().map(|p| p.id().to_owned()),
        inpaint_provider_name: inpaint.as_ref().map(|p| p.display_name().to_owned()),
        inpaint_provider_remote: inpaint.as_ref().is_some_and(|p| p.is_remote()),
    }
}
