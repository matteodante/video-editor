//! Desktop filesystem [`FontProvider`] implementation.
//!
//! All desktop font-folder discovery (`/System/Library/Fonts`, `C:\Windows\Fonts`,
//! `node_modules/@fontsource`, `EDITOR_FONTS_DIR`, `EDITOR_FONT_DIRS`) is isolated here so
//! `fonts.rs` and `EngineApi` stay free of desktop filesystem assumptions.

use crate::fonts::{FontData, FontDescriptor, FontProvider};
use editor_text::probe_font_file;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// The fontsource subsets tried first, in this order, for what a family's `latin` subset lacks;
/// the others follow by name.
const SUBSET_ORDER: &[&str] = &[
    "latin-ext",
    "vietnamese",
    "cyrillic",
    "cyrillic-ext",
    "greek",
    "greek-ext",
];

fn package_slug(family: &str) -> String {
    family.to_ascii_lowercase().replace(' ', "-")
}

pub fn locate_fontsource_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(env_dir) = std::env::var("EDITOR_FONTS_DIR")
        && !env_dir.is_empty()
    {
        candidates.push(PathBuf::from(env_dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().take(8) {
            candidates.push(ancestor.join("Resources").join("fonts").join("@fontsource"));
            candidates.push(ancestor.join("Resources").join("fonts"));
            candidates.push(ancestor.join("resources").join("fonts").join("@fontsource"));
            candidates.push(ancestor.join("resources").join("fonts"));
            candidates.push(ancestor.join("node_modules").join("@fontsource"));
            candidates.push(
                ancestor
                    .join("video-editor")
                    .join("desktop")
                    .join("node_modules")
                    .join("@fontsource"),
            );
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(6) {
            candidates.push(ancestor.join("node_modules").join("@fontsource"));
            candidates.push(
                ancestor
                    .join("video-editor")
                    .join("desktop")
                    .join("node_modules")
                    .join("@fontsource"),
            );
        }
    }
    #[cfg(debug_assertions)]
    {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        candidates.push(manifest_dir.join("../../desktop/node_modules/@fontsource"));
    }
    candidates
        .into_iter()
        .find(|dir| dir.join("inter").join("files").is_dir())
}

pub fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(extra) = std::env::var_os("EDITOR_FONT_DIRS") {
        dirs.extend(std::env::split_paths(&extra).filter(|p| !p.as_os_str().is_empty()));
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_owned());
        dirs.push(PathBuf::from(windir).join("Fonts"));
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.is_empty()
        {
            dirs.push(
                PathBuf::from(local)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            dirs.push(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("fonts"),
            );
        }
    }
    dirs
}

fn collect_font_files(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect_font_files(&path, depth - 1, out);
        } else if meta.is_file() {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase);
            if matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
                out.push(path);
            }
        }
    }
}

enum SystemSource {
    SystemDirs(Vec<PathBuf>),
    ExplicitFiles(Vec<PathBuf>),
    None,
}

/// Desktop filesystem font provider that resolves bundled WOFF font packages and OS font folders.
pub struct DesktopFontProvider {
    bundled_root: Option<PathBuf>,
    system_source: SystemSource,
    /// Indexed font files discovered during [`FontProvider::discover_system_faces`].
    paths: RwLock<Vec<PathBuf>>,
    /// Cached file bytes shared across faces and variable instances in the same file (e.g. `.ttc`).
    file_cache: RwLock<HashMap<usize, Arc<Vec<u8>>>>,
}

impl DesktopFontProvider {
    /// Default desktop provider: auto-discovers bundled font packages and scans OS font directories
    /// asynchronously on a background thread.
    pub fn system() -> Self {
        Self {
            bundled_root: locate_fontsource_root(),
            system_source: SystemSource::SystemDirs(system_font_dirs()),
            paths: RwLock::new(Vec::new()),
            file_cache: RwLock::new(HashMap::new()),
        }
    }

    /// Loads bundled WOFF families from `root`, with no system faces.
    pub fn from_bundled_root(root: impl Into<PathBuf>) -> Self {
        Self {
            bundled_root: Some(root.into()),
            system_source: SystemSource::None,
            paths: RwLock::new(Vec::new()),
            file_cache: RwLock::new(HashMap::new()),
        }
    }

    /// Loads bundled WOFF families from `bundled_root` (if any) and exposes exactly `files` as
    /// system faces (synchronous, deterministic).
    pub fn from_files(bundled_root: Option<PathBuf>, files: Vec<PathBuf>) -> Self {
        Self {
            bundled_root,
            system_source: SystemSource::ExplicitFiles(files),
            paths: RwLock::new(Vec::new()),
            file_cache: RwLock::new(HashMap::new()),
        }
    }

    /// Loads bundled WOFF families from `bundled_root` and scans custom `system_dirs`.
    pub fn with_dirs(bundled_root: Option<PathBuf>, system_dirs: Vec<PathBuf>) -> Self {
        Self {
            bundled_root,
            system_source: SystemSource::SystemDirs(system_dirs),
            paths: RwLock::new(Vec::new()),
            file_cache: RwLock::new(HashMap::new()),
        }
    }
}

impl FontProvider for DesktopFontProvider {
    fn load_bundled_face(&self, family: &str, weight: u16) -> Option<FontData> {
        let root = self.bundled_root.as_ref()?;
        let slug = package_slug(family);
        let file = root
            .join(&slug)
            .join("files")
            .join(format!("{slug}-latin-{weight}-normal.woff"));
        let bytes = std::fs::read(&file).ok()?;
        Some(FontData::Woff(bytes))
    }

    fn load_bundled_subsets(&self, family: &str, weight: u16) -> Vec<FontData> {
        let Some(root) = self.bundled_root.as_ref() else {
            return Vec::new();
        };
        let slug = package_slug(family);
        let prefix = format!("{slug}-");
        let suffix = format!("-{weight}-normal.woff");
        let mut named: Vec<(usize, String, PathBuf)> =
            std::fs::read_dir(root.join(&slug).join("files"))
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().into_string().ok()?;
                    let subset = name
                        .strip_prefix(&prefix)?
                        .strip_suffix(&suffix)?
                        .to_owned();
                    if subset == "latin" || subset.contains("italic") {
                        return None;
                    }
                    let rank = SUBSET_ORDER
                        .iter()
                        .position(|s| *s == subset)
                        .unwrap_or(SUBSET_ORDER.len());
                    Some((rank, subset, entry.path()))
                })
                .collect();
        named.sort();
        named
            .into_iter()
            .filter_map(|(_, _, path)| std::fs::read(path).ok().map(FontData::Woff))
            .collect()
    }

    fn discover_async(&self) -> bool {
        matches!(self.system_source, SystemSource::SystemDirs(_))
    }

    fn discover_system_faces(&self) -> Vec<FontDescriptor> {
        let mut files = match &self.system_source {
            SystemSource::SystemDirs(dirs) => {
                let mut found = Vec::new();
                for dir in dirs {
                    collect_font_files(dir, 4, &mut found);
                }
                found
            }
            SystemSource::ExplicitFiles(explicit) => explicit.clone(),
            SystemSource::None => return Vec::new(),
        };
        files.sort();
        let mut descriptors = Vec::new();
        for (path_idx, path) in files.iter().enumerate() {
            for probed in probe_font_file(path) {
                descriptors.push(FontDescriptor {
                    id: format!("{path_idx}:{}", probed.index),
                    family: probed.family,
                    weight: probed.weight,
                    weight_axis: probed.weight_axis,
                    italic: probed.italic,
                    color: probed.color,
                    coverage: Arc::from(probed.coverage),
                });
            }
        }
        if let Ok(mut guard) = self.paths.write() {
            *guard = files;
        }
        descriptors
    }

    fn load_system_face(&self, id: &str) -> Option<FontData> {
        let (path_str, index_str) = id.split_once(':')?;
        let path_idx: usize = path_str.parse().ok()?;
        let index: u32 = index_str.parse().ok()?;
        if let Some(bytes) = self
            .file_cache
            .read()
            .ok()
            .and_then(|cache| cache.get(&path_idx).cloned())
        {
            return Some(FontData::Sfnt { bytes, index });
        }
        let path = self
            .paths
            .read()
            .ok()
            .and_then(|paths| paths.get(path_idx).cloned())?;
        let bytes = Arc::new(std::fs::read(&path).ok()?);
        if let Ok(mut cache) = self.file_cache.write() {
            let shared = Arc::clone(cache.entry(path_idx).or_insert(bytes));
            return Some(FontData::Sfnt {
                bytes: shared,
                index,
            });
        }
        Some(FontData::Sfnt { bytes, index })
    }
}
