use crate::color_kit::ColorKit;
use editor_core::cube::{
    LOOK_SHAPER_SIZE, encode_look_grid_rgba16f, encode_look_shaper_rgba16f, parse_cube,
};
use editor_core::project::ClipLook;
use editor_gpu::compositing::Picture;
use editor_gpu::effect_chain::{ChainDataTexture, DataBinding, EffectChain};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

struct CachedEncodedLook {
    key: String,
    grid_size: u32,
    grid_min: [f32; 3],
    grid_max: [f32; 3],
    grid_rgba16f: Vec<u16>,
    shaper: Option<([f32; 3], [f32; 3], Vec<u16>)>,
}

fn look_cache() -> &'static Mutex<VecDeque<CachedEncodedLook>> {
    static CACHE: OnceLock<Mutex<VecDeque<CachedEncodedLook>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(8)))
}

pub(crate) fn color_kit_hash(kit: &ColorKit) -> u64 {
    use std::hash::{Hash, Hasher};
    let settings = kit.settings();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    settings.config.hash(&mut hasher);
    settings.working_space.hash(&mut hasher);
    settings.display.hash(&mut hasher);
    settings.view.hash(&mut hasher);
    settings.hdr_view.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn inline_look_cache_key(look: &ClipLook, cube_text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    cube_text.hash(&mut hasher);
    format!(
        "look:{}:{}:{}:{:016x}",
        look.id,
        look.blue_fastest,
        cube_text.len(),
        hasher.finish()
    )
}

pub(super) fn apply_inline_look(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    chain: &EffectChain,
    look: &ClipLook,
    cube_text: &str,
    source: &Picture,
    size: (u32, u32),
) -> Result<Picture, String> {
    let cache_key = inline_look_cache_key(look, cube_text);
    let (grid_key, grid_size, grid_min, grid_max, grid_rgba16f, shaper_opt) = {
        let mut cache = look_cache().lock().map_err(|_| "look cache poisoned")?;
        if let Some(pos) = cache.iter().position(|e| e.key == cache_key) {
            let Some(e) = cache.remove(pos) else {
                return Err("look cache index out of bounds".into());
            };
            let tuple = (
                e.key.clone(),
                e.grid_size,
                e.grid_min,
                e.grid_max,
                e.grid_rgba16f.clone(),
                e.shaper.clone(),
            );
            cache.push_back(e);
            tuple
        } else {
            let parsed = parse_cube(cube_text, look.blue_fastest)?;
            let lut3d = parsed
                .lut3d
                .ok_or_else(|| format!("look `{}` has no LUT_3D_SIZE", look.id))?;
            let grid_rgba16f = encode_look_grid_rgba16f(&lut3d);
            let shaper = parsed
                .shaper
                .as_ref()
                .map(|s| (s.domain_min, s.domain_max, encode_look_shaper_rgba16f(s)));
            let entry = CachedEncodedLook {
                key: cache_key.clone(),
                grid_size: lut3d.size,
                grid_min: lut3d.domain_min,
                grid_max: lut3d.domain_max,
                grid_rgba16f: grid_rgba16f.clone(),
                shaper: shaper.clone(),
            };
            if cache.len() >= 8 {
                cache.pop_front();
            }
            cache.push_back(entry);
            (
                cache_key,
                lut3d.size,
                lut3d.domain_min,
                lut3d.domain_max,
                grid_rgba16f,
                shaper,
            )
        }
    };
    let (has_shaper, s_min, s_max, shaper_words) = match &shaper_opt {
        Some((mn, mx, words)) => (1.0f32, *mn, *mx, Some(words)),
        None => (0.0f32, [0.0f32; 3], [1.0f32; 3], None),
    };
    let uniforms: [f32; 16] = [
        grid_min[0],
        grid_min[1],
        grid_min[2],
        look.intensity as f32,
        grid_max[0],
        grid_max[1],
        grid_max[2],
        grid_size as f32,
        s_min[0],
        s_min[1],
        s_min[2],
        has_shaper,
        s_max[0],
        s_max[1],
        s_max[2],
        0.0,
    ];
    let grid_key_3d = format!("{grid_key}:3d");
    let shaper_key = format!("{grid_key}:shaper");
    chain.apply_look(
        device,
        encoder,
        source,
        size,
        &uniforms,
        ChainDataTexture {
            dimension: DataBinding::D3,
            key: &grid_key_3d,
            width: grid_size,
            height: grid_size,
            depth: grid_size,
            rgba16f: &grid_rgba16f,
        },
        shaper_words.map(|words| ChainDataTexture {
            dimension: DataBinding::D2,
            key: &shaper_key,
            width: LOOK_SHAPER_SIZE as u32,
            height: 1,
            depth: 1,
            rgba16f: words,
        }),
    )
}
