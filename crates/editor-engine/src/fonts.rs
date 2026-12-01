//! Product font book (`BundledFontBook`, M6 + M6.5 OS discovery): loads the 20 bundled
//! `@fontsource` Latin WOFF families synchronously at startup and discovers OS system fonts
//! (macOS `/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts`; Windows
//! `C:\Windows\Fonts`, `%LOCALAPPDATA%\Microsoft\Windows\Fonts`) on a background thread with
//! lazy on-demand `Face` decoding.

use crate::text::FontBook;
use editor_core::text::BUNDLED_FAMILIES;
use editor_text::{Face, probe_font_file};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

/// Candidate weights loaded per bundled family.
const WEIGHTS: &[u16] = &[100, 200, 300, 400, 500, 600, 700, 800, 900];

/// Convert a catalog family name (e.g. `"Open Sans"`) to its `@fontsource/<slug>`.
fn package_slug(family: &str) -> String {
    family.to_ascii_lowercase().replace(' ', "-")
}

/// Locate a directory containing `@fontsource/<slug>/files/*.woff` packages.
fn locate_fontsource_root() -> Option<PathBuf> {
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
                    .join("desktop")
                    .join("node_modules")
                    .join("@fontsource"),
            );
        }
    }
    // Compile-time workspace fallback for dev runs and cargo tests.
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest_dir.join("../../desktop/node_modules/@fontsource"));
    candidates
        .into_iter()
        .find(|dir| dir.join("inter").join("files").is_dir())
}

#[derive(Clone)]
struct SystemCandidate {
    path: PathBuf,
    index: u32,
    italic: bool,
}

#[derive(Default)]
struct SystemFonts {
    /// Available sorted weights per discovered OS font family.
    weights: HashMap<String, Vec<u16>>,
    /// Best candidate file/face index per `(family, weight)` (upright preferred over italic).
    candidates: HashMap<(String, u16), SystemCandidate>,
    /// Lazy-loaded decoded `Face` cache for OS fonts.
    faces: HashMap<(String, u16), Arc<Face>>,
}

struct ScanSync {
    done: Mutex<bool>,
    ready: Condvar,
}

impl ScanSync {
    fn new(done: bool) -> Self {
        Self {
            done: Mutex::new(done),
            ready: Condvar::new(),
        }
    }

    fn mark_done(&self) {
        if let Ok(mut guard) = self.done.lock() {
            *guard = true;
            self.ready.notify_all();
        }
    }

    fn wait(&self) {
        if let Ok(mut guard) = self.done.lock() {
            while !*guard {
                guard = match self.ready.wait(guard) {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
            }
        }
    }
}

fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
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

fn scan_system_fonts(dirs: &[PathBuf]) -> SystemFonts {
    let mut files = Vec::new();
    for dir in dirs {
        collect_font_files(dir, 4, &mut files);
    }
    files.sort();
    let mut weight_sets: HashMap<String, BTreeSet<u16>> = HashMap::new();
    let mut candidates: HashMap<(String, u16), SystemCandidate> = HashMap::new();
    for path in files {
        for probed in probe_font_file(&path) {
            weight_sets
                .entry(probed.family.clone())
                .or_default()
                .insert(probed.weight);
            let key = (probed.family, probed.weight);
            let replace = match candidates.get(&key) {
                None => true,
                Some(existing) => existing.italic && !probed.italic,
            };
            if replace {
                candidates.insert(
                    key,
                    SystemCandidate {
                        path: path.clone(),
                        index: probed.index,
                        italic: probed.italic,
                    },
                );
            }
        }
    }
    let weights = weight_sets
        .into_iter()
        .map(|(fam, set)| (fam, set.into_iter().collect()))
        .collect();
    SystemFonts {
        weights,
        candidates,
        faces: HashMap::new(),
    }
}

/// In-memory font book holding the 20 bundled `@fontsource` Latin faces plus lazy-loaded
/// OS system fonts indexed in the background.
pub struct BundledFontBook {
    bundled_weights: HashMap<String, Vec<u16>>,
    bundled_faces: HashMap<(String, u16), Arc<Face>>,
    system: Arc<RwLock<SystemFonts>>,
    scan: Arc<ScanSync>,
}

impl BundledFontBook {
    /// Load bundled Latin fonts from `root` (`@fontsource/`) without scanning OS system folders.
    pub fn load_from(root: &Path, _all_catalog: bool) -> Self {
        let mut weights = HashMap::new();
        let mut faces = HashMap::new();
        for &family in &BUNDLED_FAMILIES {
            let slug = package_slug(family);
            let files_dir = root.join(&slug).join("files");
            if !files_dir.is_dir() {
                continue;
            }
            let mut loaded = Vec::new();
            for &w in WEIGHTS {
                let file = files_dir.join(format!("{slug}-latin-{w}-normal.woff"));
                let Ok(bytes) = std::fs::read(&file) else {
                    continue;
                };
                if let Ok(face) = Face::from_woff(&bytes) {
                    faces.insert((family.to_owned(), w), Arc::new(face));
                    loaded.push(w);
                }
            }
            if !loaded.is_empty() {
                weights.insert(family.to_owned(), loaded);
            }
        }
        Self {
            bundled_weights: weights,
            bundled_faces: faces,
            system: Arc::new(RwLock::new(SystemFonts::default())),
            scan: Arc::new(ScanSync::new(true)),
        }
    }

    fn new_shared() -> Self {
        let mut book = match locate_fontsource_root() {
            Some(root) => Self::load_from(&root, true),
            None => Self {
                bundled_weights: HashMap::new(),
                bundled_faces: HashMap::new(),
                system: Arc::new(RwLock::new(SystemFonts::default())),
                scan: Arc::new(ScanSync::new(true)),
            },
        };
        let system = Arc::new(RwLock::new(SystemFonts::default()));
        let scan = Arc::new(ScanSync::new(false));
        let bg_system = Arc::clone(&system);
        let bg_scan = Arc::clone(&scan);
        if std::thread::Builder::new()
            .name("os-font-scan".into())
            .spawn(move || {
                let dirs = system_font_dirs();
                let indexed = scan_system_fonts(&dirs);
                if let Ok(mut guard) = bg_system.write() {
                    *guard = indexed;
                }
                bg_scan.mark_done();
            })
            .is_err()
        {
            let dirs = system_font_dirs();
            let indexed = scan_system_fonts(&dirs);
            if let Ok(mut guard) = system.write() {
                *guard = indexed;
            }
            scan.mark_done();
        }
        book.system = system;
        book.scan = scan;
        book
    }

    /// Process-wide shared bundled + OS font book (bundled loaded once; OS indexed on background thread).
    pub fn shared() -> &'static Self {
        static BOOK: OnceLock<BundledFontBook> = OnceLock::new();
        BOOK.get_or_init(Self::new_shared)
    }

    /// How many bundled font families were loaded.
    pub fn family_count(&self) -> usize {
        self.bundled_weights.len()
    }

    /// All available font family names (20 bundled `@fontsource` + discovered OS system fonts), sorted.
    pub fn available_families(&self) -> Vec<String> {
        self.scan.wait();
        let mut set: BTreeSet<String> = self.bundled_weights.keys().cloned().collect();
        if let Ok(sys) = self.system.read() {
            set.extend(sys.weights.keys().cloned());
        }
        set.into_iter().collect()
    }
}

impl FontBook for BundledFontBook {
    fn weights(&self, family: &str) -> Vec<u16> {
        if let Some(w) = self.bundled_weights.get(family) {
            return w.clone();
        }
        self.scan.wait();
        self.system
            .read()
            .ok()
            .and_then(|sys| sys.weights.get(family).cloned())
            .unwrap_or_default()
    }

    fn face(&self, family: &str, weight: u16) -> Option<Arc<Face>> {
        let key = (family.to_owned(), weight);
        if let Some(face) = self.bundled_faces.get(&key) {
            return Some(Arc::clone(face));
        }
        self.scan.wait();
        if let Ok(sys) = self.system.read()
            && let Some(face) = sys.faces.get(&key)
        {
            return Some(Arc::clone(face));
        }
        let candidate = {
            let sys = self.system.read().ok()?;
            sys.candidates.get(&key)?.clone()
        };
        let bytes = std::fs::read(&candidate.path).ok()?;
        let face = Arc::new(Face::from_sfnt_index(bytes, candidate.index).ok()?);
        if let Ok(mut sys) = self.system.write() {
            sys.faces.insert(key, Arc::clone(&face));
        }
        Some(face)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::face_for;
    use editor_core::text::Font;

    #[test]
    fn shared_font_book_loads_inter_and_core_families() {
        let book = BundledFontBook::shared();
        assert!(
            book.family_count() >= 20,
            "expected all 20 bundled Latin families, got {}",
            book.family_count()
        );
        assert!(book.weights("Inter").contains(&400));
        assert!(book.face("Inter", 400).is_some());
        assert!(book.face("Inter", 700).is_some());
    }

    #[test]
    fn discovers_os_system_fonts_and_falls_back_cleanly() {
        let book = BundledFontBook::shared();
        let all = book.available_families();
        assert!(
            all.iter().any(|f| f == "Inter"),
            "available_families should include bundled Inter"
        );
        #[cfg(target_os = "macos")]
        {
            assert!(
                all.iter().any(|f| f == "Helvetica" || f == "Arial"),
                "expected macOS system font Helvetica or Arial in {} discovered families",
                all.len()
            );
            let sys_name = if all.iter().any(|f| f == "Helvetica") {
                "Helvetica"
            } else {
                "Arial"
            };
            let resolved = face_for(
                book,
                &Font {
                    family: sys_name.to_owned(),
                    size: 32.0,
                    weight: 400,
                    italic: false,
                },
            )
            .expect("OS font should resolve via lazy sfnt loader");
            assert!(resolved.face.measure("Hello", 32.0, 0.0) > 0.0);
            let glyphs = resolved.face.glyphs("A", 32.0, 0.0);
            assert!(!glyphs.is_empty(), "OS font should shape glyphs");
            let mut verbs = Vec::new();
            resolved.face.outline(
                glyphs[0].id,
                32.0,
                (0.0, 0.0),
                [1.0, 0.0, 0.0, 1.0],
                &mut verbs,
            );
            assert!(
                !verbs.is_empty(),
                "OS font (including .ttc collections) must produce non-empty glyph outlines"
            );
            assert!(resolved.face.covers('A'));
        }

        let fallback = face_for(
            book,
            &Font {
                family: "NonExistentFontXYZ".to_owned(),
                size: 32.0,
                weight: 400,
                italic: false,
            },
        )
        .expect("missing family should fall back cleanly to Inter");
        assert!(fallback.face.measure("Hello", 32.0, 0.0) > 0.0);
    }
}
