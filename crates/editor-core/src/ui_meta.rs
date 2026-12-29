use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::project::{Content, Project, Timeline};

pub type ScopedId = (Option<String>, String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvelopeTimestamp {
    Int(i64),
    Text(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectEnvelopeMeta {
    pub id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub created_at: Option<EnvelopeTimestamp>,
    pub updated_at: Option<EnvelopeTimestamp>,
    pub duration: Option<f64>,
    pub thumbnail_id: Option<String>,
}

impl ProjectEnvelopeMeta {
    pub fn is_empty(&self) -> bool {
        self.id.is_none()
            && self.name.is_none()
            && self.description.is_none()
            && self.created_at.is_none()
            && self.updated_at.is_none()
            && self.duration.is_none()
            && self.thumbnail_id.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackDisplayMeta {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub height: Option<f64>,
    pub color: Option<String>,
    pub is_group: Option<bool>,
    pub is_collapsed: Option<bool>,
    pub parent_track_id: Option<String>,
}

impl TrackDisplayMeta {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.kind.is_none()
            && self.height.is_none()
            && self.color.is_none()
            && self.is_group.is_none()
            && self.is_collapsed.is_none()
            && self.parent_track_id.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemDisplayMeta {
    pub label: Option<String>,
    pub source_duration: Option<f64>,
    pub transcript_captions_json: Option<String>,
}

impl ItemDisplayMeta {
    pub fn is_empty(&self) -> bool {
        self.label.is_none()
            && self.source_duration.is_none()
            && self.transcript_captions_json.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimelineInOutMeta {
    pub in_point: Option<i64>,
    pub out_point: Option<i64>,
    pub auto_mark: Option<String>,
}

impl TimelineInOutMeta {
    pub fn is_empty(&self) -> bool {
        self.in_point.is_none() && self.out_point.is_none() && self.auto_mark.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompositionDisplayMeta {
    pub name: Option<String>,
    pub editor_kind: Option<String>,
    pub in_out: TimelineInOutMeta,
}

impl CompositionDisplayMeta {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.editor_kind.is_none() && self.in_out.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompositionUiMetaSnapshot {
    pub composition: Option<CompositionDisplayMeta>,
    pub tracks: Vec<(String, TrackDisplayMeta)>,
    pub items: Vec<(String, ItemDisplayMeta)>,
    pub separated_vector_properties: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionUiMeta {
    pub envelope: ProjectEnvelopeMeta,
    pub root_in_out: TimelineInOutMeta,
    pub tracks: BTreeMap<ScopedId, TrackDisplayMeta>,
    pub items: BTreeMap<ScopedId, ItemDisplayMeta>,
    pub compositions: BTreeMap<String, CompositionDisplayMeta>,
    pub separated_vector_properties: BTreeMap<ScopedId, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiMetaDiff {
    pub envelope: Option<ProjectEnvelopeMeta>,
    pub root_in_out: Option<TimelineInOutMeta>,
    pub tracks: Vec<(ScopedId, Option<TrackDisplayMeta>)>,
    pub items: Vec<(ScopedId, Option<ItemDisplayMeta>)>,
    pub compositions: Vec<(String, Option<CompositionDisplayMeta>)>,
    pub separated_vector_properties: Vec<(ScopedId, Option<Vec<String>>)>,
}

impl UiMetaDiff {
    pub fn is_empty(&self) -> bool {
        self.envelope.is_none()
            && self.root_in_out.is_none()
            && self.tracks.is_empty()
            && self.items.is_empty()
            && self.compositions.is_empty()
            && self.separated_vector_properties.is_empty()
    }
}

impl SessionUiMeta {
    pub fn is_empty(&self) -> bool {
        self.envelope.is_empty()
            && self.root_in_out.is_empty()
            && self.tracks.is_empty()
            && self.items.is_empty()
            && self.compositions.is_empty()
            && self.separated_vector_properties.is_empty()
    }

    pub fn set_in_out(
        &mut self,
        comp_id: Option<&str>,
        in_point: Option<i64>,
        out_point: Option<i64>,
        auto_mark: Option<String>,
    ) {
        let next = TimelineInOutMeta {
            in_point,
            out_point,
            auto_mark,
        };
        match comp_id {
            None => self.root_in_out = next,
            Some(cid) => {
                let entry = self.compositions.entry(cid.to_owned()).or_default();
                entry.in_out = next;
                if entry.is_empty() {
                    self.compositions.remove(cid);
                }
            }
        }
    }

    pub fn set_separated_vector_properties(
        &mut self,
        comp_id: Option<&str>,
        item_id: &str,
        props: Vec<String>,
    ) {
        let key = (comp_id.map(str::to_owned), item_id.to_owned());
        let mut deduped = Vec::new();
        for p in props {
            if !p.is_empty() && !deduped.contains(&p) {
                deduped.push(p);
            }
        }
        if deduped.is_empty() {
            self.separated_vector_properties.remove(&key);
        } else {
            self.separated_vector_properties.insert(key, deduped);
        }
    }

    pub fn clear_separated_vector_property(
        &mut self,
        comp_id: Option<&str>,
        item_id: &str,
        prop: &str,
    ) {
        let key = (comp_id.map(str::to_owned), item_id.to_owned());
        if let Some(list) = self.separated_vector_properties.get_mut(&key) {
            list.retain(|p| p != prop);
            if list.is_empty() {
                self.separated_vector_properties.remove(&key);
            }
        }
    }

    pub fn clone_for_split(&mut self, comp_id: Option<&str>, source_id: &str, new_id: &str) {
        self.clone_item_meta(comp_id, source_id, new_id, false);
    }

    pub fn clone_for_duplicate(&mut self, comp_id: Option<&str>, source_id: &str, new_id: &str) {
        self.clone_item_meta(comp_id, source_id, new_id, true);
    }

    fn clone_item_meta(
        &mut self,
        comp_id: Option<&str>,
        source_id: &str,
        new_id: &str,
        keep_captions: bool,
    ) {
        if source_id == new_id {
            return;
        }
        let scope = comp_id.map(str::to_owned);
        let src_key = (scope.clone(), source_id.to_owned());
        let dst_key = (scope, new_id.to_owned());
        if let Some(src_meta) = self.items.get(&src_key) {
            let cloned = ItemDisplayMeta {
                label: src_meta.label.clone(),
                source_duration: src_meta.source_duration,
                transcript_captions_json: keep_captions
                    .then(|| src_meta.transcript_captions_json.clone())
                    .flatten(),
            };
            if !cloned.is_empty() {
                self.items.insert(dst_key.clone(), cloned);
            }
        }
        if let Some(sep) = self.separated_vector_properties.get(&src_key).cloned() {
            self.separated_vector_properties.insert(dst_key, sep);
        }
    }

    pub fn inherit_by_origin(&mut self, comp_id: Option<&str>, project: &Project) {
        let Some(tl) = timeline_ref(project, comp_id) else {
            return;
        };
        let scope = comp_id.map(str::to_owned);
        let mut by_origin_meta: BTreeMap<&str, ItemDisplayMeta> = BTreeMap::new();
        let mut by_origin_sep: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (id, origin) in timeline_item_origins(tl) {
            let key = (scope.clone(), id.to_owned());
            if let Some(meta) = self.items.get(&key) {
                let carried = ItemDisplayMeta {
                    label: meta.label.clone(),
                    source_duration: meta.source_duration,
                    transcript_captions_json: None,
                };
                if !carried.is_empty() {
                    by_origin_meta.entry(id).or_insert_with(|| carried.clone());
                    if let Some(orig) = origin {
                        by_origin_meta.entry(orig).or_insert(carried);
                    }
                }
            }
            if let Some(sep) = self.separated_vector_properties.get(&key) {
                by_origin_sep.entry(id).or_insert_with(|| sep.clone());
                if let Some(orig) = origin {
                    by_origin_sep.entry(orig).or_insert_with(|| sep.clone());
                }
            }
        }
        for (id, origin) in timeline_item_origins(tl) {
            let Some(orig) = origin else { continue };
            let key = (scope.clone(), id.to_owned());
            if !self.items.contains_key(&key)
                && let Some(meta) = by_origin_meta.get(orig)
            {
                self.items.insert(key.clone(), meta.clone());
            }
            if !self.separated_vector_properties.contains_key(&key)
                && let Some(sep) = by_origin_sep.get(orig)
            {
                self.separated_vector_properties.insert(key, sep.clone());
            }
        }
    }

    pub fn prune_missing(&mut self, project: &Project) {
        self.compositions
            .retain(|cid, meta| project.compositions.contains_key(cid) && !meta.is_empty());
        if self.tracks.is_empty()
            && self.items.is_empty()
            && self.separated_vector_properties.is_empty()
        {
            return;
        }
        let mut index = ProjectIdIndex::new(project);
        self.tracks.retain(|(comp_id, track_id), meta| {
            !meta.is_empty() && index.has_track(comp_id.as_deref(), track_id)
        });
        self.items.retain(|(comp_id, item_id), meta| {
            !meta.is_empty() && index.has_item(comp_id.as_deref(), item_id)
        });
        self.separated_vector_properties
            .retain(|(comp_id, item_id), props| {
                !props.is_empty() && index.has_item(comp_id.as_deref(), item_id)
            });
    }

    pub fn diff_to_revert(&self, before: &SessionUiMeta) -> Option<Box<UiMetaDiff>> {
        let mut diff = UiMetaDiff::default();
        if self.envelope != before.envelope {
            diff.envelope = Some(before.envelope.clone());
        }
        if self.root_in_out != before.root_in_out {
            diff.root_in_out = Some(before.root_in_out.clone());
        }
        diff_map(&self.tracks, &before.tracks, &mut diff.tracks);
        diff_map(&self.items, &before.items, &mut diff.items);
        diff_map(
            &self.compositions,
            &before.compositions,
            &mut diff.compositions,
        );
        diff_map(
            &self.separated_vector_properties,
            &before.separated_vector_properties,
            &mut diff.separated_vector_properties,
        );
        if diff.is_empty() {
            None
        } else {
            Some(Box::new(diff))
        }
    }

    pub fn apply_diff(&mut self, diff: &UiMetaDiff) {
        if let Some(env) = &diff.envelope {
            self.envelope = env.clone();
        }
        if let Some(in_out) = &diff.root_in_out {
            self.root_in_out = in_out.clone();
        }
        apply_map_diff(&mut self.tracks, &diff.tracks);
        apply_map_diff(&mut self.items, &diff.items);
        apply_map_diff(&mut self.compositions, &diff.compositions);
        apply_map_diff(
            &mut self.separated_vector_properties,
            &diff.separated_vector_properties,
        );
    }

    pub fn snapshot_composition(&self, comp_id: &str) -> CompositionUiMetaSnapshot {
        let scope = Some(comp_id);
        CompositionUiMetaSnapshot {
            composition: self.compositions.get(comp_id).cloned(),
            tracks: self
                .tracks
                .iter()
                .filter(|((cid, _), _)| cid.as_deref() == scope)
                .map(|((_, tid), meta)| (tid.clone(), meta.clone()))
                .collect(),
            items: self
                .items
                .iter()
                .filter(|((cid, _), _)| cid.as_deref() == scope)
                .map(|((_, iid), meta)| (iid.clone(), meta.clone()))
                .collect(),
            separated_vector_properties: self
                .separated_vector_properties
                .iter()
                .filter(|((cid, _), _)| cid.as_deref() == scope)
                .map(|((_, iid), props)| (iid.clone(), props.clone()))
                .collect(),
        }
    }

    pub fn restore_composition(&mut self, comp_id: &str, snap: &CompositionUiMetaSnapshot) {
        let scope = Some(comp_id);
        self.compositions.remove(comp_id);
        self.tracks.retain(|(cid, _), _| cid.as_deref() != scope);
        self.items.retain(|(cid, _), _| cid.as_deref() != scope);
        self.separated_vector_properties
            .retain(|(cid, _), _| cid.as_deref() != scope);
        if let Some(meta) = &snap.composition
            && !meta.is_empty()
        {
            self.compositions.insert(comp_id.to_owned(), meta.clone());
        }
        for (tid, meta) in &snap.tracks {
            if !meta.is_empty() {
                self.tracks
                    .insert((Some(comp_id.to_owned()), tid.clone()), meta.clone());
            }
        }
        for (iid, meta) in &snap.items {
            if !meta.is_empty() {
                self.items
                    .insert((Some(comp_id.to_owned()), iid.clone()), meta.clone());
            }
        }
        for (iid, props) in &snap.separated_vector_properties {
            if !props.is_empty() {
                self.separated_vector_properties
                    .insert((Some(comp_id.to_owned()), iid.clone()), props.clone());
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayEntry {
    Set(String),
    Cleared,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionOverlayMap {
    entries: BTreeMap<(ScopedId, String), OverlayEntry>,
}

impl ExtensionOverlayMap {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn set(
        &mut self,
        comp_id: Option<&str>,
        item_id: &str,
        key: &str,
        value_json: Option<String>,
    ) -> bool {
        let scope_id = (comp_id.map(str::to_owned), item_id.to_owned());
        let full_key = (scope_id.clone(), key.to_owned());
        let next = match value_json {
            Some(raw) => OverlayEntry::Set(raw),
            None => OverlayEntry::Cleared,
        };
        if self.entries.get(&full_key) == Some(&next) {
            return false;
        }
        if matches!(next, OverlayEntry::Cleared) {
            let child_prefix = format!("{key}.");
            self.entries
                .retain(|(sid, k), _| !(sid == &scope_id && k.starts_with(&child_prefix)));
        }
        self.entries.insert(full_key, next);
        true
    }

    pub fn clear_prefix(&mut self, comp_id: Option<&str>, item_id: &str, prefix: &str) {
        let scope_id = (comp_id.map(str::to_owned), item_id.to_owned());
        let dot_prefix = format!("{prefix}.");
        self.entries.retain(|(sid, k), _| {
            !(sid == &scope_id && (k == prefix || k.starts_with(&dot_prefix)))
        });
    }

    pub fn prune_missing(&mut self, project: &Project) {
        if self.entries.is_empty() {
            return;
        }
        let mut index = ProjectIdIndex::new(project);
        self.entries
            .retain(|((comp_id, item_id), _), _| index.has_item(comp_id.as_deref(), item_id));
    }

    pub fn overlays_for_item(
        &self,
        comp_id: Option<&str>,
        item_id: &str,
    ) -> Vec<(&str, &OverlayEntry)> {
        self.entries
            .iter()
            .filter_map(|(((cid, iid), key), entry)| {
                (cid.as_deref() == comp_id && iid == item_id).then_some((key.as_str(), entry))
            })
            .collect()
    }

    pub fn snapshot_composition(&self, comp_id: &str) -> Self {
        let entries = self
            .entries
            .iter()
            .filter(|(((cid, _), _), _)| cid.as_deref() == Some(comp_id))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Self { entries }
    }

    pub fn restore_composition(&mut self, comp_id: &str, snap: &Self) {
        self.entries
            .retain(|((cid, _), _), _| cid.as_deref() != Some(comp_id));
        for (k, v) in &snap.entries {
            self.entries.insert(k.clone(), v.clone());
        }
    }
}

pub fn item_exists_in_project(project: &Project, comp_id: Option<&str>, item_id: &str) -> bool {
    let Some(tl) = timeline_ref(project, comp_id) else {
        return false;
    };
    tl.layers.iter().any(|l| l.id == item_id)
        || tl.masks.iter().any(|m| m.id == item_id)
        || tl.controllers.iter().any(|c| c.id == item_id)
        || tl.adjustments.iter().any(|a| a.id == item_id)
        || tl.audio.iter().any(|a| a.id == item_id)
}

pub fn track_exists_in_project(project: &Project, comp_id: Option<&str>, track_id: &str) -> bool {
    timeline_ref(project, comp_id).is_some_and(|tl| tl.tracks.iter().any(|t| t.id == track_id))
}

pub(crate) fn timeline_ref<'a>(
    project: &'a Project,
    comp_id: Option<&str>,
) -> Option<&'a Timeline> {
    match comp_id {
        None => Some(&project.timeline),
        Some(cid) => project.compositions.get(cid).map(|c| &c.timeline),
    }
}

fn timeline_item_origins(tl: &Timeline) -> Vec<(&str, Option<&str>)> {
    let mut out = Vec::with_capacity(tl.layers.len() + tl.audio.len());
    for l in &tl.layers {
        out.push((l.id.as_str(), l.origin_id.as_deref()));
    }
    for a in &tl.audio {
        out.push((a.id.as_str(), a.origin_id.as_deref()));
    }
    out
}

struct ScopeIdSet<'a> {
    tracks: HashSet<&'a str>,
    items: HashSet<&'a str>,
    video_layers: HashSet<&'a str>,
}

/// Lazily-populated per-scope `HashSet` index for `O(1)` membership checks in `prune_missing`.
pub(crate) struct ProjectIdIndex<'a> {
    project: &'a Project,
    scopes: HashMap<Option<&'a str>, Option<ScopeIdSet<'a>>>,
}

impl<'a> ProjectIdIndex<'a> {
    pub(crate) fn new(project: &'a Project) -> Self {
        Self {
            project,
            scopes: HashMap::new(),
        }
    }

    fn scope(&mut self, comp_id: Option<&str>) -> Option<&ScopeIdSet<'a>> {
        let key: Option<&'a str> = match comp_id {
            None => None,
            Some(cid) => {
                let (stored_key, _) = self.project.compositions.get_key_value(cid)?;
                Some(stored_key.as_str())
            }
        };
        let project = self.project;
        self.scopes
            .entry(key)
            .or_insert_with(|| {
                let tl = timeline_ref(project, key)?;
                let tracks = tl.tracks.iter().map(|t| t.id.as_str()).collect();
                let mut items = HashSet::with_capacity(
                    tl.layers.len()
                        + tl.masks.len()
                        + tl.controllers.len()
                        + tl.adjustments.len()
                        + tl.audio.len(),
                );
                let mut video_layers = HashSet::new();
                for l in &tl.layers {
                    items.insert(l.id.as_str());
                    if matches!(l.content, Content::Video { .. }) {
                        video_layers.insert(l.id.as_str());
                    }
                }
                for m in &tl.masks {
                    items.insert(m.id.as_str());
                }
                for c in &tl.controllers {
                    items.insert(c.id.as_str());
                }
                for a in &tl.adjustments {
                    items.insert(a.id.as_str());
                }
                for a in &tl.audio {
                    items.insert(a.id.as_str());
                }
                Some(ScopeIdSet {
                    tracks,
                    items,
                    video_layers,
                })
            })
            .as_ref()
    }

    pub(crate) fn has_track(&mut self, comp_id: Option<&str>, track_id: &str) -> bool {
        self.scope(comp_id)
            .is_some_and(|s| s.tracks.contains(track_id))
    }

    pub(crate) fn has_item(&mut self, comp_id: Option<&str>, item_id: &str) -> bool {
        self.scope(comp_id)
            .is_some_and(|s| s.items.contains(item_id))
    }

    pub(crate) fn has_video_layer(&mut self, comp_id: Option<&str>, item_id: &str) -> bool {
        self.scope(comp_id)
            .is_some_and(|s| s.video_layers.contains(item_id))
    }
}

pub(crate) fn diff_map<K, V>(
    after: &BTreeMap<K, V>,
    before: &BTreeMap<K, V>,
    out: &mut Vec<(K, Option<V>)>,
) where
    K: Ord + Clone,
    V: PartialEq + Clone,
{
    let mut a_iter = after.iter().peekable();
    let mut b_iter = before.iter().peekable();
    loop {
        match (a_iter.peek(), b_iter.peek()) {
            (Some(&(ak, av)), Some(&(bk, bv))) => match ak.cmp(bk) {
                Ordering::Less => {
                    out.push((ak.clone(), None));
                    a_iter.next();
                }
                Ordering::Greater => {
                    out.push((bk.clone(), Some(bv.clone())));
                    b_iter.next();
                }
                Ordering::Equal => {
                    if av != bv {
                        out.push((ak.clone(), Some(bv.clone())));
                    }
                    a_iter.next();
                    b_iter.next();
                }
            },
            (Some(&(ak, _)), None) => {
                out.push((ak.clone(), None));
                a_iter.next();
            }
            (None, Some(&(bk, bv))) => {
                out.push((bk.clone(), Some(bv.clone())));
                b_iter.next();
            }
            (None, None) => break,
        }
    }
}

pub(crate) fn apply_map_diff<K, V>(map: &mut BTreeMap<K, V>, diff: &[(K, Option<V>)])
where
    K: Ord + Clone,
    V: Clone,
{
    for (key, old) in diff {
        match old {
            Some(val) => {
                map.insert(key.clone(), val.clone());
            }
            None => {
                map.remove(key);
            }
        }
    }
}
