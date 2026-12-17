#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A file read out of order, as the analysis does, gives the pictures it gives in order.

use editor_engine::scenes::video::VideoFootage;
use editor_engine::scenes::{Footage, Picture};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn in_order(path: &Path) -> Vec<Picture> {
    let mut footage = VideoFootage::open(path).expect("open");
    let mut pictures = Vec::new();
    let mut next = footage.picture_from(0.0).expect("first picture");
    while let Some(picture) = next {
        pictures.push(picture);
        next = footage.next_picture().expect("next picture");
    }
    pictures
}

#[test]
fn a_picture_is_the_first_at_or_after_the_time_asked_wherever_the_reading_was() {
    // VideoToolbox can damage the pictures after an H.264 open GOP's keyframe once reading has jumped back there, so
    // those files are held to the right times only.
    for (name, count, open_gops) in [
        ("testsrc2-256x144-30fps.mp4", 60, false),
        ("scenes-320x180-30fps.mp4", 180, false),
        ("testsrc2-256x144-30fps-bframes.mp4", 60, true),
        ("testsrc2-256x144-vfr.mp4", 60, true),
    ] {
        let path = fixture(name);
        let pictures = in_order(&path);
        assert_eq!(pictures.len(), count, "{name}");
        let same = |found: Option<Picture>, wanted: Option<&Picture>, what: &str| {
            let seconds = |p: &Picture| p.seconds;
            assert_eq!(found.as_ref().map(seconds), wanted.map(seconds), "{what}");
            if let (Some(found), Some(wanted), false) = (found, wanted, open_gops) {
                assert!(found.color == wanted.color, "{what}: another picture");
            }
        };
        let last = pictures[count - 1].seconds;
        let mut footage = VideoFootage::open(&path).expect("open");
        // Forward by little and by much, back, the same again, on a picture's own time, and past the end.
        for at in [
            0.0,
            0.05,
            0.1,
            1.31,
            0.2,
            0.2,
            0.72,
            pictures[40].seconds,
            last,
            last + 1.0,
            0.4,
        ] {
            let first = pictures.iter().position(|p| p.seconds >= at - 1e-4);
            let what = format!("{name} at {at}");
            let found = footage.picture_from(at).expect(&what);
            same(found, first.map(|i| &pictures[i]), &what);
            if let Some(first) = first {
                let after = footage.next_picture().expect(&what);
                same(after, pictures.get(first + 1), &format!("after {what}"));
            }
        }
    }
}
