use super::RetimedFrame;
use editor_gpu::compositing::Picture;
use editor_gpu::effects::blur::VectorBlur;
use editor_gpu::effects::flow::{FlowDetail, FlowSize, GapFlow, OpticalFlow, flow_size_for};
use editor_gpu::pool::TexturePool;
use editor_gpu::working::WorkingFormat;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

pub(super) const MAX_PASS_ENTRIES: usize = 2;
pub(super) const MAX_GAP_ENTRIES: usize = 8;
pub(super) const MAX_STAGED_ENTRIES: usize = 8;

pub(super) type RetimeKey = (u32, u32, bool);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct GapCacheKey {
    pub(super) media_id: String,
    pub(super) layer_id: String,
    pub(super) gap_first: i64,
    pub(super) size: (u32, u32),
    pub(super) high_detail: bool,
    pub(super) stage_tag: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct StagedCacheKey {
    pub(super) media_id: String,
    pub(super) layer_id: String,
    pub(super) src_idx: i64,
    pub(super) project_size: (u32, u32),
    pub(super) stage_tag: u64,
}

#[derive(Clone)]
pub(super) struct StagedSource {
    pub(super) picture: Rc<Picture>,
    pub(super) texture: Option<Rc<wgpu::Texture>>,
    pub(super) size: (u32, u32),
    pub(super) offline: bool,
    pub(super) staged: bool,
    pub(super) input_color_applied: bool,
    pub(super) signal: Option<crate::color_kit::Signal>,
}

impl StagedSource {
    pub(super) fn tex(&self) -> Option<&wgpu::Texture> {
        self.picture.texture().or(self.texture.as_deref())
    }

    pub(super) fn into_retimed(self) -> RetimedFrame {
        RetimedFrame {
            picture: self.picture,
            size: self.size,
            offline: self.offline,
            staged: self.staged,
            input_color_applied: self.input_color_applied,
            signal: self.signal,
        }
    }
}

pub(super) struct RetimePassEntry {
    pub(super) key: RetimeKey,
    pub(super) flow: Option<OpticalFlow>,
    pub(super) blur: Option<VectorBlur>,
}

#[derive(Default)]
pub(super) struct RetimeState {
    pub(super) passes: Vec<RetimePassEntry>,
    pub(super) gaps: Vec<(GapCacheKey, Rc<GapFlow>)>,
    pub(super) spare_gaps: HashMap<RetimeKey, Vec<GapFlow>>,
    pub(super) staged: Vec<(StagedCacheKey, StagedSource)>,
}

impl RetimeState {
    fn pass_entry_mut(&mut self, size: (u32, u32), high_detail: bool) -> &mut RetimePassEntry {
        let key = (size.0.max(1), size.1.max(1), high_detail);
        if let Some(pos) = self.passes.iter().position(|e| e.key == key) {
            let entry = self.passes.remove(pos);
            self.passes.push(entry);
        } else {
            if self.passes.len() >= MAX_PASS_ENTRIES {
                self.passes.remove(0);
            }
            self.passes.push(RetimePassEntry {
                key,
                flow: None,
                blur: None,
            });
        }
        let last = self.passes.len() - 1;
        &mut self.passes[last]
    }

    pub(super) fn flow_for(
        &mut self,
        device: &wgpu::Device,
        working: WorkingFormat,
        size: (u32, u32),
        high_detail: bool,
    ) -> &OpticalFlow {
        let entry = self.pass_entry_mut(size, high_detail);
        let key = entry.key;
        entry.flow.get_or_insert_with(|| {
            let frame_size = FlowSize {
                width: key.0,
                height: key.1,
            };
            let detail = if key.2 {
                FlowDetail::High
            } else {
                FlowDetail::Normal
            };
            OpticalFlow::new(device, working, frame_size, detail)
        })
    }

    pub(super) fn blur_for(
        &mut self,
        device: &wgpu::Device,
        working: WorkingFormat,
        pool: &TexturePool,
        size: (u32, u32),
        high_detail: bool,
    ) -> &VectorBlur {
        let entry = self.pass_entry_mut(size, high_detail);
        let key = entry.key;
        let flow_size = entry.flow.as_ref().map_or_else(
            || {
                let frame_size = FlowSize {
                    width: key.0,
                    height: key.1,
                };
                let detail = if key.2 {
                    FlowDetail::High
                } else {
                    FlowDetail::Normal
                };
                flow_size_for(frame_size, detail)
            },
            |f| f.flow_size,
        );
        entry.blur.get_or_insert_with(|| {
            VectorBlur::with_pool(
                device,
                working,
                FlowSize {
                    width: key.0,
                    height: key.1,
                },
                flow_size,
                pool.clone(),
            )
        })
    }

    fn recycle_gap(&mut self, evicted_key: &GapCacheKey, evicted_val: Rc<GapFlow>) {
        if let Ok(owned) = Rc::try_unwrap(evicted_val) {
            let k = (
                evicted_key.size.0.max(1),
                evicted_key.size.1.max(1),
                evicted_key.high_detail,
            );
            let bucket = self.spare_gaps.entry(k).or_default();
            if bucket.len() < 2 {
                bucket.push(owned);
            }
        }
    }

    pub(super) fn get_or_measure_gap(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        working: WorkingFormat,
        key: GapCacheKey,
        first: &wgpu::Texture,
        second: &wgpu::Texture,
    ) -> Rc<GapFlow> {
        if let Some(pos) = self.gaps.iter().position(|(k, _)| *k == key) {
            let entry = self.gaps.remove(pos);
            let hit = entry.1.clone();
            self.gaps.push(entry);
            return hit;
        }
        let pass_key = (key.size.0.max(1), key.size.1.max(1), key.high_detail);
        let reuse = self.spare_gaps.get_mut(&pass_key).and_then(Vec::pop);
        let gap = {
            let flow = self.flow_for(device, working, key.size, key.high_detail);
            Rc::new(flow.measure_into(device, encoder, first, second, reuse))
        };
        if self.gaps.len() >= MAX_GAP_ENTRIES {
            let (evicted_key, evicted_val) = self.gaps.remove(0);
            self.recycle_gap(&evicted_key, evicted_val);
        }
        self.gaps.push((key, gap.clone()));
        gap
    }

    pub(super) fn evict_older_than(
        &mut self,
        media_id: &str,
        layer_id: &str,
        stage_tag: u64,
        min_needed: i64,
    ) {
        self.staged.retain(|(k, _)| {
            k.media_id != media_id
                || k.layer_id != layer_id
                || k.stage_tag != stage_tag
                || k.src_idx >= min_needed
        });
        let mut kept_gaps = Vec::with_capacity(self.gaps.len());
        let mut evicted_gaps = Vec::new();
        for (k, v) in self.gaps.drain(..) {
            if k.media_id == media_id
                && k.layer_id == layer_id
                && k.stage_tag == stage_tag
                && k.gap_first + 1 < min_needed
            {
                evicted_gaps.push((k, v));
            } else {
                kept_gaps.push((k, v));
            }
        }
        self.gaps = kept_gaps;
        for (k, v) in evicted_gaps {
            self.recycle_gap(&k, v);
        }
    }

    pub(super) fn evict_export_not_in(
        &mut self,
        media_id: &str,
        layer_id: &str,
        stage_tag: u64,
        next_needed: &BTreeSet<i64>,
    ) {
        self.staged.retain(|(k, _)| {
            k.media_id != media_id
                || k.layer_id != layer_id
                || k.stage_tag != stage_tag
                || next_needed.contains(&k.src_idx)
        });
        let mut kept_gaps = Vec::with_capacity(self.gaps.len());
        let mut evicted_gaps = Vec::new();
        for (k, v) in self.gaps.drain(..) {
            if k.media_id == media_id
                && k.layer_id == layer_id
                && k.stage_tag == stage_tag
                && !(next_needed.contains(&k.gap_first) && next_needed.contains(&(k.gap_first + 1)))
            {
                evicted_gaps.push((k, v));
            } else {
                kept_gaps.push((k, v));
            }
        }
        self.gaps = kept_gaps;
        for (k, v) in evicted_gaps {
            self.recycle_gap(&k, v);
        }
    }

    pub(super) fn get_staged(&mut self, key: &StagedCacheKey) -> Option<StagedSource> {
        let pos = self.staged.iter().position(|(k, _)| k == key)?;
        let entry = self.staged.remove(pos);
        let hit = entry.1.clone();
        self.staged.push(entry);
        Some(hit)
    }

    pub(super) fn insert_staged(&mut self, key: StagedCacheKey, val: StagedSource) {
        if let Some(pos) = self.staged.iter().position(|(k, _)| k == &key) {
            self.staged.remove(pos);
        } else if self.staged.len() >= MAX_STAGED_ENTRIES {
            self.staged.remove(0);
        }
        self.staged.push((key, val));
    }
}
