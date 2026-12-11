//! A media viewer: one media file on its own native playback, independent of the program playback.
//!
//! The Source Monitor and the two trim monitors each show a single media file. Rather than a second player path, a
//! viewer builds a one-layer `2.1` project around the file (canvas = source picture, frame rate = source rate, length =
//! source frames, one full-frame video layer and the file's audio) and plays it through the same [`Playback`] the
//! program uses, so a viewer gets the scheduler, the RAM preview cache, varispeed audio and reverse scrub for free.
//! Audio-only media (source size 0x0) gets only the audio item over a cleared 2x2 canvas.
//!
//! [`Playback`]: crate::playback::Playback

use crate::ram_cache::MemoryBudget;
use editor_core::project::Project;
use editor_core::time::Rate;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

const MIB: usize = 1024 * 1024;

pub const VIEWER_VIDEO_ITEM: &str = "viewer-video";
pub const VIEWER_AUDIO_ITEM: &str = "viewer-audio";

/// What a viewer shows: one media file, its source timing and the size the engine draws it at.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaViewerSpec {
    pub media_id: String,
    pub path: PathBuf,
    /// Source frame count at `rate`.
    pub frames: usize,
    pub rate: Rate,
    /// Source picture size in pixels; `(0, 0)` for audio-only media, which the viewer plays with no picture.
    pub size: (u32, u32),
    pub has_audio: bool,
    /// Backing-pixel size the engine draws at; clamped to the source size by [`MediaViewerSpec::render_size`].
    pub render_size: (u32, u32),
}

impl MediaViewerSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.media_id.is_empty() {
            return Err("a media viewer needs a media id".into());
        }
        if self.frames == 0 {
            return Err("a media viewer needs a clip of at least one frame".into());
        }
        if self.rate.num <= 0 || self.rate.den <= 0 {
            return Err(format!(
                "a frame rate of {}/{}: both terms must be positive",
                self.rate.num, self.rate.den
            ));
        }
        if !self.has_picture() {
            return if self.has_audio {
                Ok(())
            } else {
                Err(
                    "a media viewer of a file with neither picture nor sound has nothing to play"
                        .into(),
                )
            };
        }
        if self.size.0 < 2 || self.size.1 < 2 {
            return Err(format!(
                "a source picture of {}x{}: a viewer needs at least 2x2",
                self.size.0, self.size.1
            ));
        }
        Ok(())
    }

    /// False for audio-only media: the viewer then draws a cleared 2x2 canvas per frame, so the presenter and the
    /// transport keep their clock while the audio plays.
    pub fn has_picture(&self) -> bool {
        self.size != (0, 0)
    }

    pub fn fps(&self) -> f64 {
        self.rate.num as f64 / self.rate.den as f64
    }

    /// The draw size: the requested size, never above the source picture, even on both axes, at least 2x2 (exactly
    /// 2x2 without a picture).
    pub fn render_size(&self) -> (u32, u32) {
        let fit = |want: u32, source: u32| even(want.min(source).max(2));
        (
            fit(self.render_size.0, self.size.0),
            fit(self.render_size.1, self.size.1),
        )
    }

    pub fn files(&self) -> HashMap<String, PathBuf> {
        HashMap::from([(self.media_id.clone(), self.path.clone())])
    }

    /// The one-layer project a viewer plays: timeline frame `n` is source frame `n`.
    pub fn project(&self) -> Result<Project, String> {
        self.validate()?;
        let json = serde_json::to_string(&self.viewer_project()).map_err(|e| e.to_string())?;
        Project::parse(&json).map_err(|e| e.0)
    }

    fn viewer_project(&self) -> ViewerProject<'_> {
        let (width, height) = if self.has_picture() {
            self.size
        } else {
            self.render_size()
        };
        let fps = self.fps();
        let frames = self.frames;
        let mut tracks = Vec::new();
        let mut items = Vec::new();
        if self.has_picture() {
            tracks.push(ViewerTrack {
                id: "viewer-v",
                kind: "video",
                visible: true,
                muted: None,
                solo: false,
                volume: None,
                order: 0,
                items: [],
            });
            items.push(ViewerItem {
                id: VIEWER_VIDEO_ITEM,
                track_id: "viewer-v",
                from: 0,
                duration_in_frames: frames,
                kind: "video",
                media_id: &self.media_id,
                source_width: Some(width),
                source_height: Some(height),
                source_fps: fps,
                source_start: 0,
                source_duration: frames,
                speed: 1,
                transform: Some(ViewerTransform {
                    x: 0,
                    y: 0,
                    width,
                    height,
                    rotation: 0,
                    opacity: 1,
                }),
                volume: None,
            });
        }
        if self.has_audio {
            tracks.push(ViewerTrack {
                id: "viewer-a",
                kind: "audio",
                visible: true,
                muted: Some(false),
                solo: false,
                volume: Some(0),
                order: 1,
                items: [],
            });
            items.push(ViewerItem {
                id: VIEWER_AUDIO_ITEM,
                track_id: "viewer-a",
                from: 0,
                duration_in_frames: frames,
                kind: "audio",
                media_id: &self.media_id,
                source_width: None,
                source_height: None,
                source_fps: fps,
                source_start: 0,
                source_duration: frames,
                speed: 1,
                transform: None,
                volume: Some(0),
            });
        }
        ViewerProject {
            schema_version: "2.1",
            id: "media-viewer",
            name: "media-viewer",
            metadata: ViewerMetadata {
                width,
                height,
                fps,
                background_color: "#000000",
            },
            timeline: ViewerTimeline {
                tracks,
                items,
                transitions: [],
                keyframes: [],
                compositions: [],
            },
        }
    }
}

/// The schema-2.1 project file of a viewer: one video layer when the media has a picture, one audio item when it has
/// sound.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewerProject<'a> {
    schema_version: &'static str,
    id: &'static str,
    name: &'static str,
    metadata: ViewerMetadata,
    timeline: ViewerTimeline<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewerMetadata {
    width: u32,
    height: u32,
    fps: f64,
    background_color: &'static str,
}

#[derive(Serialize)]
struct ViewerTimeline<'a> {
    tracks: Vec<ViewerTrack>,
    items: Vec<ViewerItem<'a>>,
    transitions: [(); 0],
    keyframes: [(); 0],
    compositions: [(); 0],
}

#[derive(Serialize)]
struct ViewerTrack {
    id: &'static str,
    kind: &'static str,
    visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    muted: Option<bool>,
    solo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<u8>,
    order: u32,
    items: [(); 0],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewerItem<'a> {
    id: &'static str,
    track_id: &'static str,
    from: i64,
    duration_in_frames: usize,
    #[serde(rename = "type")]
    kind: &'static str,
    media_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_height: Option<u32>,
    source_fps: f64,
    source_start: i64,
    source_duration: usize,
    speed: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    transform: Option<ViewerTransform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<u8>,
}

#[derive(Serialize)]
struct ViewerTransform {
    x: u8,
    y: u8,
    width: u32,
    height: u32,
    rotation: u8,
    opacity: u8,
}

/// A viewer's own bounded memory budget: three viewers next to the program must not claim the
/// program's caches, while keeping enough GPU frame cache for at least two preview-size GOPs.
pub fn viewer_budget(host: MemoryBudget) -> MemoryBudget {
    MemoryBudget {
        ram_cache_bytes: host.ram_cache_bytes.min(128 * MIB),
        video_frame_cache_bytes: host.video_frame_cache_bytes.min(256 * MIB),
        max_decoders: host.max_decoders.min(2),
        texture_pool_bytes: host.texture_pool_bytes.min((96 * MIB) as u64),
        ..host
    }
}

fn even(n: u32) -> u32 {
    (n & !1).max(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(rate: Rate, frames: usize, has_audio: bool) -> MediaViewerSpec {
        MediaViewerSpec {
            media_id: "m".into(),
            path: PathBuf::from("/media/clip.mp4"),
            frames,
            rate,
            size: (3840, 2160),
            has_audio,
            render_size: (1281, 721),
        }
    }

    #[test]
    fn a_viewer_project_maps_timeline_frame_n_to_source_frame_n_at_ntsc_rates() {
        for rate in [
            Rate::new(24000, 1001),
            Rate::new(30000, 1001),
            Rate::new(60000, 1001),
            Rate::new(25, 1),
            Rate::new(50, 1),
        ] {
            let frames = 13_847;
            let project = spec(rate, frames, false).project().expect("the project");
            assert_eq!(
                editor_core::time::to_rate(project.fps),
                rate,
                "the f64 frame rate round-trips to the exact rate"
            );
            assert_eq!(project.length_in_frames(), frames as i64);
            assert_eq!(project.width, 3840);
            assert_eq!(project.height, 2160);
        }
    }

    #[test]
    fn a_viewer_project_carries_the_audio_only_when_the_media_has_it() {
        let silent = spec(Rate::new(30, 1), 300, false)
            .project()
            .expect("silent");
        assert!(silent.audio().expect("plan").clips.is_empty());
        let sounding = spec(Rate::new(60000, 1001), 300, true)
            .project()
            .expect("sounding");
        let plan = sounding.audio().expect("plan");
        assert_eq!(plan.clips.len(), 1);
        let clip = &plan.clips[0];
        assert_eq!(clip.media_id, "m");
        assert_eq!(clip.from, 0);
        assert_eq!(clip.duration_in_frames, 300);
        assert_eq!(clip.source_start, 0);
        assert_eq!(clip.source_rate, Rate::new(60000, 1001));
    }

    #[test]
    fn the_render_size_never_exceeds_the_source_and_stays_even() {
        assert_eq!(spec(Rate::new(30, 1), 1, false).render_size(), (1280, 720));
        let mut big = spec(Rate::new(30, 1), 1, false);
        big.render_size = (8000, 9000);
        assert_eq!(big.render_size(), (3840, 2160));
        big.render_size = (0, 1);
        assert_eq!(big.render_size(), (2, 2));
    }

    #[test]
    fn an_empty_or_malformed_spec_is_refused() {
        assert!(spec(Rate::new(30, 1), 0, false).project().is_err());
        assert!(spec(Rate::new(0, 1), 10, false).project().is_err());
        let mut tiny = spec(Rate::new(30, 1), 10, false);
        tiny.size = (1, 1);
        assert!(tiny.project().is_err());
        let mut anonymous = spec(Rate::new(30, 1), 10, false);
        anonymous.media_id.clear();
        assert!(anonymous.project().is_err());
    }

    #[test]
    fn an_audio_only_viewer_plays_the_sound_over_a_cleared_two_by_two_canvas() {
        let mut audio = spec(Rate::new(30, 1), 1_441, true);
        audio.size = (0, 0);
        assert!(!audio.has_picture());
        assert_eq!(audio.render_size(), (2, 2));
        let project = audio.project().expect("audio-only project");
        assert_eq!((project.width, project.height), (2, 2));
        assert_eq!(project.length_in_frames(), 1_441);
        let file = serde_json::to_value(audio.viewer_project()).expect("json");
        let kinds: Vec<&str> = file["timeline"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["type"].as_str().expect("type"))
            .collect();
        assert_eq!(kinds, ["audio"], "no video layer, so no video decoder");
        let plan = project.audio().expect("plan");
        assert_eq!(plan.clips.len(), 1);
        assert_eq!(plan.clips[0].duration_in_frames, 1_441);

        audio.has_audio = false;
        assert!(audio.project().is_err(), "neither picture nor sound");
        let mut half = spec(Rate::new(30, 1), 10, true);
        half.size = (0, 720);
        assert!(half.project().is_err(), "a picture of no width");
    }

    #[test]
    fn the_viewer_budget_is_small_and_never_above_the_host() {
        let host = MemoryBudget::for_host_bytes(Some(16 * 1024 * 1024 * 1024), None);
        let viewer = viewer_budget(host);
        assert!(viewer.ram_cache_bytes <= 128 * MIB);
        assert!(viewer.ram_cache_bytes <= host.ram_cache_bytes);
        assert!(viewer.max_decoders <= 2);
        assert!(viewer.texture_pool_bytes <= host.texture_pool_bytes);
        let low = MemoryBudget::for_host_bytes(Some(8 * 1024 * 1024 * 1024), None);
        assert!(viewer_budget(low).ram_cache_bytes <= low.ram_cache_bytes);
    }
}
