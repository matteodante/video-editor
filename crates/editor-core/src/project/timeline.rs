use super::{
    ProjectError, refuse,
    types::{
        AdjustmentLayer, Controller, Draw, Layer, MaskLayer, Project, Timeline, Track,
        TrackMatteMode, TransitionDraw,
    },
};
use crate::audio::project_length;
use crate::effects::{Effect, resolve_animated_effects};
use crate::keyframes::ItemKeyframes;
use crate::transitions::{participant_span, progress};
use editor_types::property::PropertyId;
use std::collections::{HashMap, HashSet};

pub(crate) fn validate_timeline(timeline: &Timeline, what: &str) -> Result<(), ProjectError> {
    let tracks = &timeline.tracks;
    let layers = &timeline.layers;
    let masks = &timeline.masks;
    let controllers = &timeline.controllers;
    let adjustments = &timeline.adjustments;
    let audio = &timeline.audio;
    let keyframes = &timeline.keyframes;
    let track_by_id: HashMap<&str, &Track> = tracks.iter().map(|t| (t.id.as_str(), t)).collect();
    let placed = layers
        .iter()
        .map(|l| (&l.id, &l.track_id))
        .chain(masks.iter().map(|m| (&m.id, &m.track_id)))
        .chain(controllers.iter().map(|c| (&c.id, &c.track_id)))
        .chain(adjustments.iter().map(|a| (&a.id, &a.track_id)))
        .chain(audio.iter().map(|a| (&a.id, &a.track_id)));
    let total_placed =
        layers.len() + masks.len() + controllers.len() + adjustments.len() + audio.len();
    let mut seen_item_ids = HashSet::with_capacity(total_placed);
    for (id, track_id) in placed {
        if !seen_item_ids.insert(id.as_str()) {
            return Err(refuse(format!("{what} has duplicate item id `{id}`")));
        }
        if !track_by_id.contains_key(track_id.as_str()) {
            return Err(refuse(format!(
                "the item `{id}` is on a track {what} does not have"
            )));
        }
    }
    if !timeline.audio_buses.is_empty() {
        let mut seen_bus_ids = HashSet::with_capacity(timeline.audio_buses.len());
        for bus in &timeline.audio_buses {
            if !seen_bus_ids.insert(bus.id.as_str()) || track_by_id.contains_key(bus.id.as_str()) {
                return Err(refuse(format!(
                    "{what} has two mixer strips named `{}` (bus and track ids share one namespace)",
                    bus.id
                )));
            }
        }
    }
    if timeline.cameras.len() > 1 {
        let mut seen_cam_ids = HashSet::with_capacity(timeline.cameras.len());
        for cam in &timeline.cameras {
            if !seen_cam_ids.insert(cam.id.as_str()) {
                return Err(refuse(format!(
                    "{what} has two 3D cameras named `{}`",
                    cam.id
                )));
            }
        }
    }
    if timeline.lights.len() > 1 {
        let mut seen_light_ids = HashSet::with_capacity(timeline.lights.len());
        for light in &timeline.lights {
            if !seen_light_ids.insert(light.id.as_str()) {
                return Err(refuse(format!(
                    "{what} has two 3D lights named `{}`",
                    light.id
                )));
            }
        }
    }
    if !timeline.extrusions.is_empty() {
        let layer_ids: HashSet<&str> = layers.iter().map(|l| l.id.as_str()).collect();
        for id in timeline.extrusions.keys() {
            if !layer_ids.contains(id.as_str()) {
                return Err(refuse(format!(
                    "{what} has an orphan 3D extrusion for missing layer `{id}`"
                )));
            }
        }
    }
    if !adjustments.is_empty() || !audio.is_empty() {
        let mut untracked_ids = HashSet::with_capacity(adjustments.len() + audio.len());
        for a in adjustments {
            untracked_ids.insert(a.id.as_str());
        }
        for a in audio {
            untracked_ids.insert(a.id.as_str());
        }
        let parents = layers
            .iter()
            .map(|l| (&l.id, &l.parent))
            .chain(masks.iter().map(|m| (&m.id, &m.parent)))
            .chain(controllers.iter().map(|c| (&c.id, &c.parent)));
        for (child, binding) in parents {
            let Some(parent) = binding.as_ref().and_then(|b| b.parent.as_deref()) else {
                continue;
            };
            if untracked_ids.contains(parent) {
                return Err(refuse(format!(
                    "the item `{child}` {what} has the parent `{parent}`, an item whose transform v2 does not read yet"
                )));
            }
        }
        for (id, k) in keyframes {
            for link in &k.links {
                if link.enabled && untracked_ids.contains(link.source_item.as_str()) {
                    return Err(refuse(format!(
                        "the item `{id}` {what} reads the item `{}` by a link or an expression, an item whose transform v2 does not read yet",
                        link.source_item
                    )));
                }
            }
            for expr in &k.expressions {
                if !expr.enabled {
                    continue;
                }
                for (comp, source) in &expr.references().items {
                    if comp.is_none() && untracked_ids.contains(source.as_str()) {
                        return Err(refuse(format!(
                            "the item `{id}` {what} reads the item `{source}` by a link or an expression, an item whose transform v2 does not read yet"
                        )));
                    }
                }
            }
        }
    }
    for layer in layers {
        if let super::types::Content::Video {
            clip,
            embedded_audio,
            ..
        } = &layer.content
            && let Some(curve) = &clip.timing.speed_curve
        {
            let non_constant = curve.keys.len() > 1
                || (curve.keys[0].speed - clip.timing.speed.unwrap_or(1.0)).abs() > 1e-6;
            if non_constant {
                let track = track_by_id.get(layer.track_id.as_str()).copied();
                let track_vol = track.map_or(0.0, |t| t.volume);
                let track_muted = track.is_some_and(|t| t.muted);
                let has_vol_kf = keyframes
                    .get(&layer.id)
                    .is_some_and(|k| !k.lane(&PropertyId::Volume).is_empty());
                let is_muted = track_muted
                    || embedded_audio.muted
                    || (!has_vol_kf && embedded_audio.volume + track_vol <= -59.9);
                if !is_muted {
                    return Err(refuse(format!(
                        "the video item `{}` {what} has `speedCurve` with unmuted audio, which v2 does not mix yet",
                        layer.id
                    )));
                }
            }
        }
    }
    for marker in &timeline.markers {
        if marker.id.is_empty() {
            return Err(refuse(format!("{what} has a marker with an empty id")));
        }
        if marker.frame < 0 {
            return Err(refuse(format!(
                "{what} has marker `{}` with a negative frame ({})",
                marker.id, marker.frame
            )));
        }
    }
    Ok(())
}

impl Project {
    pub fn keyframes(&self, id: &str) -> Option<&ItemKeyframes> {
        self.timeline.keyframes(id)
    }

    pub fn masks_over(&self, layer: &Layer, frame: i64) -> Vec<&MaskLayer> {
        self.timeline.masks_over(layer, frame)
    }

    pub fn layers_at(&self, frame: i64) -> Vec<&Layer> {
        self.timeline.layers_at(frame)
    }

    pub fn layers(&self) -> &[Layer] {
        self.timeline.layers()
    }

    pub fn length_in_frames(&self) -> i64 {
        project_length(self.timeline.last_end, self.fps).unwrap_or(self.timeline.last_end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Material3dIneligible {
    GltfModel,
    Null,
    Extruded,
    Not3d,
}

impl Timeline {
    pub(crate) fn layer_material_3d_ineligible(
        &self,
        layer: &Layer,
    ) -> Option<Material3dIneligible> {
        if matches!(layer.content, super::types::Content::GltfModel(_)) {
            Some(Material3dIneligible::GltfModel)
        } else if matches!(layer.content, super::types::Content::Null) {
            Some(Material3dIneligible::Null)
        } else if self.extrusions.contains_key(&layer.id) {
            Some(Material3dIneligible::Extruded)
        } else if !layer.transform_3d.is_3d {
            Some(Material3dIneligible::Not3d)
        } else {
            None
        }
    }

    pub fn keyframes(&self, id: &str) -> Option<&ItemKeyframes> {
        self.keyframes.get(id).filter(|k| crate::graph::animates(k))
    }

    pub fn layer(&self, id: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn mask(&self, id: &str) -> Option<&MaskLayer> {
        self.masks.iter().find(|m| m.id == id)
    }

    pub fn controller(&self, id: &str) -> Option<&Controller> {
        self.controllers.iter().find(|c| c.id == id)
    }

    pub fn masks_over_track(&self, track_id: &str, frame: i64) -> Vec<&MaskLayer> {
        let track = |id: &str| self.tracks.iter().find(|t| t.id == id);
        let order = |id: &str| track(id).map_or(0.0, |t| t.order);
        let visible = |id: &str| track(id).is_none_or(|t| t.visible);
        let below = order(track_id);
        let mut masks: Vec<&MaskLayer> = self
            .masks
            .iter()
            .filter(|m| {
                m.enabled
                    && visible(&m.track_id)
                    && order(&m.track_id) < below
                    && frame >= m.from
                    && frame < m.from + m.duration_in_frames
            })
            .collect();
        masks.sort_by(|a, b| order(&a.track_id).total_cmp(&order(&b.track_id)));
        masks
    }

    pub fn masks_over(&self, layer: &Layer, frame: i64) -> Vec<&MaskLayer> {
        self.masks_over_track(&layer.track_id, frame)
    }

    pub fn layers_at(&self, frame: i64) -> Vec<&Layer> {
        let mut tracks: Vec<&Track> = self.tracks.iter().filter(|t| t.visible).collect();
        tracks.sort_by(|a, b| b.order.total_cmp(&a.order));
        tracks
            .into_iter()
            .flat_map(|t| {
                self.layers.iter().filter(move |l| {
                    l.enabled
                        && l.track_id == t.id
                        && frame >= l.from
                        && frame < l.from + l.duration_in_frames
                })
            })
            .collect()
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn cameras(&self) -> &[super::types::Camera3D] {
        &self.cameras
    }

    pub fn camera(&self, id: &str) -> Option<&super::types::Camera3D> {
        self.cameras.iter().find(|c| c.id == id)
    }

    pub fn lights(&self) -> &[super::types::Light3D] {
        &self.lights
    }

    pub fn light(&self, id: &str) -> Option<&super::types::Light3D> {
        self.lights.iter().find(|l| l.id == id)
    }

    pub fn extrusion(&self, item_id: &str) -> Option<&super::types::ExtrusionSettings> {
        self.extrusions.get(item_id)
    }

    pub fn extrusions(
        &self,
    ) -> &std::collections::BTreeMap<String, super::types::ExtrusionSettings> {
        &self.extrusions
    }

    /// Sets or clears a layer's 3D extrusion, returning the prior value for undo. Refuses to insert
    /// an orphan entry if `item_id` is not present in `self.layers`.
    pub(crate) fn set_extrusion(
        &mut self,
        item_id: String,
        ext: Option<super::types::ExtrusionSettings>,
    ) -> Option<super::types::ExtrusionSettings> {
        match ext {
            Some(settings) if self.layers.iter().any(|l| l.id == item_id) => {
                self.extrusions.insert(item_id, settings)
            }
            _ => self.extrusions.remove(&item_id),
        }
    }

    /// Copies `source_id`'s extrusion onto `new_id` when `source_id` is extruded and `new_id` is a
    /// live layer. Returns the undo record `(new_id, prior)` if the map changed.
    pub(crate) fn copy_extrusion(
        &mut self,
        source_id: &str,
        new_id: &str,
    ) -> Option<(String, Option<super::types::ExtrusionSettings>)> {
        let ext = self.extrusions.get(source_id).copied()?;
        if !self.layers.iter().any(|l| l.id == new_id) {
            return None;
        }
        let prev = self.extrusions.insert(new_id.to_owned(), ext);
        Some((new_id.to_owned(), prev))
    }

    /// Removes and returns any extrusion attached to `item_id`.
    pub(crate) fn remove_extrusion(
        &mut self,
        item_id: &str,
    ) -> Option<super::types::ExtrusionSettings> {
        self.extrusions.remove(item_id)
    }

    /// Restores a single extrusion slot during undo/redo.
    pub(crate) fn restore_extrusion(
        &mut self,
        item_id: String,
        ext: Option<super::types::ExtrusionSettings>,
    ) {
        match ext {
            Some(settings) => {
                self.extrusions.insert(item_id, settings);
            }
            None => {
                self.extrusions.remove(&item_id);
            }
        }
    }

    /// Replays a recorded extrusion change log in reverse order during undo.
    pub(crate) fn restore_extrusions(
        &mut self,
        log: &[(String, Option<super::types::ExtrusionSettings>)],
    ) {
        for (id, prev) in log.iter().rev() {
            self.restore_extrusion(id.clone(), *prev);
        }
    }

    /// Single synchronization entry point keeping `self.extrusions` aligned with `self.layers`
    /// after any split, copy, duplicate, rename, or removal. Snapshots source extrusions before
    /// pruning so edits that both split and remove an anchor preserve the extrusion on surviving
    /// split pieces. Returns an exact undo log for [`Self::restore_extrusions`].
    pub(crate) fn sync_extrusions_for_layer_changes(
        &mut self,
        cloned_from: &[(String, String)],
        removed_ids: &[String],
    ) -> Vec<(String, Option<super::types::ExtrusionSettings>)> {
        if self.extrusions.is_empty() {
            return Vec::new();
        }
        let layer_ids: HashSet<&str> = self.layers.iter().map(|l| l.id.as_str()).collect();
        let mut resolved: std::collections::HashMap<&str, super::types::ExtrusionSettings> =
            std::collections::HashMap::new();
        let mut pending_copies: Vec<(String, super::types::ExtrusionSettings)> = Vec::new();
        for (src, dst) in cloned_from {
            if let Some(&ext) = resolved
                .get(src.as_str())
                .or_else(|| self.extrusions.get(src))
            {
                resolved.insert(dst.as_str(), ext);
                if layer_ids.contains(dst.as_str()) {
                    pending_copies.push((dst.clone(), ext));
                }
            }
        }

        let mut undo = Vec::new();
        for (dst, ext) in pending_copies {
            let prev = self.extrusions.insert(dst.clone(), ext);
            undo.push((dst, prev));
        }
        for id in removed_ids {
            if !layer_ids.contains(id.as_str())
                && let Some(old) = self.extrusions.remove(id)
            {
                undo.push((id.clone(), Some(old)));
            }
        }
        let orphans: Vec<String> = self
            .extrusions
            .keys()
            .filter(|id| !layer_ids.contains(id.as_str()))
            .cloned()
            .collect();
        for id in orphans {
            if let Some(old) = self.extrusions.remove(&id) {
                undo.push((id, Some(old)));
            }
        }
        undo
    }

    /// Drops any extrusion entries whose layer id is no longer present in `self.layers`.
    pub(crate) fn prune_orphan_extrusions(
        &mut self,
    ) -> Vec<(String, super::types::ExtrusionSettings)> {
        if self.extrusions.is_empty() {
            return Vec::new();
        }
        let layer_ids: HashSet<&str> = self.layers.iter().map(|l| l.id.as_str()).collect();
        let orphans: Vec<String> = self
            .extrusions
            .keys()
            .filter(|id| !layer_ids.contains(id.as_str()))
            .cloned()
            .collect();
        let mut dropped = Vec::with_capacity(orphans.len());
        for id in orphans {
            if let Some(ext) = self.extrusions.remove(&id) {
                dropped.push((id, ext));
            }
        }
        dropped
    }

    pub fn scene_3d(&self) -> &super::types::Scene3dSettings {
        &self.scene_3d
    }

    pub fn markers(&self) -> &[super::types::TimelineMarker] {
        &self.markers
    }

    /// Returns whether any scoped entity (track, layer, mask, controller, adjustment, audio clip,
    /// transition, 3D camera, 3D light, or marker) in this timeline has the given `id`.
    pub fn contains_id(&self, id: &str) -> bool {
        self.tracks.iter().any(|t| t.id == id)
            || self.layers.iter().any(|l| l.id == id)
            || self.masks.iter().any(|m| m.id == id)
            || self.controllers.iter().any(|c| c.id == id)
            || self.adjustments.iter().any(|a| a.id == id)
            || self.audio.iter().any(|a| a.id == id)
            || self.transitions.iter().any(|t| t.id == id)
            || self.cameras.iter().any(|c| c.id == id)
            || self.lights.iter().any(|l| l.id == id)
            || self.markers.iter().any(|m| m.id == id)
    }

    pub fn track_visible(&self, track_id: &str) -> bool {
        self.tracks
            .iter()
            .find(|t| t.id == track_id)
            .is_none_or(|t| t.visible)
    }

    /// All enabled 3D lights covering `frame` whose owning track (if named) is visible.
    pub fn active_lights(&self, frame: i64) -> Vec<&super::types::Light3D> {
        self.lights
            .iter()
            .filter(|l| l.covers(frame) && self.track_visible(&l.track_id))
            .collect()
    }

    /// All enabled 3D cameras covering `frame` whose owning track (if named) is visible.
    pub fn active_cameras(&self, frame: i64) -> impl Iterator<Item = &super::types::Camera3D> {
        self.cameras
            .iter()
            .filter(move |c| c.covers(frame) && self.track_visible(&c.track_id))
    }

    /// Topmost enabled 3D camera active at `frame` (lowest track `order`, then declaration order).
    pub fn active_camera(&self, frame: i64) -> Option<&super::types::Camera3D> {
        let track_order = |track_id: &str| {
            self.tracks
                .iter()
                .find(|t| t.id == track_id)
                .map_or(f64::INFINITY, |t| t.order)
        };
        self.active_cameras(frame)
            .min_by(|a, b| track_order(&a.track_id).total_cmp(&track_order(&b.track_id)))
    }

    pub fn adjustments(&self) -> &[AdjustmentLayer] {
        &self.adjustments
    }

    pub fn referenced_media_ids(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        for layer in &self.layers {
            match &layer.content {
                super::Content::Image { media_id, .. }
                | super::Content::Lottie { media_id, .. }
                | super::Content::Video { media_id, .. } => ids.push(media_id.as_str()),
                super::Content::GltfModel(model) => ids.push(model.media_id.as_str()),
                _ => {}
            }
        }
        for audio in &self.audio {
            ids.push(audio.media_id.as_str());
        }
        if let Some(sky_media) = self
            .scene_3d
            .sky
            .as_ref()
            .and_then(|s| s.media_id.as_deref())
        {
            ids.push(sky_media);
        }
        ids
    }

    pub fn track_order(&self, id: &str) -> f64 {
        self.tracks
            .iter()
            .find(|t| t.id == id)
            .map_or(0.0, |t| t.order)
    }

    pub fn effects_for(&self, layer: &Layer, frame: i64) -> Vec<Effect> {
        if let Some(live) = &layer.live_effects {
            live.clone()
        } else {
            resolve_animated_effects(
                &layer.effects,
                self.keyframes(&layer.id),
                (frame - layer.from) as f64,
            )
        }
    }

    pub fn adjustment_effects(&self, adjustment: &AdjustmentLayer, frame: i64) -> Vec<Effect> {
        if let Some(live) = &adjustment.live_effects {
            live.clone()
        } else {
            resolve_animated_effects(
                &adjustment.effects,
                self.keyframes(&adjustment.id),
                (frame - adjustment.from) as f64,
            )
        }
    }

    /// The layer `layer` shows through, and what it reads from it: its track matte, when that names another layer of
    /// this timeline (hidden tracks included).
    pub fn track_matte_of(&self, layer: &Layer) -> Option<(&Layer, TrackMatteMode)> {
        let matte = layer.track_matte.as_ref()?;
        if matte.layer_id == layer.id {
            return None;
        }
        self.layer(&matte.layer_id).map(|l| (l, matte.mode))
    }

    /// The layers another layer of this timeline shows through: they are not drawn themselves.
    pub fn track_matte_ids(&self) -> HashSet<&str> {
        if !self.layers.iter().any(|l| l.track_matte.is_some()) {
            return HashSet::new();
        }
        let layer_ids: HashSet<&str> = self.layers.iter().map(|l| l.id.as_str()).collect();
        self.layers
            .iter()
            .filter_map(|l| {
                let matte = l.track_matte.as_ref()?;
                (matte.layer_id != l.id && layer_ids.contains(matte.layer_id.as_str()))
                    .then_some(matte.layer_id.as_str())
            })
            .collect()
    }

    pub fn draws_at(&self, frame: i64) -> Vec<Draw<'_>> {
        self.draws_at_mode(frame, false)
    }

    pub fn draws_for_export(&self, frame: i64) -> Vec<Draw<'_>> {
        self.draws_at_mode(frame, true)
    }

    fn draws_at_mode(&self, frame: i64, omit_guide_layers: bool) -> Vec<Draw<'_>> {
        let mut tracks: Vec<&Track> = self.tracks.iter().filter(|t| t.visible).collect();
        if tracks.is_empty() {
            return Vec::new();
        }
        tracks.sort_by(|a, b| b.order.total_cmp(&a.order));
        let track_idx_map: Option<HashMap<&str, usize>> = (tracks.len() > 16).then(|| {
            tracks
                .iter()
                .enumerate()
                .map(|(idx, t)| (t.id.as_str(), idx))
                .collect()
        });
        let find_track_bucket = |track_id: &str| -> Option<usize> {
            if let Some(map) = &track_idx_map {
                map.get(track_id).copied()
            } else {
                tracks.iter().position(|t| t.id == track_id)
            }
        };

        let f = frame as f64;
        let candidate_windows: Vec<&crate::transitions::Window> = self
            .windows
            .iter()
            .filter(|w| f >= w.start_frame && f < w.end_frame)
            .collect();

        struct ResolvedActiveTransition<'a> {
            window: &'a crate::transitions::Window,
            transition: &'a crate::transitions::Transition,
            track_order: f64,
            left: &'a Layer,
            right: &'a Layer,
        }

        let mut active_transitions: Vec<ResolvedActiveTransition<'_>> = Vec::new();
        let mut taken: Vec<&str> = Vec::new();
        if !candidate_windows.is_empty() {
            let mut needed_ids: Vec<&str> = Vec::with_capacity(candidate_windows.len() * 2);
            for w in &candidate_windows {
                let t = &self.transitions[w.transition];
                needed_ids.push(t.left_clip_id.as_str());
                needed_ids.push(t.right_clip_id.as_str());
            }
            let mut resolved_clips: HashMap<&str, &Layer> =
                HashMap::with_capacity(needed_ids.len());
            for l in &self.layers {
                if needed_ids.contains(&l.id.as_str()) {
                    resolved_clips.entry(l.id.as_str()).or_insert(l);
                    if resolved_clips.len() == needed_ids.len() {
                        break;
                    }
                }
            }
            let usable = |id: &str| -> Option<&Layer> {
                resolved_clips
                    .get(id)
                    .copied()
                    .filter(|l| l.enabled && !(omit_guide_layers && l.is_guide))
            };
            let order_of = |track_id: &str| {
                self.tracks
                    .iter()
                    .find(|t| t.id == track_id)
                    .map_or(0.0, |t| t.order)
            };
            for w in candidate_windows {
                let t = &self.transitions[w.transition];
                if let (Some(left), Some(right)) =
                    (usable(&t.left_clip_id), usable(&t.right_clip_id))
                {
                    taken.push(left.id.as_str());
                    taken.push(right.id.as_str());
                    active_transitions.push(ResolvedActiveTransition {
                        window: w,
                        transition: t,
                        track_order: order_of(&t.track_id),
                        left,
                        right,
                    });
                }
            }
        }
        let taken_set: Option<HashSet<&str>> =
            (taken.len() > 8).then(|| taken.iter().copied().collect());
        let is_taken = |id: &str| -> bool {
            if let Some(set) = &taken_set {
                set.contains(id)
            } else {
                taken.contains(&id)
            }
        };

        let mattes = self.track_matte_ids();
        let mut layer_buckets: Vec<Vec<&Layer>> = vec![Vec::new(); tracks.len()];
        for l in &self.layers {
            if !l.enabled
                || (omit_guide_layers && l.is_guide)
                || frame < l.from
                || frame >= l.from + l.duration_in_frames
            {
                continue;
            }
            if !mattes.is_empty() && mattes.contains(l.id.as_str()) {
                continue;
            }
            if !taken.is_empty() && is_taken(l.id.as_str()) {
                continue;
            }
            if let Some(bucket_idx) = find_track_bucket(l.track_id.as_str()) {
                layer_buckets[bucket_idx].push(l);
            }
        }

        let adj_buckets: Vec<Vec<&AdjustmentLayer>> = if self.adjustments.is_empty() {
            Vec::new()
        } else {
            let mut buckets = vec![Vec::new(); tracks.len()];
            for a in &self.adjustments {
                if !a.enabled || frame < a.from || frame >= a.from + a.duration_in_frames {
                    continue;
                }
                if let Some(bucket_idx) = find_track_bucket(a.track_id.as_str()) {
                    buckets[bucket_idx].push(a);
                }
            }
            buckets
        };

        let mut draws = Vec::new();
        for (t_idx, track) in tracks.iter().enumerate() {
            draws.extend(layer_buckets[t_idx].iter().copied().map(Draw::Layer));
            if !active_transitions.is_empty() {
                for act in &active_transitions {
                    if act.track_order != track.order {
                        continue;
                    }
                    let (ls_from, ls_dur) = participant_span(
                        (act.left.from as f64, act.left.duration_in_frames as f64),
                        act.window,
                    );
                    let (rs_from, rs_dur) = participant_span(
                        (act.right.from as f64, act.right.duration_in_frames as f64),
                        act.window,
                    );
                    draws.push(Draw::Transition(Box::new(TransitionDraw {
                        transition: act.transition,
                        window: act.window,
                        left: act.left.clone(),
                        right: act.right.clone(),
                        left_span: (ls_from as i64, ls_dur as i64),
                        right_span: (rs_from as i64, rs_dur as i64),
                        progress: progress(
                            f - act.window.start_frame,
                            act.window.duration_in_frames,
                            act.transition.timing,
                        ),
                    })));
                }
            }
            if !adj_buckets.is_empty() {
                draws.extend(adj_buckets[t_idx].iter().copied().map(Draw::Adjustment));
            }
        }
        draws
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::types::ExtrusionSettings;

    #[test]
    fn validate_timeline_rejects_orphan_extrusion() {
        let mut tl = Timeline::default();
        tl.extrusions
            .insert("ghost-layer".into(), ExtrusionSettings::default());
        let err = validate_timeline(&tl, "the timeline")
            .expect_err("orphan extrusion must fail validate_timeline");
        assert!(
            err.0.contains("orphan 3D extrusion") && err.0.contains("ghost-layer"),
            "unexpected error: {}",
            err.0
        );
        let dropped = tl.prune_orphan_extrusions();
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].0, "ghost-layer");
        validate_timeline(&tl, "the timeline").expect("clean timeline validates");
    }
}
