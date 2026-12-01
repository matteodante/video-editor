//! A Lottie animation drawn as 0.1.11 draws it (`studio/src/infrastructure/lottie/lottie-frame-provider.ts`): one player
//! per animation rendering a requested frame into a canvas of the item's raster size, straight RGBA, which 0.1.11 puts
//! into its canvas (`putImageData`) and draws as a picture. The player is `dotlottie-rs` with ThorVG's CPU rasterizer,
//! at the commit 0.1.11's `dotlottie-web` bundles and with its WASM build's features, so the pixels are the oracle's
//! (measured: `v2/gates/c1-layer/README.md`, "Lottie"). What v2 has not measured inside an animation is refused by name
//! before it loads ([`check`]).

use dotlottie_rs::{ColorSpace, Player};
use serde_json::Value;
use std::ffi::CString;

/// What an animation holds that v2 does not draw yet, by name: text layers and fonts (ThorVG would look for a font the
/// browser's player may not find), image assets, expressions. `Ok` otherwise.
pub fn check(json: &str) -> Result<(), String> {
    let root: Value =
        serde_json::from_str(json).map_err(|e| format!("the animation is not JSON: {e}"))?;
    if !root.is_object() {
        return Err("the animation is not a Lottie object".into());
    }
    for key in ["fonts", "chars"] {
        let present = match root.get(key) {
            None | Some(Value::Null) => false,
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Object(o)) => o
                .get("list")
                .and_then(Value::as_array)
                .is_none_or(|l| !l.is_empty()),
            Some(_) => true,
        };
        if present {
            return Err(format!(
                "an animation with `{key}`, which v2 does not draw yet"
            ));
        }
    }
    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .chain(
            root.get("assets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .flat_map(|a| {
                    a.get("layers")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                }),
        );
    for layer in layers {
        if layer.get("ty").and_then(Value::as_i64) == Some(5) {
            return Err("an animation with a text layer, which v2 does not draw yet".into());
        }
    }
    if root
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|a| a.get("p").is_some())
    {
        return Err("an animation with an image asset, which v2 does not draw yet".into());
    }
    if has_expression(&root) {
        return Err("an animation with expressions, which v2 does not draw yet".into());
    }
    Ok(())
}

/// Whether a property anywhere carries an expression (a string under `x`; easing handles keep numbers there).
fn has_expression(v: &Value) -> bool {
    match v {
        Value::Object(o) => o
            .iter()
            .any(|(k, v)| (k == "x" && v.is_string()) || has_expression(v)),
        Value::Array(a) => a.iter().any(has_expression),
        _ => false,
    }
}

/// One animation at one raster size.
pub struct Animation {
    player: Player,
    /// The canvas the player draws into, ABGR8888S words (RGBA bytes in memory, straight), as the browser binding's.
    buffer: Box<[u32]>,
    rendered: bool,
}

impl Animation {
    /// The animation `json` (a Lottie JSON, [`check`]ed) drawn at `width` × `height`.
    pub fn new(json: &str, width: u32, height: u32) -> Result<Animation, String> {
        check(json)?;
        let data = CString::new(json).map_err(|_| "the animation holds a NUL byte".to_owned())?;
        let mut a = Animation {
            player: Player::new(),
            buffer: vec![0u32; (width as usize) * (height as usize)].into_boxed_slice(),
            rendered: false,
        };
        // the buffer is boxed: it stays where the player points while the animation moves
        a.player
            .set_sw_target(&mut a.buffer, width, height, ColorSpace::ABGR8888S)
            .map_err(|e| format!("the player's canvas: {e:?}"))?;
        a.player
            .load_animation_data(&data)
            .map_err(|e| format!("the player refused the animation: {e:?}"))?;
        Ok(a)
    }

    /// The animation's frame `no` (`editor_core::lottie::lottie_frame`, taken as an f32 as the browser binding takes
    /// it), straight RGBA bytes.
    pub fn frame(&mut self, no: f64) -> Result<Vec<u8>, String> {
        let no = no as f32;
        // ThorVG refuses to go to the frame it is on ("nothing changed"): its pixels are already in the canvas once it
        // has rendered; a freshly loaded animation sits on its first frame without them, so it steps off and back
        if !self.rendered || self.player.current_frame() != no {
            if self.player.current_frame() == no {
                let other = if no >= 1.0 { no - 1.0 } else { no + 1.0 };
                self.player
                    .set_frame(other)
                    .map_err(|e| format!("frame {other}: {e:?}"))?;
            }
            self.player
                .set_frame(no)
                .map_err(|e| format!("frame {no}: {e:?}"))?;
            self.player
                .render()
                .map_err(|e| format!("frame {no}: {e:?}"))?;
            self.rendered = true;
        }
        Ok(self.buffer.iter().flat_map(|p| p.to_le_bytes()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r#"{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":64,"h":64,"layers":[{"ddd":0,"ind":1,"ty":4,"sr":1,
        "ks":{"o":{"a":0,"k":100},"r":{"a":0,"k":0},"p":{"a":1,"k":[{"t":0,"s":[16,32,0]},{"t":29,"s":[48,32,0]}]},
        "a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]}},"ao":0,"ip":0,"op":30,"st":0,"bm":0,
        "shapes":[{"ty":"gr","it":[{"ty":"rc","d":1,"s":{"a":0,"k":[16,16]},"p":{"a":0,"k":[0,0]},"r":{"a":0,"k":0}},
        {"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":100},"r":1},{"ty":"tr","p":{"a":0,"k":[0,0]},
        "a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":100}}]}]}]}"#;

    #[test]
    fn draws_a_frame_the_same_way_twice() {
        let mut a = Animation::new(SQUARE, 64, 64).expect("an animation");
        let first = a.frame(10.5).expect("a frame");
        let red = first.chunks(4).filter(|p| p == &[255, 0, 0, 255]).count();
        assert!(red > 150, "{red} red pixels");
        assert_eq!(
            first[3], 0,
            "the canvas stays transparent outside the shape"
        );
        let other = a.frame(20.0).expect("another frame");
        assert_ne!(first, other);
        assert_eq!(a.frame(10.5).expect("the frame again"), first);
    }

    #[test]
    fn refuses_what_it_does_not_draw() {
        for (patch, needle) in [
            (r#""layers":[{"ddd":0,"ind":1,"ty":5,"#, "a text layer"),
            (
                r#""assets":[{"id":"i","p":"a.png","e":0}],"layers":[{"ddd":0,"ind":1,"ty":4,"#,
                "an image asset",
            ),
            (
                r#""fonts":{"list":[{"fName":"A"}]},"layers":[{"ddd":0,"ind":1,"ty":4,"#,
                "`fonts`",
            ),
        ] {
            let json = SQUARE.replace(r#""layers":[{"ddd":0,"ind":1,"ty":4,"#, patch);
            assert_ne!(json, SQUARE);
            let e = check(&json).unwrap_err();
            assert!(e.contains(needle), "{e} should name {needle}");
        }
        let expression = SQUARE.replace(
            r#""r":{"a":0,"k":0},"p":{"a":1"#,
            r#""r":{"a":0,"k":0,"x":"time*10"},"p":{"a":1"#,
        );
        assert_ne!(expression, SQUARE);
        assert!(check(&expression).unwrap_err().contains("expressions"));
    }
}
