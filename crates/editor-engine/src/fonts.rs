use crate::text::{Drawn, Fallbacks, FontBook, chosen_weight};
use editor_core::text::{BUNDLED_FAMILIES, Font};
use editor_text::{Face, Script, Tag, cluster_covered, is_emoji_cluster, probe_font_bytes};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

pub use crate::desktop_font_provider::DesktopFontProvider;

const WEIGHTS: &[u16] = &[100, 200, 300, 400, 500, 600, 700, 800, 900];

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

/// Encoded font payload returned by a [`FontProvider`].
#[derive(Clone, Debug)]
pub enum FontData {
    /// WOFF 1.0 payload decoded via [`Face::from_woff`].
    Woff(Vec<u8>),
    /// Raw TrueType/OpenType/TTC bytes with a collection face index.
    Sfnt { bytes: Arc<Vec<u8>>, index: u32 },
}

/// Metadata for a discoverable font face (system or host-supplied) that can be lazily loaded via
/// [`FontProvider::load_system_face`].
#[derive(Clone, Debug)]
pub struct FontDescriptor {
    /// Opaque provider-owned key passed back to [`FontProvider::load_system_face`].
    pub id: String,
    pub family: String,
    pub weight: u16,
    pub weight_axis: Option<(u16, u16)>,
    pub italic: bool,
    pub color: bool,
    pub coverage: Arc<[(u32, u32)]>,
}

/// Transport- and platform-agnostic font source for [`BundledFontBook`] and [`crate::api::EngineApi`].
///
/// Desktop hosts default to [`DesktopFontProvider`], while headless, mobile, or sandboxed hosts can
/// inject [`MemoryFontProvider`], [`NoopFontProvider`], or any custom implementation with zero
/// filesystem coupling.
pub trait FontProvider: Send + Sync {
    /// Family names to eagerly load as bundled primary faces.
    fn bundled_families(&self) -> Vec<String> {
        BUNDLED_FAMILIES.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Loads the primary bundled face payload for `family` at `weight` (e.g. Latin subset).
    fn load_bundled_face(&self, family: &str, weight: u16) -> Option<FontData>;

    /// Loads additional script subsets for a bundled `family` at `weight`, in preferred fallback order.
    fn load_bundled_subsets(&self, family: &str, weight: u16) -> Vec<FontData>;

    /// Discovers available system or host-supplied faces for lazy loading and script fallback.
    fn discover_system_faces(&self) -> Vec<FontDescriptor>;

    /// Whether [`Self::discover_system_faces`] should run on a background thread (`true` for desktop OS
    /// folder scans; `false` for fast in-memory or closed providers).
    fn discover_async(&self) -> bool {
        false
    }

    /// Loads the raw payload for a face previously advertised by [`Self::discover_system_faces`].
    fn load_system_face(&self, id: &str) -> Option<FontData>;
}

/// Empty [`FontProvider`] for headless or sandboxed hosts that perform no font I/O.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopFontProvider;

impl FontProvider for NoopFontProvider {
    fn bundled_families(&self) -> Vec<String> {
        Vec::new()
    }

    fn load_bundled_face(&self, _family: &str, _weight: u16) -> Option<FontData> {
        None
    }

    fn load_bundled_subsets(&self, _family: &str, _weight: u16) -> Vec<FontData> {
        Vec::new()
    }

    fn discover_system_faces(&self) -> Vec<FontDescriptor> {
        Vec::new()
    }

    fn load_system_face(&self, _id: &str) -> Option<FontData> {
        None
    }
}

/// Pure in-memory [`FontProvider`] for headless, mobile, WASM, or test hosts without filesystem access.
#[derive(Clone, Debug, Default)]
pub struct MemoryFontProvider {
    bundled: HashMap<(String, u16), FontData>,
    subsets: HashMap<(String, u16), Vec<FontData>>,
    system_descriptors: Vec<FontDescriptor>,
    system_data: HashMap<String, FontData>,
    next_id: usize,
}

impl MemoryFontProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_bundled_woff(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        bytes: Vec<u8>,
    ) -> &mut Self {
        self.bundled
            .insert((family.into(), weight), FontData::Woff(bytes));
        self
    }

    pub fn add_bundled_sfnt(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        bytes: Arc<Vec<u8>>,
        index: u32,
    ) -> &mut Self {
        self.bundled
            .insert((family.into(), weight), FontData::Sfnt { bytes, index });
        self
    }

    pub fn add_bundled_subset_woff(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        bytes: Vec<u8>,
    ) -> &mut Self {
        self.subsets
            .entry((family.into(), weight))
            .or_default()
            .push(FontData::Woff(bytes));
        self
    }

    pub fn add_bundled_subset_sfnt(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        bytes: Arc<Vec<u8>>,
        index: u32,
    ) -> &mut Self {
        self.subsets
            .entry((family.into(), weight))
            .or_default()
            .push(FontData::Sfnt { bytes, index });
        self
    }

    /// Probes in-memory SFNT/TTF/OTF/TTC bytes and registers every contained face as a lazy system face.
    pub fn add_system_sfnt(&mut self, bytes: Arc<Vec<u8>>) -> &mut Self {
        for probed in probe_font_bytes(&bytes) {
            let id = format!("mem-{}", self.next_id);
            self.next_id += 1;
            self.system_data.insert(
                id.clone(),
                FontData::Sfnt {
                    bytes: Arc::clone(&bytes),
                    index: probed.index,
                },
            );
            self.system_descriptors.push(FontDescriptor {
                id,
                family: probed.family,
                weight: probed.weight,
                weight_axis: probed.weight_axis,
                italic: probed.italic,
                color: probed.color,
                coverage: Arc::from(probed.coverage),
            });
        }
        self
    }

    /// Registers an explicit descriptor and its encoded payload as a system face.
    pub fn add_system_descriptor(
        &mut self,
        descriptor: FontDescriptor,
        data: FontData,
    ) -> &mut Self {
        self.system_data.insert(descriptor.id.clone(), data);
        self.system_descriptors.push(descriptor);
        self
    }
}

impl FontProvider for MemoryFontProvider {
    fn bundled_families(&self) -> Vec<String> {
        let mut set: BTreeSet<String> = self.bundled.keys().map(|(f, _)| f.clone()).collect();
        for &fam in &BUNDLED_FAMILIES {
            if self.bundled.keys().any(|(f, _)| f == fam) {
                set.insert(fam.to_owned());
            }
        }
        set.into_iter().collect()
    }

    fn load_bundled_face(&self, family: &str, weight: u16) -> Option<FontData> {
        self.bundled.get(&(family.to_owned(), weight)).cloned()
    }

    fn load_bundled_subsets(&self, family: &str, weight: u16) -> Vec<FontData> {
        self.subsets
            .get(&(family.to_owned(), weight))
            .cloned()
            .unwrap_or_default()
    }

    fn discover_system_faces(&self) -> Vec<FontDescriptor> {
        self.system_descriptors.clone()
    }

    fn load_system_face(&self, id: &str) -> Option<FontData> {
        self.system_data.get(id).cloned()
    }
}

fn decode_font_data(data: FontData) -> Option<Face> {
    match data {
        FontData::Woff(bytes) => Face::from_woff(&bytes).ok(),
        FontData::Sfnt { bytes, index } => Face::from_shared(bytes, index).ok(),
    }
}

#[derive(Clone)]
struct SystemCandidate {
    id: String,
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

/// Indexes discovered [`FontDescriptor`]s, expanding variable faces' `wght` ranges into every
/// hundred within range so fallback can pick a face without loading bytes eagerly.
fn index_descriptors(descriptors: Vec<FontDescriptor>) -> SystemFonts {
    let mut weight_sets: HashMap<String, BTreeSet<u16>> = HashMap::new();
    let mut candidates: HashMap<(String, u16), SystemCandidate> = HashMap::new();
    for probed in descriptors {
        let coverage = probed.coverage;
        let mut offer = |weight: u16, instance: Option<u16>| {
            weight_sets
                .entry(probed.family.clone())
                .or_default()
                .insert(weight);
            let candidate = SystemCandidate {
                id: probed.id.clone(),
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
        order,
    }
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
    provider: Arc<dyn FontProvider>,
    bundled_weights: HashMap<String, Vec<u16>>,
    bundled_faces: FaceMap,
    /// A bundled family's subsets other than `latin` at one weight, loaded the first time a cluster needs them.
    subsets: Mutex<SubsetMap>,
    system: RwLock<SystemFonts>,
    scan: ScanSync,
    /// Each cluster's fallback once found (or found missing).
    found: Mutex<HashMap<FallbackKey, Option<Drawn>>>,
}

#[derive(Clone)]
pub struct BundledFontBook {
    inner: Arc<Inner>,
}

fn load_bundled(provider: &dyn FontProvider) -> (HashMap<String, Vec<u16>>, FaceMap) {
    let mut weights = HashMap::new();
    let mut faces = HashMap::new();
    for family in provider.bundled_families() {
        let mut loaded = Vec::new();
        for &w in WEIGHTS {
            let Some(data) = provider.load_bundled_face(&family, w) else {
                continue;
            };
            if let Some(face) = decode_font_data(data) {
                faces.insert((family.clone(), w), Arc::new(face));
                loaded.push(w);
            }
        }
        if !loaded.is_empty() {
            weights.insert(family, loaded);
        }
    }
    (weights, faces)
}

impl BundledFontBook {
    /// Builds a font book backed by any pluggable [`FontProvider`].
    pub fn from_provider(provider: Arc<dyn FontProvider>) -> Self {
        let (bundled_weights, bundled_faces) = load_bundled(provider.as_ref());
        let run_async = provider.discover_async();
        let (system, scan_done) = if run_async {
            (SystemFonts::default(), false)
        } else {
            (index_descriptors(provider.discover_system_faces()), true)
        };
        let book = BundledFontBook {
            inner: Arc::new(Inner {
                provider,
                bundled_weights,
                bundled_faces,
                subsets: Mutex::new(HashMap::new()),
                system: RwLock::new(system),
                scan: ScanSync::new(scan_done),
                found: Mutex::new(HashMap::new()),
            }),
        };
        if run_async {
            let inner = Arc::clone(&book.inner);
            if std::thread::Builder::new()
                .name("os-font-scan".into())
                .spawn(move || inner.scan_system())
                .is_err()
            {
                book.inner.scan_system();
            }
        }
        book
    }

    /// The bundled font families under `root`, with no system faces.
    pub fn load_from(root: &Path, _all_catalog: bool) -> Self {
        Self::from_provider(Arc::new(DesktopFontProvider::from_bundled_root(root)))
    }

    /// The bundled font families under `root` (if any) and, as the system's faces, exactly `files`.
    pub fn from_files(root: Option<&Path>, files: &[PathBuf]) -> Self {
        Self::from_provider(Arc::new(DesktopFontProvider::from_files(
            root.map(Path::to_path_buf),
            files.to_vec(),
        )))
    }

    fn new_shared() -> Self {
        Self::from_provider(Arc::new(DesktopFontProvider::system()))
    }

    pub fn shared() -> &'static Self {
        static BOOK: OnceLock<BundledFontBook> = OnceLock::new();
        BOOK.get_or_init(Self::new_shared)
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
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
        let indexed = index_descriptors(self.provider.discover_system_faces());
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
        let candidate = {
            let sys = self.system.read().ok()?;
            if let Some(face) = sys.faces.get(&key) {
                return Some(Arc::clone(face));
            }
            sys.candidates.get(&key)?.clone()
        };
        let data = self.provider.load_system_face(&candidate.id)?;
        let face = decode_font_data(data)?;
        let face = Arc::new(match candidate.instance {
            Some(w) => face.instance(&[(Tag::new(b"wght"), f32::from(w))]),
            None => face,
        });
        if let Ok(mut sys) = self.system.write() {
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
        let faces: Arc<[Arc<Face>]> = self
            .provider
            .load_bundled_subsets(family, weight)
            .into_iter()
            .filter_map(|data| decode_font_data(data).map(Arc::new))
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
            book.family_count() >= BUNDLED_FAMILIES.len(),
            "expected all bundled Latin families, got {}",
            book.family_count()
        );
        assert!(book.weights("Bricolage Grotesque").contains(&700));
        assert!(book.weights("Inter").contains(&400));
        assert!(book.face("Inter", 400).is_some());
        assert!(book.face("Inter", 700).is_some());
    }

    #[test]
    fn noop_font_provider_exposes_no_fonts_without_scanning_disk() {
        let book = BundledFontBook::from_provider(Arc::new(NoopFontProvider));
        assert_eq!(book.family_count(), 0);
        assert!(book.available_families().is_empty());
        assert!(book.face("Inter", 400).is_none());
    }

    #[test]
    fn memory_font_provider_loads_bundled_and_system_faces_without_os_scan() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-text/tests/fonts/test-bitmap-cbdt.ttf");
        let sfnt = Arc::new(std::fs::read(&fixture).expect("read fixture font"));
        let mut provider = MemoryFontProvider::new();
        provider
            .add_bundled_sfnt("InMemorySans", 400, Arc::clone(&sfnt), 0)
            .add_system_sfnt(Arc::clone(&sfnt));
        let book = BundledFontBook::from_provider(Arc::new(provider));
        assert_eq!(book.family_count(), 1);
        assert_eq!(book.weights("InMemorySans"), vec![400]);
        assert!(book.face("InMemorySans", 400).is_some());
        assert!(
            book.available_families()
                .iter()
                .any(|f| f == "InMemorySans")
        );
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
