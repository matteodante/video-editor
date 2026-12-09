use editor_core::lottie::{LottieTiming, lottie_frame};
use editor_gpu::compositing::Picture;
use editor_lottie::Animation;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MAX_ANIMATIONS: usize = 16;
const MAX_CACHED_FRAMES: usize = 64;
const MAX_CACHED_FRAME_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AnimationKey {
    media_id: String,
    path: PathBuf,
    size: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FrameKey {
    media_id: String,
    path: PathBuf,
    frame_milli: i64,
    size: (u32, u32),
}

#[derive(Default)]
struct AnimationCache {
    order: VecDeque<AnimationKey>,
    entries: HashMap<AnimationKey, Animation>,
}

impl AnimationCache {
    fn touch(&mut self, key: &AnimationKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    fn get_mut(&mut self, key: &AnimationKey) -> Option<&mut Animation> {
        if self.entries.contains_key(key) {
            self.touch(key);
        }
        self.entries.get_mut(key)
    }

    fn insert(&mut self, key: AnimationKey, anim: Animation) {
        self.entries.insert(key.clone(), anim);
        self.touch(&key);
        while self.order.len() > MAX_ANIMATIONS {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
    }

    fn evict_media(&mut self, media_id: &str) {
        self.order.retain(|k| k.media_id != media_id);
        self.entries.retain(|k, _| k.media_id != media_id);
    }

    fn clear(&mut self) {
        self.order.clear();
        self.entries.clear();
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

struct CachedFrame {
    picture: Rc<Picture>,
    bytes: usize,
}

#[derive(Default)]
struct FrameCache {
    order: VecDeque<FrameKey>,
    entries: HashMap<FrameKey, CachedFrame>,
    total_bytes: usize,
}

impl FrameCache {
    fn touch(&mut self, key: &FrameKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    fn get(&mut self, key: &FrameKey) -> Option<Rc<Picture>> {
        let pic = self.entries.get(key).map(|f| Rc::clone(&f.picture))?;
        self.touch(key);
        Some(pic)
    }

    fn insert(&mut self, key: FrameKey, picture: Rc<Picture>, bytes: usize) {
        if let Some(prev) = self
            .entries
            .insert(key.clone(), CachedFrame { picture, bytes })
        {
            self.total_bytes = self.total_bytes.saturating_sub(prev.bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.touch(&key);
        while self.order.len() > 1
            && (self.order.len() > MAX_CACHED_FRAMES || self.total_bytes > MAX_CACHED_FRAME_BYTES)
        {
            if let Some(old) = self.order.pop_front()
                && let Some(evicted) = self.entries.remove(&old)
            {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
        }
    }

    fn evict_media(&mut self, media_id: &str) {
        self.order.retain(|k| k.media_id != media_id);
        let mut removed_bytes = 0usize;
        self.entries.retain(|k, v| {
            if k.media_id == media_id {
                removed_bytes = removed_bytes.saturating_add(v.bytes);
                false
            } else {
                true
            }
        });
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);
    }

    fn clear(&mut self) {
        self.order.clear();
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

fn estimated_mip_bytes((w, h): (u32, u32)) -> usize {
    let base = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    base.saturating_add(base / 3)
}

fn is_zip_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04"
}

fn is_dotlottie_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lottie"))
}

fn read_zip_entry(archive: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<Vec<u8>> {
    let mut file = archive.by_name(name).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(buf)
}

#[derive(serde::Deserialize)]
struct DotLottieInitial {
    animation: Option<String>,
}

#[derive(serde::Deserialize)]
struct DotLottieAnimationEntry {
    id: Option<String>,
}

#[derive(serde::Deserialize)]
struct DotLottieManifest {
    version: Option<String>,
    initial: Option<DotLottieInitial>,
    animations: Option<Vec<DotLottieAnimationEntry>>,
}

fn extract_dotlottie_json(bytes: &[u8], path: &Path) -> Result<String, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("opening dotLottie archive `{}`: {e}", path.display()))?;

    let mut extracted: Option<Vec<u8>> = None;
    if let Some(manifest_bytes) = read_zip_entry(&mut archive, "manifest.json")
        && let Ok(manifest) = serde_json::from_slice::<DotLottieManifest>(&manifest_bytes)
    {
        let v2 = manifest.version.as_deref() == Some("2");
        let active_id = manifest
            .initial
            .as_ref()
            .and_then(|i| i.animation.as_deref())
            .or_else(|| {
                manifest
                    .animations
                    .as_deref()
                    .and_then(|arr| arr.first())
                    .and_then(|item| item.id.as_deref())
            });
        if let Some(id) = active_id {
            let candidates = if v2 {
                [
                    format!("a/{id}.json"),
                    format!("a/{id}.lot"),
                    format!("animations/{id}.json"),
                    format!("animations/{id}.lot"),
                ]
            } else {
                [
                    format!("animations/{id}.json"),
                    format!("animations/{id}.lot"),
                    format!("a/{id}.json"),
                    format!("a/{id}.lot"),
                ]
            };
            for candidate in &candidates {
                if let Some(data) = read_zip_entry(&mut archive, candidate) {
                    extracted = Some(data);
                    break;
                }
            }
        }
    }

    if extracted.is_none() {
        let mut fallback_name: Option<String> = None;
        for idx in 0..archive.len() {
            if let Ok(entry) = archive.by_index(idx) {
                let name = entry.name().to_owned();
                if entry.is_dir() || name.eq_ignore_ascii_case("manifest.json") {
                    continue;
                }
                let lower = name.to_ascii_lowercase();
                if (lower.starts_with("animations/") || lower.starts_with("a/"))
                    && (lower.ends_with(".json") || lower.ends_with(".lot"))
                {
                    fallback_name = Some(name);
                    break;
                }
                if fallback_name.is_none() && lower.ends_with(".json") {
                    fallback_name = Some(name);
                }
            }
        }
        if let Some(name) = fallback_name {
            extracted = read_zip_entry(&mut archive, &name);
        }
    }

    let raw = extracted.ok_or_else(|| {
        format!(
            "dotLottie archive `{}` contains no animation JSON",
            path.display()
        )
    })?;
    let text = String::from_utf8(raw).map_err(|e| {
        format!(
            "dotLottie animation in `{}` is not UTF-8: {e}",
            path.display()
        )
    })?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn read_lottie_json(path: &Path) -> Result<String, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("reading Lottie `{}`: {e}", path.display()))?;
    if is_zip_magic(&bytes) || is_dotlottie_ext(path) {
        return extract_dotlottie_json(&bytes, path);
    }
    let text = String::from_utf8(bytes)
        .map_err(|e| format!("Lottie `{}` is not UTF-8: {e}", path.display()))?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

pub struct LottieKit {
    files: RefCell<HashMap<String, PathBuf>>,
    animations: RefCell<AnimationCache>,
    frames: RefCell<FrameCache>,
}

impl LottieKit {
    pub fn new(files: HashMap<String, PathBuf>) -> Self {
        Self {
            files: RefCell::new(files),
            animations: RefCell::new(AnimationCache::default()),
            frames: RefCell::new(FrameCache::default()),
        }
    }

    pub fn add_files(&self, files: &HashMap<String, PathBuf>) {
        let mut current = self.files.borrow_mut();
        let mut animations = self.animations.borrow_mut();
        let mut frames = self.frames.borrow_mut();
        for (id, path) in files {
            let changed = current.get(id).is_some_and(|prev| prev != path);
            if changed {
                animations.evict_media(id);
                frames.evict_media(id);
            }
            current.insert(id.clone(), path.clone());
        }
    }

    pub fn clear_frames(&self) {
        self.frames.borrow_mut().clear();
    }

    pub fn clear(&self) {
        self.animations.borrow_mut().clear();
        self.frames.borrow_mut().clear();
    }

    pub fn cached_animation_count(&self) -> usize {
        self.animations.borrow().len()
    }

    pub fn cached_frame_count(&self) -> usize {
        self.frames.borrow().len()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        media_id: &str,
        timing: &LottieTiming,
        local_frame: i64,
        project_fps: f64,
        size: (u32, u32),
    ) -> Result<Rc<Picture>, String> {
        if size.0 == 0 || size.1 == 0 {
            return Err(format!(
                "Lottie `{media_id}` has empty raster size {}x{}",
                size.0, size.1
            ));
        }
        let path = self
            .files
            .borrow()
            .get(media_id)
            .cloned()
            .ok_or_else(|| format!("the Lottie media `{media_id}` has no file path"))?;

        let raw_no = lottie_frame(timing, local_frame as f64, project_fps);
        let lottie_no = if raw_no.is_finite() {
            raw_no.max(0.0)
        } else {
            0.0
        };
        let frame_milli = (lottie_no * 1000.0).round() as i64;

        let frame_key = FrameKey {
            media_id: media_id.to_owned(),
            path: path.clone(),
            frame_milli,
            size,
        };
        if let Some(hit) = self.frames.borrow_mut().get(&frame_key) {
            return Ok(hit);
        }

        let anim_key = AnimationKey {
            media_id: media_id.to_owned(),
            path: path.clone(),
            size,
        };
        let rgba = {
            let mut animations = self.animations.borrow_mut();
            match animations.get_mut(&anim_key) {
                Some(anim) => anim.frame(lottie_no)?,
                None => {
                    let json = read_lottie_json(&path)?;
                    let mut loaded = Animation::new(&json, size.0, size.1)?;
                    let frame = loaded.frame(lottie_no)?;
                    animations.insert(anim_key, loaded);
                    frame
                }
            }
        };

        let pic = Rc::new(Picture::upload(device, queue, &rgba, size));
        self.frames
            .borrow_mut()
            .insert(frame_key, Rc::clone(&pic), estimated_mip_bytes(size));
        Ok(pic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::lottie::LoopMode;
    use editor_gpu::device::Gpu;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    const SQUARE: &str = r#"{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":64,"h":64,"layers":[{"ddd":0,"ind":1,"ty":4,"sr":1,
        "ks":{"o":{"a":0,"k":100},"r":{"a":0,"k":0},"p":{"a":1,"k":[{"t":0,"s":[16,32,0]},{"t":29,"s":[48,32,0]}]},
        "a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]}},"ao":0,"ip":0,"op":30,"st":0,"bm":0,
        "shapes":[{"ty":"gr","it":[{"ty":"rc","d":1,"s":{"a":0,"k":[16,16]},"p":{"a":0,"k":[0,0]},"r":{"a":0,"k":0}},
        {"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":100},"r":1},{"ty":"tr","p":{"a":0,"k":[0,0]},
        "a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":100}}]}]}]}"#;

    fn timing() -> LottieTiming {
        LottieTiming {
            total_frames: 30.0,
            frame_rate: 30.0,
            speed: 1.0,
            looped: true,
            reversed: false,
            loop_mode: LoopMode::Loop,
            segment_start: None,
            segment_end: None,
        }
    }

    fn write_dotlottie(path: &Path, manifest: &str, anim_entry: &str, json: &str) {
        let file = std::fs::File::create(path).expect("create dotlottie");
        let mut zip = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zip.start_file("manifest.json", opts).expect("manifest");
        zip.write_all(manifest.as_bytes()).expect("write manifest");
        zip.start_file(anim_entry, opts).expect("anim entry");
        zip.write_all(json.as_bytes()).expect("write anim");
        zip.finish().expect("finish zip");
    }

    #[test]
    fn caches_animation_and_pictures_and_evicts_on_relink() {
        let gpu = Gpu::new(false).expect("GPU");
        let pid = std::process::id();
        let p1 = std::env::temp_dir().join(format!("dcs_lottie_kit_a_{pid}.json"));
        let p2 = std::env::temp_dir().join(format!("dcs_lottie_kit_b_{pid}.json"));
        std::fs::write(&p1, SQUARE).expect("write p1");
        std::fs::write(&p2, SQUARE).expect("write p2");

        let kit = LottieKit::new(HashMap::from([("lot".into(), p1.clone())]));
        let t = timing();

        let pic0 = kit
            .frame(&gpu.device, &gpu.queue, "lot", &t, 0, 30.0, (64, 64))
            .expect("frame 0");
        let pic0_hit = kit
            .frame(&gpu.device, &gpu.queue, "lot", &t, 0, 30.0, (64, 64))
            .expect("frame 0 cache hit");
        assert!(
            Rc::ptr_eq(&pic0, &pic0_hit),
            "repeated request for same frame must hit Picture cache"
        );
        assert_eq!(kit.cached_animation_count(), 1);
        assert_eq!(kit.cached_frame_count(), 1);

        let pic15 = kit
            .frame(&gpu.device, &gpu.queue, "lot", &t, 15, 30.0, (64, 64))
            .expect("frame 15");
        assert!(!Rc::ptr_eq(&pic0, &pic15));
        assert_eq!(kit.cached_animation_count(), 1);
        assert_eq!(kit.cached_frame_count(), 2);

        // Relinking to a new path invalidates cached animation and frames.
        kit.add_files(&HashMap::from([("lot".into(), p2.clone())]));
        assert_eq!(kit.cached_animation_count(), 0);
        assert_eq!(kit.cached_frame_count(), 0);

        let _ = std::fs::remove_file(&p1);
        let _ = std::fs::remove_file(&p2);
    }

    #[test]
    fn loads_dotlottie_v1_and_v2_archives() {
        let gpu = Gpu::new(false).expect("GPU");
        let pid = std::process::id();
        let v1 = std::env::temp_dir().join(format!("dcs_lottie_v1_{pid}.lottie"));
        let v2 = std::env::temp_dir().join(format!("dcs_lottie_v2_{pid}.lottie"));
        write_dotlottie(
            &v1,
            r#"{"version":"1.0","animations":[{"id":"hero"}]}"#,
            "animations/hero.json",
            SQUARE,
        );
        write_dotlottie(
            &v2,
            r#"{"version":"2","initial":{"animation":"main"},"animations":[{"id":"main"}]}"#,
            "a/main.json",
            SQUARE,
        );

        let kit = LottieKit::new(HashMap::from([
            ("v1".into(), v1.clone()),
            ("v2".into(), v2.clone()),
        ]));
        let t = timing();
        kit.frame(&gpu.device, &gpu.queue, "v1", &t, 5, 30.0, (64, 64))
            .expect("dotLottie v1 frame");
        kit.frame(&gpu.device, &gpu.queue, "v2", &t, 10, 30.0, (64, 64))
            .expect("dotLottie v2 frame");

        let _ = std::fs::remove_file(&v1);
        let _ = std::fs::remove_file(&v2);
    }
}
