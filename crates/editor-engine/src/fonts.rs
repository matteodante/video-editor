use crate::text::{Drawn, Fallbacks, FontBook, chosen_weight};
use editor_core::text::{BUNDLED_FAMILIES, Font};
use editor_text::{Face, Script, Tag, cluster_covered, is_emoji_cluster, probe_font_file};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

const WEIGHTS: &[u16] = &[100, 200, 300, 400, 500, 600, 700, 800, 900];

/// The fontsource subsets tried first, in this order, for what a family's `latin` subset lacks; the others follow by
/// name.
const SUBSET_ORDER: &[&str] = &[
    "latin-ext",
    "vietnamese",
    "cyrillic",
    "cyrillic-ext",
    "greek",
    "greek-ext",
];

const ARABIC_FAMILIES: &[&str] = &[
    "Noto Sans Arabic",
    "Geeza Pro",
    "Arial",
    "Segoe UI",
    "Tahoma",
];
const JAPANESE_FAMILIES: &[&str] = &["Noto Sans JP", "Hiragino Sans", "Yu Gothic", "MS Gothic"];
const KOREAN_FAMILIES: &[&str] = &["Noto Sans KR", "Apple SD Gothic Neo", "Malgun Gothic"];
const CHINESE_FAMILIES: &[&str] = &[
    "Noto Sans SC",
    "PingFang SC",
    "Heiti SC",
    "Hiragino Sans GB",
    "Microsoft YaHei",
];
const EMOJI_FAMILIES: &[&str] = &["Noto Color Emoji", "Apple Color Emoji", "Segoe UI Emoji"];
/// Families the last stage tries before the others (which follow by name): the platforms' broad sans faces and symbol
/// faces.
const BROAD_FAMILIES: &[&str] = &[
    "Helvetica Neue",
    "Helvetica",
    "Arial",
    "Segoe UI",
    "Noto Sans",
    "DejaVu Sans",
    "Arial Unicode MS",
    "Apple Symbols",
    "Segoe UI Symbol",
    "Noto Sans Symbols",
    "Noto Sans Symbols 2",
    "Noto Sans Math",
];
/// Faces never drawn as a fallback: they draw a placeholder box for every character they map.
const NEVER_FALLBACK: &[&str] = &["LastResort"];

fn package_slug(family: &str) -> String {
    family.to_ascii_lowercase().replace(' ', "-")
}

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

#[derive(Clone)]
struct SystemCandidate {
    path: PathBuf,
    index: u32,
    italic: bool,
    /// The `wght` a variable face is instanced at for this weight (none: the face as it is).
    instance: Option<u16>,
    color: bool,
    coverage: Arc<[(u32, u32)]>,
}

impl SystemCandidate {
    /// Lower is preferred for a family's weight: upright over italic, a face of that weight over an instance.
    fn rank(&self) -> (bool, bool) {
        (self.italic, self.instance.is_some())
    }

    fn maps(&self, c: u32) -> bool {
        let i = self.coverage.partition_point(|&(_, end)| end < c);
        self.coverage.get(i).is_some_and(|&(start, _)| start <= c)
    }
}

#[derive(Default)]
struct SystemFonts {
    weights: HashMap<String, Vec<u16>>,
    candidates: HashMap<(String, u16), SystemCandidate>,
    faces: HashMap<(String, u16), Arc<Face>>,
    /// Each font file's bytes, read once and shared by its faces and their instances.
    files: HashMap<PathBuf, Arc<Vec<u8>>>,
    /// The families the last fallback stage tries, in order.
    order: Vec<String>,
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

/// The faces of `files`, each family's weights (a variable face's `wght` range adding every hundred within it) and
/// the characters each face maps, so fallback can pick a face without opening a file.
fn index_font_files(mut files: Vec<PathBuf>) -> SystemFonts {
    files.sort();
    let mut weight_sets: HashMap<String, BTreeSet<u16>> = HashMap::new();
    let mut candidates: HashMap<(String, u16), SystemCandidate> = HashMap::new();
    for path in files {
        for probed in probe_font_file(&path) {
            let coverage: Arc<[(u32, u32)]> = Arc::from(probed.coverage);
            let mut offer = |weight: u16, instance: Option<u16>| {
                weight_sets
                    .entry(probed.family.clone())
                    .or_default()
                    .insert(weight);
                let candidate = SystemCandidate {
                    path: path.clone(),
                    index: probed.index,
                    italic: probed.italic,
                    instance,
                    color: probed.color,
                    coverage: Arc::clone(&coverage),
                };
                let key = (probed.family.clone(), weight);
                let replace = candidates
                    .get(&key)
                    .is_none_or(|existing| candidate.rank() < existing.rank());
                if replace {
                    candidates.insert(key, candidate);
                }
            };
            offer(probed.weight, None);
            if let Some((lo, hi)) = probed.weight_axis {
                for &w in WEIGHTS {
                    if (lo..=hi).contains(&w) && w != probed.weight {
                        offer(w, Some(w));
                    }
                }
            }
        }
    }
    let weights: HashMap<String, Vec<u16>> = weight_sets
        .into_iter()
        .map(|(fam, set)| (fam, set.into_iter().collect()))
        .collect();
    let mut rest: Vec<String> = weights
        .keys()
        .filter(|f| !BROAD_FAMILIES.contains(&f.as_str()) && !NEVER_FALLBACK.contains(&f.as_str()))
        .cloned()
        .collect();
    rest.sort();
    let order = BROAD_FAMILIES
        .iter()
        .filter(|f| weights.contains_key(**f))
        .map(|f| (*f).to_owned())
        .chain(rest)
        .collect();
    SystemFonts {
        weights,
        candidates,
        faces: HashMap::new(),
        files: HashMap::new(),
        order,
    }
}

fn scan_system_fonts(dirs: &[PathBuf]) -> SystemFonts {
    let mut files = Vec::new();
    for dir in dirs {
        collect_font_files(dir, 4, &mut files);
    }
    index_font_files(files)
}

/// The regional style a Han character is drawn in, from the text around it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Han {
    Japanese,
    Korean,
    Chinese,
}

fn han_style(context: &str) -> Han {
    let kana = |c: u32| matches!(c, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F);
    let hangul =
        |c: u32| matches!(c, 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF);
    let cps = || context.chars().map(u32::from);
    if cps().any(kana) {
        Han::Japanese
    } else if cps().any(hangul) {
        Han::Korean
    } else {
        Han::Chinese
    }
}

/// The families tried for a cluster of `script` before any other face of the system.
fn script_families(cluster: &str, script: Script, han: Han) -> Vec<&'static str> {
    if is_emoji_cluster(cluster) {
        return EMOJI_FAMILIES.to_vec();
    }
    let cjk = |first: &[&'static str]| {
        let mut out = first.to_vec();
        for list in [JAPANESE_FAMILIES, KOREAN_FAMILIES, CHINESE_FAMILIES] {
            out.extend(list.iter().filter(|f| !first.contains(f)));
        }
        out
    };
    match script {
        Script::ARABIC => ARABIC_FAMILIES.to_vec(),
        Script::HIRAGANA | Script::KATAKANA => cjk(JAPANESE_FAMILIES),
        Script::HANGUL => cjk(KOREAN_FAMILIES),
        Script::HAN | Script::BOPOMOFO => cjk(match han {
            Han::Japanese => JAPANESE_FAMILIES,
            Han::Korean => KOREAN_FAMILIES,
            Han::Chinese => CHINESE_FAMILIES,
        }),
        _ => Vec::new(),
    }
}

/// Faces by family and weight.
type FaceMap = HashMap<(String, u16), Arc<Face>>;

/// Faces of a family's subsets by family and weight.
type SubsetMap = HashMap<(String, u16), Arc<[Arc<Face>]>>;

#[derive(Clone, PartialEq, Eq, Hash)]
struct FallbackKey {
    family: String,
    weight: u16,
    cluster: String,
    script: Script,
    han: Han,
}

struct Inner {
    root: Option<PathBuf>,
    bundled_weights: HashMap<String, Vec<u16>>,
    bundled_faces: FaceMap,
    /// A bundled family's subsets other than `latin` at one weight, loaded the first time a cluster needs them.
    subsets: Mutex<SubsetMap>,
    system: RwLock<SystemFonts>,
    scan: ScanSync,
    /// Each cluster's fallback once found (or found missing).
    found: Mutex<HashMap<FallbackKey, Option<Drawn>>>,
}

pub struct BundledFontBook {
    inner: Arc<Inner>,
}

fn load_bundled(root: &Path) -> (HashMap<String, Vec<u16>>, FaceMap) {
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
    (weights, faces)
}

impl BundledFontBook {
    fn build(root: Option<&Path>, system: SystemFonts, scan_done: bool) -> Self {
        let (bundled_weights, bundled_faces) = root.map(load_bundled).unwrap_or_default();
        BundledFontBook {
            inner: Arc::new(Inner {
                root: root.map(Path::to_path_buf),
                bundled_weights,
                bundled_faces,
                subsets: Mutex::new(HashMap::new()),
                system: RwLock::new(system),
                scan: ScanSync::new(scan_done),
                found: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The fontsource families under `root`, with no system faces.
    pub fn load_from(root: &Path, _all_catalog: bool) -> Self {
        Self::build(Some(root), SystemFonts::default(), true)
    }

    /// The fontsource families under `root` (if any) and, as the system's faces, exactly the font files `files`.
    pub fn from_files(root: Option<&Path>, files: &[PathBuf]) -> Self {
        Self::build(root, index_font_files(files.to_vec()), true)
    }

    fn new_shared() -> Self {
        let book = Self::build(
            locate_fontsource_root().as_deref(),
            SystemFonts::default(),
            false,
        );
        let inner = Arc::clone(&book.inner);
        if std::thread::Builder::new()
            .name("os-font-scan".into())
            .spawn(move || inner.scan_system())
            .is_err()
        {
            book.inner.scan_system();
        }
        book
    }

    pub fn shared() -> &'static Self {
        static BOOK: OnceLock<BundledFontBook> = OnceLock::new();
        BOOK.get_or_init(Self::new_shared)
    }

    pub fn family_count(&self) -> usize {
        self.inner.bundled_weights.len()
    }

    pub fn available_families(&self) -> Vec<String> {
        self.inner.scan.wait();
        let mut set: BTreeSet<String> = self.inner.bundled_weights.keys().cloned().collect();
        if let Ok(sys) = self.inner.system.read() {
            set.extend(sys.weights.keys().cloned());
        }
        set.into_iter().collect()
    }
}

impl Inner {
    fn scan_system(&self) {
        let indexed = scan_system_fonts(&system_font_dirs());
        if let Ok(mut guard) = self.system.write() {
            *guard = indexed;
        }
        self.scan.mark_done();
    }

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
        let (candidate, bytes) = {
            let sys = self.system.read().ok()?;
            if let Some(face) = sys.faces.get(&key) {
                return Some(Arc::clone(face));
            }
            let candidate = sys.candidates.get(&key)?.clone();
            let bytes = sys.files.get(&candidate.path).cloned();
            (candidate, bytes)
        };
        let bytes = match bytes {
            Some(bytes) => bytes,
            None => Arc::new(std::fs::read(&candidate.path).ok()?),
        };
        let face = Face::from_shared(Arc::clone(&bytes), candidate.index).ok()?;
        let face = Arc::new(match candidate.instance {
            Some(w) => face.instance(&[(Tag::new(b"wght"), f32::from(w))]),
            None => face,
        });
        if let Ok(mut sys) = self.system.write() {
            sys.files.entry(candidate.path).or_insert(bytes);
            return Some(Arc::clone(sys.faces.entry(key).or_insert(face)));
        }
        Some(face)
    }

    /// `family`'s face nearest `weight` (`chosen_weight`), with its synthetic bold.
    fn drawn(&self, family: &str, weight: u16) -> Option<Drawn> {
        let (w, bold) = chosen_weight(&self.weights(family), weight)?;
        Some(Drawn {
            face: self.face(family, w)?,
            bold,
            fallbacks: None,
        })
    }

    /// A bundled family's other subsets at `weight`, loaded once.
    fn subsets(&self, family: &str, weight: u16) -> Arc<[Arc<Face>]> {
        let key = (family.to_owned(), weight);
        if let Some(found) = self.subsets.lock().ok().and_then(|s| s.get(&key).cloned()) {
            return found;
        }
        let slug = package_slug(family);
        let prefix = format!("{slug}-");
        let suffix = format!("-{weight}-normal.woff");
        let mut named: Vec<(usize, String, PathBuf)> = self
            .root
            .as_ref()
            .and_then(|root| std::fs::read_dir(root.join(&slug).join("files")).ok())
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
        let faces: Arc<[Arc<Face>]> = named
            .into_iter()
            .filter_map(|(_, _, path)| {
                let bytes = std::fs::read(path).ok()?;
                Face::from_woff(&bytes).ok().map(Arc::new)
            })
            .collect();
        if let Ok(mut s) = self.subsets.lock() {
            s.insert(key, Arc::clone(&faces));
        }
        faces
    }

    /// The fallback for `cluster`: the font's family's other subsets at its weight; then the families of the
    /// cluster's script (emoji, Arabic, Japanese, Korean, Chinese); then any face of the system that maps it, colour
    /// faces only for emoji.
    fn find(
        &self,
        family: &str,
        weight: u16,
        cluster: &str,
        script: Script,
        han: Han,
    ) -> Option<Drawn> {
        if let Some(weights) = self.bundled_weights.get(family)
            && let Some((w, bold)) = chosen_weight(weights, weight)
            && let Some(face) = self
                .subsets(family, w)
                .iter()
                .find(|f| f.covers_cluster(cluster))
        {
            return Some(Drawn {
                face: Arc::clone(face),
                bold,
                fallbacks: None,
            });
        }
        for candidate in script_families(cluster, script, han) {
            if candidate == family {
                continue;
            }
            if let Some(drawn) = self.drawn(candidate, weight)
                && drawn.face.covers_cluster(cluster)
            {
                return Some(drawn);
            }
        }
        self.scan.wait();
        let emoji = is_emoji_cluster(cluster);
        let passes: &[Option<bool>] = if emoji {
            &[Some(true), None]
        } else {
            &[Some(false)]
        };
        for &colour in passes {
            let families: Vec<(String, u16)> = {
                let sys = self.system.read().ok()?;
                sys.order
                    .iter()
                    .filter(|f| f.as_str() != family)
                    .filter_map(|f| {
                        let (w, _) = chosen_weight(sys.weights.get(f)?, weight)?;
                        let c = sys.candidates.get(&(f.clone(), w))?;
                        let colour_ok = colour.is_none_or(|want| c.color == want);
                        (colour_ok && cluster_covered(cluster, &|cp| c.maps(cp), &|_, _| false))
                            .then(|| (f.clone(), w))
                    })
                    .collect()
            };
            for (f, _) in families {
                if let Some(drawn) = self.drawn(&f, weight)
                    && drawn.face.covers_cluster(cluster)
                {
                    return Some(drawn);
                }
            }
        }
        None
    }
}

impl Fallbacks for Inner {
    fn fallback(&self, font: &Font, cluster: &str, script: Script, context: &str) -> Option<Drawn> {
        // the family `face_for` draws the font with: its own, or Inter in its place
        let family = if self.weights(&font.family).is_empty() {
            "Inter"
        } else {
            font.family.as_str()
        };
        let han = han_style(context);
        let key = FallbackKey {
            family: family.to_owned(),
            weight: font.weight,
            cluster: cluster.to_owned(),
            script,
            han,
        };
        if let Some(found) = self.found.lock().ok().and_then(|f| f.get(&key).cloned()) {
            return found;
        }
        let found = self.find(family, font.weight, cluster, script, han);
        if let Ok(mut f) = self.found.lock() {
            f.insert(key, found.clone());
        }
        found
    }
}

impl FontBook for BundledFontBook {
    fn weights(&self, family: &str) -> Vec<u16> {
        self.inner.weights(family)
    }

    fn face(&self, family: &str, weight: u16) -> Option<Arc<Face>> {
        self.inner.face(family, weight)
    }

    fn fallbacks(&self) -> Option<Arc<dyn Fallbacks>> {
        Some(Arc::clone(&self.inner) as Arc<dyn Fallbacks>)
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

    #[test]
    fn han_takes_the_regional_style_of_the_kana_or_hangul_around_it() {
        assert_eq!(han_style("東京タワー"), Han::Japanese);
        assert_eq!(han_style("한국어 漢字"), Han::Korean);
        assert_eq!(han_style("你好世界"), Han::Chinese);
        let han = script_families("字", Script::HAN, Han::Japanese);
        assert_eq!(han[0], "Noto Sans JP");
        assert!(han.contains(&"PingFang SC"));
        assert_eq!(
            script_families("\u{1F600}", Script::LATIN, Han::Chinese),
            EMOJI_FAMILIES
        );
        assert_eq!(
            script_families("ب", Script::ARABIC, Han::Chinese),
            ARABIC_FAMILIES
        );
        assert!(script_families("a", Script::LATIN, Han::Chinese).is_empty());
    }
}
