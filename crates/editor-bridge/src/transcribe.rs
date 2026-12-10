//! Local transcription and its model store, for the desktop shell's engine host.
//!
//! The shell downloads a model file into `<models>/<id>/<file>.part` only after the user clicks the download button,
//! then calls `visionInstallPart`, which checks the pinned size and SHA-256 and renames the file into place (or deletes
//! it and fails). `transcribeMedia` never downloads: without the model it fails with "model missing".

use std::path::{Path, PathBuf};

use editor_engine::ram_cache::MemoryBudget;
use editor_engine::transcript::{
    MANIFESTS, ModelStore, TranscriptionRequest, find_manifest, transcribe_file,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[napi(object)]
pub struct VisionModelFileJs {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub bytes: f64,
}

#[napi(object)]
pub struct VisionModelJs {
    pub id: String,
    pub label: String,
    pub licence: String,
    pub installed: bool,
    pub missing: Vec<String>,
    pub download_bytes: f64,
    pub installed_bytes: f64,
    pub path: String,
    pub files: Vec<VisionModelFileJs>,
}

/// Every model the app offers and whether it is installed under `models_root`.
#[napi(js_name = "visionModels")]
pub fn vision_models(models_root: String) -> Vec<VisionModelJs> {
    let store = ModelStore::new(models_root);
    MANIFESTS
        .iter()
        .map(|m| {
            let status = store.status(m);
            VisionModelJs {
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
                    .map(|f| VisionModelFileJs {
                        name: f.name.to_owned(),
                        url: f.url.to_owned(),
                        sha256: f.sha256.to_owned(),
                        bytes: f.bytes as f64,
                    })
                    .collect(),
            }
        })
        .collect()
}

/// Verifies `<models>/<id>/<file>.part` against the pinned size and SHA-256, then renames it into place.
#[napi(js_name = "visionInstallPart")]
pub fn vision_install_part(models_root: String, model_id: String, file_name: String) -> Result<()> {
    let manifest =
        find_manifest(&model_id).ok_or_else(|| reason(format!("unknown model `{model_id}`")))?;
    let file = manifest
        .file(&file_name)
        .ok_or_else(|| reason(format!("model `{model_id}` has no file `{file_name}`")))?;
    ModelStore::new(models_root)
        .install_part(manifest, file)
        .map_err(reason)
}

#[napi(js_name = "visionRemoveModel")]
pub fn vision_remove_model(models_root: String, model_id: String) -> Result<bool> {
    let manifest =
        find_manifest(&model_id).ok_or_else(|| reason(format!("unknown model `{model_id}`")))?;
    ModelStore::new(models_root)
        .remove(manifest)
        .map_err(reason)
}

pub struct TranscribeTask {
    req: TranscriptionRequest,
}

impl Task for TranscribeTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let transcript =
            transcribe_file(&self.req, &MemoryBudget::default(), &mut |_| true).map_err(reason)?;
        serde_json::to_string(&transcript).map_err(reason)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Transcribes a media file with an installed model; resolves to the transcript JSON (`segments[].words[]`,
/// source seconds). Fails with "model missing: ..." when the model is not installed.
#[napi(js_name = "transcribeMedia")]
pub fn transcribe_media(
    path: String,
    models_root: String,
    runtime_path: String,
    model_id: String,
    language: Option<String>,
) -> Result<AsyncTask<TranscribeTask>> {
    let model =
        find_manifest(&model_id).ok_or_else(|| reason(format!("unknown model `{model_id}`")))?;
    Ok(AsyncTask::new(TranscribeTask {
        req: TranscriptionRequest {
            media: PathBuf::from(path),
            model,
            models_root: PathBuf::from(models_root),
            runtime: Path::new(&runtime_path).to_path_buf(),
            language: language.filter(|l| !l.is_empty() && l != "auto"),
        },
    }))
}
