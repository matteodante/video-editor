//! Offline model and runtime discovery for a standalone binary and the desktop resources/bin layout.
use editor_engine::transcript::{ModelStore, TranscriptionRequest, find_manifest};
use std::path::{Path, PathBuf};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn user_data() -> Option<PathBuf> {
    if let Some(dir) = env_path("EDITOR_USER_DATA") {
        return Some(dir);
    }
    let base = if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library/Application Support")
    } else if cfg!(windows) {
        env_path("APPDATA").or_else(|| std::env::home_dir().map(|d| d.join("AppData/Roaming")))?
    } else {
        env_path("XDG_CONFIG_HOME").or_else(|| std::env::home_dir().map(|d| d.join(".config")))?
    };
    Some(base.join(env_path("EDITOR_APP_TITLE").unwrap_or_else(|| "Video Editor".into())))
}

fn bundled(bin: &Path) -> Vec<PathBuf> {
    let mut roots = vec![bin.to_owned(), bin.join("resources")];
    if let Some(parent) = bin.parent() {
        if bin.ends_with("bin") {
            roots.push(parent.to_owned());
            roots.push(parent.join("resources"));
        } else if bin.ends_with("MacOS") {
            roots.push(parent.join("Resources"));
        }
    }
    roots
}

pub(super) fn transcription(
    media: &Path,
    model_id: &str,
    models: Option<PathBuf>,
    runtime: Option<PathBuf>,
    language: Option<String>,
    allow_over_budget: bool,
) -> Result<TranscriptionRequest, String> {
    let model = find_manifest(model_id).ok_or_else(|| format!("unknown model `{model_id}`"))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let roots = bundled(exe.parent().ok_or("cannot locate editor binary")?);
    let candidates = if let Some(root) = models.or_else(|| env_path("EDITOR_MODELS_DIR")) {
        vec![root]
    } else {
        user_data()
            .into_iter()
            .chain(roots.iter().cloned())
            .map(|p| p.join("models"))
            .collect()
    };
    let Some(models) = candidates
        .iter()
        .find(|p| ModelStore::new(*p).status(model).installed)
    else {
        let dest = candidates
            .iter()
            .map(|p| p.join(model.id).display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let files = model
            .files
            .iter()
            .map(|file| format!("{} -> {}", file.url, file.name))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "{} is missing or incomplete. Download it in the desktop app's transcription panel or place the following files directly in <root>/{model_id} and pass --models <root>. Checked: {dest}. Run transcribe before captions, which requires the transcript JSON.\n{files}",
            model.label
        ));
    };
    let library = format!(
        "{}onnxruntime{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let runtime = runtime
        .or_else(|| env_path("EDITOR_ONNXRUNTIME_PATH"))
        .or_else(|| {
            roots.iter()
                .flat_map(|p| [p.join("onnxruntime").join(&library), p.join(&library)])
                .find(|p| p.is_file())
        })
        .filter(|p| p.is_file())
        .ok_or_else(|| format!(
            "ONNX Runtime missing. Install onnxruntime/{library} in the app resources or pass --runtime <library> (EDITOR_ONNXRUNTIME_PATH)."
        ))?;
    Ok(TranscriptionRequest {
        media: media.to_owned(),
        model,
        models_root: models.clone(),
        runtime,
        language,
        allow_over_budget,
    })
}
