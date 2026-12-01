//! The render path of one clip, frame by frame (the player Gate B measured in `v2/gates/b2-fluidity`, moved here):
//! decode (ahead, seeking in place), import without a copy, staging at the preview's size in one pass, the clip's
//! stage through the [`ClipStage`] seam (the stabilization warp, when the composition registers it), 0.1.11's optical
//! flow and vector blur, and the caches 0.1.11's preview keeps (decoded frames back to two before the current one, 8
//! staged frames, 8 gaps between staged frames, 4 between raw frames).
//!
//! One output frame is recorded into the caller's encoder ([`Player::render`]); the caller submits, then retires the
//! frame leases ([`Player::leases`]) so the decoder's frames come back only after the GPU has finished with them.
//!
//! The textures and gaps the player lets go of are taken again instead of allocated anew ([`TexturePool`], and the
//! gaps' buffers through `OpticalFlow::measure_into`); a picture is shared (`Rc`), so one a caller still holds is never
//! drawn over.

use crate::lru::Lru;
use crate::plan::FramePlan;
use crate::pool::TexturePool;
use editor_core::time::Rate;
use editor_gpu::color::{Conversion, YuvToLinear};
use editor_gpu::device::Gpu;
use editor_gpu::effects::blur::{FlowPair, GatherStep, VectorBlur, VectorSample};
use editor_gpu::effects::flow::{FlowEdges, GapFlow, OpticalFlow};
use editor_gpu::interop::FrameLease;
use editor_gpu::interop::Importer;
use editor_gpu::reduce::Reduce;
use editor_gpu::stage::{ClipStage, StageFrame};
use editor_media::ahead::FrameSource;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The working space's format: every staged picture, flow input and blur output.
pub const PICTURE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// A frame further ahead of the decoder than this is reached by seeking, not by decoding every frame on the way.
pub const SEEK_AHEAD: i64 = 90;

#[derive(Debug)]
pub struct EngineError(pub String);

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EngineError {}

fn err(what: impl std::fmt::Display) -> EngineError {
    EngineError(what.to_string())
}

/// The GPU passes a player uses, made once per device and size.
pub struct Passes<'a> {
    pub gpu: &'a Gpu,
    pub importer: &'a Importer,
    pub to_code: &'a YuvToLinear,
    pub reduce: &'a Reduce,
    /// The clip's stage, `None` when the clip has none (the picture is then the staged frame as it is).
    pub stage: Option<&'a dyn ClipStage>,
    /// The optical flow at the decoded (raw) size, for the interpolation, and at the staged size, for the blur.
    pub flow_raw: &'a OpticalFlow,
    pub flow_staged: &'a OpticalFlow,
    pub blur: &'a VectorBlur,
}

/// How a player is set up.
pub struct PlayerOptions {
    /// The size each decoded frame is staged at (the frame's own size, or a reduction of it).
    pub raw_size: (u32, u32),
    /// The size the clip's stage draws at (the raw size without a stage).
    pub staged_size: (u32, u32),
    /// The file's frame rate, which a decoded frame's time is turned into its index with.
    pub source_rate: Rate,
    /// The file's frame count.
    pub source_frames: i64,
    /// Keep every decoded frame (a measurement that stages them all beforehand).
    pub keep_all: bool,
    /// Whether a frame behind the decoder (or far ahead of it) may be reached by seeking (scrubbing); off while
    /// playing, where that would be a mistake in the frame order.
    pub seekable: bool,
    /// Stage in two passes (full-size conversion, then 0.1.11's reduction) instead of one, for comparisons.
    pub two_pass_staging: bool,
}

/// Work done for the current frame: sources staged, stage draws, gaps between staged frames, gaps between raw frames,
/// interpolations, blur passes.
pub type Counts = [usize; 6];

pub struct Player<'a> {
    passes: Passes<'a>,
    options: PlayerOptions,
    source: FrameSource,
    /// The first source frame the decoder delivers from where it was last sent.
    source_at: i64,
    last_decoded: i64,
    full_temp: Option<wgpu::Texture>,
    raw: BTreeMap<i64, Rc<wgpu::Texture>>,
    staged: Lru<Rc<wgpu::Texture>>,
    gaps: Lru<Rc<GapFlow>>,
    raw_gaps: Lru<Rc<GapFlow>>,
    /// Textures let go of, for the next of their kind.
    pool: TexturePool,
    /// Gaps let go of (at the staged size, at the raw size), whose buffers the next measurement writes again.
    spare_gaps: Vec<GapFlow>,
    spare_raw_gaps: Vec<GapFlow>,
    prepared: HashMap<u64, StageFrame>,
    /// The frame leases of the frames recorded since the last [`Player::leases`] (retire them after the submit).
    leases: Vec<FrameLease>,
    /// Keys inserted into `raw` since the last [`Player::leases`] or [`Player::abandon`].
    unsubmitted_raw: Vec<i64>,
    pub decoded: usize,
    pub decode_time: Duration,
    pub counts: Counts,
    /// How many times the decoder was sent to a new place.
    pub reseeks: usize,
}

fn key(position: f64) -> u64 {
    position.to_bits()
}

/// Textures of one kind waiting in the pool, and gaps of one size kept spare, at most.
const SPARE: usize = 16;

/// Keeps the gaps the player held alone, for their buffers.
fn spare(into: &mut Vec<GapFlow>, gaps: Vec<Rc<GapFlow>>) {
    for gap in gaps {
        if into.len() < SPARE
            && let Ok(gap) = Rc::try_unwrap(gap)
        {
            into.push(gap);
        }
    }
}

pub(crate) fn texture(gpu: &Gpu, (w, h): (u32, u32), usage: wgpu::TextureUsages) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("engine picture"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PICTURE,
        usage,
        view_formats: &[],
    })
}

/// The gather steps of a blend of `count` samples.
pub fn gather_steps(count: usize) -> Vec<GatherStep> {
    if count == 1 {
        return vec![GatherStep::Only];
    }
    (0..count)
        .map(|i| match i {
            0 => GatherStep::First,
            i if i == count - 1 => GatherStep::Last,
            _ => GatherStep::Middle,
        })
        .collect()
}

impl<'a> Player<'a> {
    /// A player reading `source`, which the caller opened two frames before `first_source`.
    pub fn new(
        passes: Passes<'a>,
        options: PlayerOptions,
        source: FrameSource,
        first_source: i64,
    ) -> Self {
        Self {
            passes,
            options,
            source,
            source_at: first_source - 2,
            last_decoded: i64::MIN,
            full_temp: None,
            raw: BTreeMap::new(),
            staged: Lru::new(8),
            gaps: Lru::new(8),
            raw_gaps: Lru::new(4),
            pool: TexturePool::new(SPARE),
            spare_gaps: Vec::new(),
            spare_raw_gaps: Vec::new(),
            prepared: HashMap::new(),
            leases: Vec::new(),
            unsubmitted_raw: Vec::new(),
            decoded: 0,
            decode_time: Duration::ZERO,
            counts: [0; 6],
            reseeks: 0,
        }
    }

    /// Works out the stage's frames at `positions` now (CPU work a playing editor does ahead).
    pub fn prepare_positions(
        &mut self,
        positions: impl IntoIterator<Item = f64>,
    ) -> Result<(), EngineError> {
        let Some(stage) = self.passes.stage else {
            return Ok(());
        };
        for position in positions {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                self.prepared.entry(key(position))
            {
                slot.insert(
                    stage
                        .prepare(position, self.options.raw_size, self.options.staged_size)
                        .map_err(err)?,
                );
            }
        }
        Ok(())
    }

    /// The frame leases of what was recorded since the last call, to retire once submitted.
    pub fn leases(&mut self) -> Vec<FrameLease> {
        self.unsubmitted_raw.clear();
        std::mem::take(&mut self.leases)
    }

    /// Purges unsubmitted cache entries and leases after an aborted render so uninitialized GPU
    /// textures and flows are never reused by later frames.
    pub fn abandon(&mut self) {
        self.leases.clear();
        for k in std::mem::take(&mut self.unsubmitted_raw) {
            if let Some(t) = self.raw.remove(&k) {
                self.pool.give_shared(t);
            }
        }
        for t in self.staged.drain() {
            self.pool.give_shared(t);
        }
        spare(&mut self.spare_gaps, self.gaps.drain());
        spare(&mut self.spare_raw_gaps, self.raw_gaps.drain());
    }

    fn reseek_to(&mut self, from: i64) -> Result<(), EngineError> {
        let rate = self.options.source_rate;
        let target = from.max(0);
        self.source
            .seek(target as f64 * rate.den as f64 / rate.num as f64)
            .map_err(err)?;
        self.last_decoded = i64::MIN;
        self.source_at = target;
        self.unsubmitted_raw.clear();
        for (_, t) in std::mem::take(&mut self.raw) {
            self.pool.give_shared(t);
        }
        self.reseeks += 1;
        Ok(())
    }

    fn reseek(&mut self, index: i64) -> Result<(), EngineError> {
        // from two frames before (a keyframe at or before the file's start for the first two)
        self.reseek_to((index - 2).max(0))
    }

    /// The decoded frame `index`, staged at the raw size, decoding forward to it (or seeking, when allowed).
    pub fn raw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        index: i64,
    ) -> Result<Rc<wgpu::Texture>, EngineError> {
        if let Some(t) = self.raw.get(&index) {
            return Ok(t.clone());
        }
        if index <= self.last_decoded
            && self.raw.range((index + 1)..).next().is_some()
            && let Some((_, prior)) = self.raw.range(..=index).next_back()
        {
            return Ok(prior.clone());
        }
        let reached = self.last_decoded.max(self.source_at);
        if self.options.seekable
            && (index <= self.last_decoded
                || index < self.source_at
                || index - reached > SEEK_AHEAD)
        {
            self.reseek(index)?;
        }
        if index <= self.last_decoded {
            return Err(err(format!(
                "frame {index} was passed without being kept (last decoded {})",
                self.last_decoded
            )));
        }
        let gpu = self.passes.gpu;
        let rate = self.options.source_rate;
        let mut seek_back = (index - self.source_at.max(0)).max(2);
        while self.last_decoded < index {
            let t = Instant::now();
            let Some(frame) = self.source.try_next().map_err(err)? else {
                if index < self.options.source_frames
                    && let Some((_, prior)) = self.raw.range(..=index).next_back()
                {
                    return Ok(prior.clone());
                }
                return Err(err(format!(
                    "the decoder reached the end of the file before frame {index}"
                )));
            };
            self.decode_time += t.elapsed();
            let at = (frame.info.seconds() * rate.num as f64 / rate.den as f64).round() as i64;
            if self.last_decoded == i64::MIN
                && at > index
                && self.options.seekable
                && self.source_at > 0
            {
                drop(frame);
                seek_back = (seek_back * 2).max(30);
                let retry_from = (index - seek_back).max(0);
                self.reseek_to(retry_from)?;
                continue;
            }
            self.last_decoded = at;
            self.decoded += 1;
            if at < index - 3 {
                continue; // decoded only to reach the frames this output frame reads
            }
            let info = frame.info;
            let lease = self
                .passes
                .importer
                .import_surface(&gpu.device, frame.surface, info)
                .map_err(err)?;
            use wgpu::TextureUsages as U;
            let out = self.pool.take(
                gpu,
                self.options.raw_size,
                PICTURE,
                U::TEXTURE_BINDING | U::RENDER_ATTACHMENT | U::STORAGE_BINDING | U::COPY_SRC,
            );
            let conv = Conversion::display_referred(info.format, info.color).map_err(err)?;
            let factor = info.width / self.options.raw_size.0;
            if self.options.raw_size == (info.width, info.height) {
                self.passes
                    .to_code
                    .encode(&gpu.device, encoder, &lease.planes, &conv, &out);
            } else if !self.options.two_pass_staging
                && self
                    .passes
                    .to_code
                    .encode_reduced(&gpu.device, encoder, &lease.planes, &conv, &out, factor)
                    .is_ok()
            {
                // converted and reduced in one pass
            } else {
                let full = self
                    .full_temp
                    .get_or_insert_with(|| {
                        YuvToLinear::output_texture(&gpu.device, &info, U::TEXTURE_BINDING)
                    })
                    .clone();
                self.passes
                    .to_code
                    .encode(&gpu.device, encoder, &lease.planes, &conv, &full);
                self.passes.reduce.encode(&gpu.device, encoder, &full, &out);
            }
            self.leases.push(lease);
            self.counts[0] += 1;
            if let Some(old) = self.raw.insert(at, Rc::new(out)) {
                self.pool.give_shared(old);
            }
            self.unsubmitted_raw.push(at);
        }
        let keep_from = index - 3;
        if !self.options.keep_all {
            let kept = self.raw.split_off(&keep_from);
            for (_, t) in std::mem::replace(&mut self.raw, kept) {
                self.pool.give_shared(t);
            }
        }
        if let Some(t) = self.raw.get(&index) {
            return Ok(t.clone());
        }
        if let Some((_, prior)) = self.raw.range(..=index).next_back() {
            return Ok(prior.clone());
        }
        if self.source_at <= 0
            && let Some((_, earliest)) = self.raw.iter().next()
        {
            return Ok(earliest.clone());
        }
        Err(err(format!("raw frame {index} is not in the file")))
    }

    /// The clip's stage from `picture` (at the source `position`) into `into`; without a stage, a copy.
    fn stage_into(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        picture: &wgpu::Texture,
        position: f64,
        into: &wgpu::Texture,
    ) -> Result<(), EngineError> {
        let Some(stage) = self.passes.stage else {
            encoder.copy_texture_to_texture(
                picture.as_image_copy(),
                into.as_image_copy(),
                picture.size(),
            );
            return Ok(());
        };
        let frame = match self.prepared.entry(key(position)) {
            std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => slot.insert(
                stage
                    .prepare(
                        position,
                        (picture.width(), picture.height()),
                        (into.width(), into.height()),
                    )
                    .map_err(err)?,
            ),
        };
        stage
            .record(&self.passes.gpu.device, encoder, frame, picture, into)
            .map_err(err)?;
        self.counts[1] += 1;
        Ok(())
    }

    /// The staged frame `index` (0.1.11's staged frame: through the clip's stage).
    pub fn staged(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        index: i64,
    ) -> Result<Rc<wgpu::Texture>, EngineError> {
        if let Some(t) = self.staged.get(index) {
            return Ok(t.clone());
        }
        let raw = self.raw(encoder, index)?;
        let out = self.staged_texture();
        self.stage_into(encoder, &raw, index as f64, &out)?;
        let out = Rc::new(out);
        for old in self.staged.put(index, out.clone()) {
            self.pool.give_shared(old);
        }
        Ok(out)
    }

    fn staged_texture(&mut self) -> wgpu::Texture {
        self.pool.take(
            self.passes.gpu,
            self.options.staged_size,
            PICTURE,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
        )
    }

    /// Textures made and taken again so far (the pool's counts).
    pub fn pool_counts(&self) -> (usize, usize) {
        (self.pool.made, self.pool.reused)
    }

    /// The gap from staged frame `first` to `first + 1`, measured at the default detail.
    fn gap(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        first: i64,
    ) -> Result<Rc<GapFlow>, EngineError> {
        if let Some(g) = self.gaps.get(first) {
            return Ok(g.clone());
        }
        let (a, b) = (
            self.staged(encoder, first)?,
            self.staged(encoder, first + 1)?,
        );
        let reuse = self.spare_gaps.pop();
        let g = Rc::new(self.passes.flow_staged.measure_into(
            &self.passes.gpu.device,
            encoder,
            &a,
            &b,
            reuse,
        ));
        self.counts[2] += 1;
        let out = self.gaps.put(first, g.clone());
        spare(&mut self.spare_gaps, out);
        Ok(g)
    }

    /// The gap from raw frame `first` to `first + 1`, for the interpolation.
    fn raw_gap(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        first: i64,
    ) -> Result<Rc<GapFlow>, EngineError> {
        if let Some(g) = self.raw_gaps.get(first) {
            return Ok(g.clone());
        }
        let (a, b) = (self.raw(encoder, first)?, self.raw(encoder, first + 1)?);
        let reuse = self.spare_raw_gaps.pop();
        let g = Rc::new(self.passes.flow_raw.measure_into(
            &self.passes.gpu.device,
            encoder,
            &a,
            &b,
            reuse,
        ));
        self.counts[3] += 1;
        let out = self.raw_gaps.put(first, g.clone());
        spare(&mut self.spare_raw_gaps, out);
        Ok(g)
    }

    fn in_file(&self, i: i64) -> bool {
        i >= 0 && i < self.options.source_frames
    }

    /// One output frame into `output` (a `PICTURE` texture of the staged size), recorded into `encoder`; returns
    /// which path made it.
    pub fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &FramePlan,
        output: &wgpu::Texture,
    ) -> Result<&'static str, EngineError> {
        match plan {
            FramePlan::Frame(i) => {
                let raw = self.raw(encoder, *i)?;
                self.stage_into(encoder, &raw, *i as f64, output)?;
                Ok("staged frame")
            }
            FramePlan::Vector { jobs, phase } => {
                let steps = gather_steps(jobs.len());
                let view = output.create_view(&Default::default());
                for (index, (i, weight, extent)) in jobs.iter().copied().enumerate() {
                    let (picture, before, after) = match phase {
                        Some(t) => {
                            let (a, b) = (self.raw(encoder, i)?, self.raw(encoder, i + 1)?);
                            let raw_gap = self.raw_gap(encoder, i)?;
                            let interpolated = self.pool.take(
                                self.passes.gpu,
                                self.options.raw_size,
                                PICTURE,
                                wgpu::TextureUsages::TEXTURE_BINDING
                                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                                    | wgpu::TextureUsages::COPY_SRC,
                            );
                            self.passes.flow_raw.interpolate(
                                &self.passes.gpu.device,
                                encoder,
                                &a,
                                &b,
                                &raw_gap,
                                *t as f32,
                                &interpolated.create_view(&Default::default()),
                                FlowEdges::Mix,
                            );
                            self.counts[4] += 1;
                            let staged = self.staged_texture();
                            self.stage_into(encoder, &interpolated, i as f64 + t, &staged)?;
                            // read by the stage just recorded: a later command may write it again
                            self.pool.give(interpolated);
                            let gap = self.gap(encoder, i)?;
                            let staged = Rc::new(staged);
                            if *t <= 0.5 {
                                (staged, None, Some(gap))
                            } else {
                                (staged, Some(gap), None)
                            }
                        }
                        None => {
                            let picture = self.staged(encoder, i)?;
                            let before = if self.in_file(i - 1) && self.in_file(i) {
                                Some(self.gap(encoder, i - 1)?)
                            } else {
                                None
                            };
                            let after = if self.in_file(i) && self.in_file(i + 1) {
                                Some(self.gap(encoder, i)?)
                            } else {
                                None
                            };
                            (picture, before, after)
                        }
                    };
                    let sample = VectorSample {
                        picture: &picture,
                        before: before.as_deref().map(FlowPair::from),
                        after: after.as_deref().map(FlowPair::from),
                        extent: extent as f32,
                        weight: weight as f32,
                    };
                    let step = steps[index];
                    let into = matches!(step, GatherStep::Only | GatherStep::Last).then_some(&view);
                    self.passes
                        .blur
                        .pass(&self.passes.gpu.device, encoder, &sample, step, into)
                        .map_err(err)?;
                    self.counts[5] += 1;
                    // an interpolated frame's picture is this pass's alone; a staged frame stays in its cache
                    self.pool.give_shared(picture);
                }
                Ok(if phase.is_some() {
                    "blur of the interpolated, staged frame"
                } else {
                    "blur of staged frames"
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::backend_for;
    use editor_gpu::effects::flow::{FlowDetail, FlowSize};
    use std::path::PathBuf;

    fn make_passes<'a>(
        gpu: &'a Gpu,
        importer: &'a Importer,
        to_code: &'a YuvToLinear,
        reduce: &'a Reduce,
        flow_raw: &'a OpticalFlow,
        flow_staged: &'a OpticalFlow,
        blur: &'a VectorBlur,
    ) -> Passes<'a> {
        Passes {
            gpu,
            importer,
            to_code,
            reduce,
            stage: None,
            flow_raw,
            flow_staged,
            blur,
        }
    }

    #[test]
    fn abandon_purges_unsubmitted_caches_and_leases() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let to_code = YuvToLinear::new(&gpu.device);
        let reduce = Reduce::new(&gpu.device, PICTURE);
        let flow_raw = OpticalFlow::new(
            &gpu.device,
            PICTURE,
            FlowSize {
                width: 256,
                height: 144,
            },
            FlowDetail::Normal,
        );
        let flow_staged = OpticalFlow::new(
            &gpu.device,
            PICTURE,
            FlowSize {
                width: 256,
                height: 144,
            },
            FlowDetail::Normal,
        );
        let blur = VectorBlur::new(
            &gpu.device,
            PICTURE,
            FlowSize {
                width: 256,
                height: 144,
            },
            flow_staged.flow_size,
        );
        let source =
            FrameSource::open(&clip, backend_for(&importer), 0.0, false).expect("open source");
        let mut player = Player::new(
            make_passes(
                &gpu,
                &importer,
                &to_code,
                &reduce,
                &flow_raw,
                &flow_staged,
                &blur,
            ),
            PlayerOptions {
                raw_size: (256, 144),
                staged_size: (256, 144),
                source_rate: Rate::new(30, 1),
                source_frames: 60,
                keep_all: false,
                seekable: false,
                two_pass_staging: false,
            },
            source,
            0,
        );

        let out = texture(
            &gpu,
            (256, 144),
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
        );

        // Submit frame 5 cleanly first.
        let mut enc0 = gpu.device.create_command_encoder(&Default::default());
        player
            .render(&mut enc0, &FramePlan::Frame(5), &out)
            .expect("frame 5");
        gpu.queue.submit([enc0.finish()]);
        for l in player.leases() {
            l.retire(&gpu.queue);
        }
        assert!(player.raw.contains_key(&5));

        // Now start a Vector render whose first job succeeds (populating raw(6..=7), staged, gaps)
        // and whose second job fails (1 <= last_decoded with seekable = false).
        let mut enc1 = gpu.device.create_command_encoder(&Default::default());
        let bad_plan = FramePlan::Vector {
            jobs: vec![(6, 0.5, 1.0), (1, 0.5, 1.0)],
            phase: None,
        };
        assert!(player.render(&mut enc1, &bad_plan, &out).is_err());
        drop(enc1);
        player.abandon();

        // Previously submitted frame 5 remains; unsubmitted raw(6..=7), staged, gaps, and leases are purged.
        assert!(player.raw.contains_key(&5));
        assert!(!player.raw.contains_key(&6));
        assert!(!player.raw.contains_key(&7));
        assert!(player.staged.is_empty());
        assert!(player.gaps.is_empty());
        assert!(player.raw_gaps.is_empty());
        assert!(player.leases().is_empty());
    }

    #[test]
    fn raw_handles_vfr_gaps_and_open_gop_overshoot() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let to_code = YuvToLinear::new(&gpu.device);
        let reduce = Reduce::new(&gpu.device, PICTURE);
        let flow_raw = OpticalFlow::new(
            &gpu.device,
            PICTURE,
            FlowSize {
                width: 256,
                height: 144,
            },
            FlowDetail::Normal,
        );
        let flow_staged = OpticalFlow::new(
            &gpu.device,
            PICTURE,
            FlowSize {
                width: 256,
                height: 144,
            },
            FlowDetail::Normal,
        );
        let blur = VectorBlur::new(
            &gpu.device,
            PICTURE,
            FlowSize {
                width: 256,
                height: 144,
            },
            flow_staged.flow_size,
        );

        // 1. VFR gap: 30fps stream indexed at 60fps puts decoded frames on 0, 2, 4, 6... (odd frames skipped).
        let source_vfr =
            FrameSource::open(&clip, backend_for(&importer), 0.0, false).expect("open vfr");
        let mut player_vfr = Player::new(
            make_passes(
                &gpu,
                &importer,
                &to_code,
                &reduce,
                &flow_raw,
                &flow_staged,
                &blur,
            ),
            PlayerOptions {
                raw_size: (256, 144),
                staged_size: (256, 144),
                source_rate: Rate::new(60, 1),
                source_frames: 120,
                keep_all: false,
                seekable: true,
                two_pass_staging: false,
            },
            source_vfr,
            0,
        );
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(
            player_vfr.raw(&mut enc, 3).is_ok(),
            "VFR gap at 3 should return nearest prior frame 2"
        );
        let reseeks_before = player_vfr.reseeks;
        assert!(
            player_vfr.raw(&mut enc, 3).is_ok(),
            "repeat VFR gap lookup should not reseek"
        );
        assert_eq!(player_vfr.reseeks, reseeks_before);
        gpu.queue.submit([enc.finish()]);
        for l in player_vfr.leases() {
            l.retire(&gpu.queue);
        }

        // 2. Open-GOP overshoot: open decoder at 1.0s (frame 30) while Player thinks source_at = 8 (first_source = 10).
        let source_gop =
            FrameSource::open(&clip, backend_for(&importer), 1.0, false).expect("open gop");
        let mut player_gop = Player::new(
            make_passes(
                &gpu,
                &importer,
                &to_code,
                &reduce,
                &flow_raw,
                &flow_staged,
                &blur,
            ),
            PlayerOptions {
                raw_size: (256, 144),
                staged_size: (256, 144),
                source_rate: Rate::new(30, 1),
                source_frames: 60,
                keep_all: false,
                seekable: true,
                two_pass_staging: false,
            },
            source_gop,
            10,
        );
        let mut enc2 = gpu.device.create_command_encoder(&Default::default());
        assert!(
            player_gop.raw(&mut enc2, 10).is_ok(),
            "open-GOP overshoot should retry further back and decode frame 10"
        );
        assert!(player_gop.reseeks >= 1);
        gpu.queue.submit([enc2.finish()]);
        for l in player_gop.leases() {
            l.retire(&gpu.queue);
        }
    }
}
