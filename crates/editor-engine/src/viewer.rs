//! A media viewer: one media file on its own native playback, independent of the program playback.
//!
//! The Source Monitor and the two trim monitors each show a single media file. Rather than a second player path, a
//! viewer builds a one-layer `2.1` project around the file (canvas = source picture, frame rate = source rate, length =
//! source frames, one full-frame video layer and the file's audio) and plays it through the same [`Playback`] the
//! program uses, so a viewer gets the scheduler, the RAM preview cache, varispeed audio and reverse scrub for free.
//!
//! [`Playback`]: crate::playback::Playback

use crate::ram_cache::MemoryBudget;
use editor_core::project::Project;
use editor_core::time::Rate;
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
    /// Source picture size in pixels.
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
        if self.size.0 < 2 || self.size.1 < 2 {
            return Err(format!(
                "a source picture of {}x{}: a viewer needs at least 2x2",
                self.size.0, self.size.1
            ));
        }
        Ok(())
    }

    pub fn fps(&self) -> f64 {
        self.rate.num as f64 / self.rate.den as f64
    }

    /// The draw size: the requested size, never above the source picture, even on both axes, at least 2x2.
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
        Project::parse(&self.project_json().to_string()).map_err(|e| e.0)
    }

    fn project_json(&self) -> serde_json::Value {
        let (width, height) = self.size;
        let fps = self.fps();
        let frames = self.frames;
        let mut items = vec![serde_json::json!({
            "id": VIEWER_VIDEO_ITEM, "trackId": "viewer-v", "from": 0, "durationInFrames": frames,
            "type": "video", "mediaId": self.media_id,
            "sourceWidth": width, "sourceHeight": height, "sourceFps": fps,
            "sourceStart": 0, "sourceDuration": frames, "speed": 1,
            "transform": {"x": 0, "y": 0, "width": width, "height": height, "rotation": 0, "opacity": 1}
        })];
        let mut tracks = vec![serde_json::json!({
            "id": "viewer-v", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []
        })];
        if self.has_audio {
            tracks.push(serde_json::json!({
                "id": "viewer-a", "kind": "audio", "visible": true, "muted": false, "solo": false, "volume": 0,
                "order": 1, "items": []
            }));
            items.push(serde_json::json!({
                "id": VIEWER_AUDIO_ITEM, "trackId": "viewer-a", "from": 0, "durationInFrames": frames,
                "type": "audio", "mediaId": self.media_id, "sourceFps": fps,
                "sourceStart": 0, "sourceDuration": frames, "speed": 1, "volume": 0
            }));
        }
        serde_json::json!({
            "schemaVersion": "2.1", "id": "media-viewer", "name": "media-viewer",
            "metadata": {"width": width, "height": height, "fps": fps, "backgroundColor": "#000000"},
            "timeline": {"tracks": tracks, "items": items, "transitions": [], "keyframes": [], "compositions": []}
        })
    }
}

/// A viewer's own small memory budget: three viewers next to the program must not claim the program's caches.
pub fn viewer_budget(host: MemoryBudget) -> MemoryBudget {
    MemoryBudget {
        ram_cache_bytes: host.ram_cache_bytes.min(128 * MIB),
        video_frame_cache_bytes: host.video_frame_cache_bytes.min(48 * MIB),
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
