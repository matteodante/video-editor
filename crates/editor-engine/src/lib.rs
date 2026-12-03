//! The v2 engine's render path for a clip (Master Plan v8, section 2.4; slice 0 of `docs/v2/SLICES.md`): the player
//! Gate B measured in `v2/gates/b2-fluidity`, moved out of the gate into the core product crates.
//!
//! - [`plan`]: what each output frame reads (0.1.11's motion-blur plan, kept inside the file).
//! - [`player`]: one output frame at a time: decode ahead, staging, the clip's stage through editor-gpu's `ClipStage`
//!   seam, optical flow, vector blur, and the caches 0.1.11's preview keeps.
//! - [`playback`]: one clip's transport on its own threads: requests (play, stop, seek, a cached play), the frames
//!   drawn into a `FramePresenter`'s slots and handed out once the GPU has finished them.
//! - [`schedule`]: what the playback's producer does next (latest wins), testable alone.
//! - [`source`]: which decoder a file is opened with, for the platform's importer.
//! - [`lru`]: the small store those caches use; [`pool`]: the textures the player takes again instead of allocating.
//! - [`scene`]: a project's frame as the compositor draws it, sub-compositions drawn first into pictures of their own.
//! - [`text`]: a text layer's draws, its glyphs shaped and placed where Skia places them.
//! - [`video`]: a project's video frames for the scene, one decoder per media, the frames' leases kept until submitted.
pub mod audio_mixer;
pub mod audio_out;
pub mod export;
pub mod fonts;
pub mod kits;
pub mod lru;
pub mod plan;
pub mod playback;
pub mod player;
pub mod pool;
pub mod proxy;
pub mod ram_cache;
pub mod retime;
pub mod scene;
pub mod schedule;
pub mod source;
pub mod text;
pub mod video;
