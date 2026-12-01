//! Corner pin (`CornerPin`, homography, and single-quad [`editor_types::compose::PinMesh`]):
//! four corner offsets scaled by the target box over their recorded reference size, mapped via
//! projective homography from `[0..w, 0..h]` onto the pinned quad (`editor_gpu::compositing::pin`).

use editor_types::compose::PinMesh;
use serde_json::Value;

/// A stored corner pin (`TimelineItemCornerPin`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerPin {
    pub top_left: [f64; 2],
    pub top_right: [f64; 2],
    pub bottom_right: [f64; 2],
    pub bottom_left: [f64; 2],
    /// The size the offsets were set at (`referenceWidth`, `referenceHeight`), each when above 1e-6.
    pub reference: [Option<f64>; 2],
}

impl CornerPin {
    /// The item's `cornerPin`.
    pub fn parse(v: &Value, what: &str) -> Result<CornerPin, String> {
        Self::parse_with_warnings(v, what, &mut Vec::new())
    }

    pub fn parse_with_warnings(
        v: &Value,
        what: &str,
        warnings: &mut Vec<String>,
    ) -> Result<CornerPin, String> {
        let map = v
            .as_object()
            .ok_or_else(|| format!("{what}: `cornerPin` is not an object"))?;
        for k in map.keys() {
            if !matches!(
                k.as_str(),
                "topLeft"
                    | "topRight"
                    | "bottomRight"
                    | "bottomLeft"
                    | "referenceWidth"
                    | "referenceHeight"
            ) {
                warnings.push(format!(
                    "{what}: `cornerPin` has unknown field `{k}` (ignored)"
                ));
            }
        }
        let corner = |key: &str| -> Result<[f64; 2], String> {
            let pair = map
                .get(key)
                .and_then(Value::as_array)
                .filter(|a| a.len() == 2)
                .ok_or_else(|| format!("{what}: `cornerPin.{key}` is not a pair"))?;
            let n = |v: &Value| {
                v.as_f64()
                    .ok_or_else(|| format!("{what}: `cornerPin.{key}` is not a pair of numbers"))
            };
            Ok([n(&pair[0])?, n(&pair[1])?])
        };
        let reference = |key: &str| map.get(key).and_then(Value::as_f64).filter(|v| *v > 1e-6);
        Ok(CornerPin {
            top_left: corner("topLeft")?,
            top_right: corner("topRight")?,
            bottom_right: corner("bottomRight")?,
            bottom_left: corner("bottomLeft")?,
            reference: [reference("referenceWidth"), reference("referenceHeight")],
        })
    }

    /// `hasCornerPin`: any offset not zero (an all-zero pin draws the item as if it had none).
    pub fn moves(&self) -> bool {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
        .iter()
        .any(|[x, y]| *x != 0.0 || *y != 0.0)
    }

    /// `resolveCornerPinForSize`: the offsets for a picture of `width` × `height`.
    pub fn for_size(&self, width: f64, height: f64) -> CornerPin {
        let rw = self.reference[0].unwrap_or(width);
        let rh = self.reference[1].unwrap_or(height);
        let sx = if rw > 1e-6 { width / rw } else { 1.0 };
        let sy = if rh > 1e-6 { height / rh } else { 1.0 };
        let s = |[x, y]: [f64; 2]| [x * sx, y * sy];
        CornerPin {
            top_left: s(self.top_left),
            top_right: s(self.top_right),
            bottom_right: s(self.bottom_right),
            bottom_left: s(self.bottom_left),
            reference: self.reference,
        }
    }
}

/// `computeCornerPinHomography`: from the rectangle (0, 0)-(w, h) onto the pinned quad, row-major; the identity when the
/// quad is degenerate.
pub fn homography(w: f64, h: f64, pin: &CornerPin) -> [f64; 9] {
    let (x0, y0) = (pin.top_left[0], pin.top_left[1]);
    let (x1, y1) = (w + pin.top_right[0], pin.top_right[1]);
    let (x2, y2) = (w + pin.bottom_right[0], h + pin.bottom_right[1]);
    let (x3, y3) = (pin.bottom_left[0], h + pin.bottom_left[1]);
    let dx1 = x1 - x2;
    let dx2 = x3 - x2;
    let sx = x0 - x1 + x2 - x3;
    let dy1 = y1 - y2;
    let dy2 = y3 - y2;
    let sy = y0 - y1 + y2 - y3;
    let det = dx1 * dy2 - dy1 * dx2;
    if det.abs() < 1e-10 {
        return [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    }
    let g = (sx * dy2 - sy * dx2) / det;
    let hc = (dx1 * sy - dy1 * sx) / det;
    [
        (x1 - x0 + g * x1) / w,
        (x3 - x0 + hc * x3) / h,
        x0,
        (y1 - y0 + g * y1) / w,
        (y3 - y0 + hc * y3) / h,
        y0,
        g / w,
        hc / h,
        1.0,
    ]
}

/// `invertCornerPinHomography`.
pub fn invert(m: &[f64; 9]) -> Option<[f64; 9]> {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let ca = e * i - f * h;
    let cb = c * h - b * i;
    let cc = b * f - c * e;
    let cd = f * g - d * i;
    let ce = a * i - c * g;
    let cf = c * d - a * f;
    let cg = d * h - e * g;
    let ch = b * g - a * h;
    let ci = a * e - b * d;
    let det = a * ca + b * cd + c * cg;
    if det.abs() < 1e-10 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        ca * inv,
        cb * inv,
        cc * inv,
        cd * inv,
        ce * inv,
        cf * inv,
        cg * inv,
        ch * inv,
        ci * inv,
    ])
}

/// `projectPoint`: a point of the picture through `h` (the point itself where the projection meets infinity).
fn project(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let pw = h[6] * x + h[7] * y + h[8];
    if pw.abs() < 1e-10 {
        return (x, y);
    }
    (
        (h[0] * x + h[1] * y + h[2]) / pw,
        (h[3] * x + h[4] * y + h[5]) / pw,
    )
}

/// Build a single-quad projective [`PinMesh`] mapping `[0..w, 0..h]` placed at `origin`
/// onto the pinned quad (`source` defaults to `[0, 0, w, h]`).
pub fn mesh(w: f64, h: f64, pin: &CornerPin, origin: (f64, f64)) -> Result<PinMesh, String> {
    let hm = homography(w, h, pin);
    let inverse = invert(&hm).ok_or("its corner pin cannot be inverted")?;
    let corner = |x: f64, y: f64| {
        let (px, py) = project(&hm, x, y);
        [(origin.0 + px) as f32, (origin.1 + py) as f32]
    };
    Ok(PinMesh {
        size: [w as f32, h as f32],
        origin: [origin.0 as f32, origin.1 as f32],
        src_rect: [0.0, 0.0, w as f32, h as f32],
        inverse: inverse.map(|v| v as f32),
        quad: [
            corner(0.0, 0.0),
            corner(w, 0.0),
            corner(w, h),
            corner(0.0, h),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(tl: [f64; 2], tr: [f64; 2], br: [f64; 2], bl: [f64; 2]) -> CornerPin {
        CornerPin {
            top_left: tl,
            top_right: tr,
            bottom_right: br,
            bottom_left: bl,
            reference: [None, None],
        }
    }

    #[test]
    fn the_homography_takes_the_corners_onto_the_quad() {
        let p = pin([10.0, 6.0], [-24.0, 14.0], [8.0, -10.0], [-6.0, 4.0]);
        let h = homography(160.0, 90.0, &p);
        for ((x, y), (qx, qy)) in [
            ((0.0, 0.0), (10.0, 6.0)),
            ((160.0, 0.0), (136.0, 14.0)),
            ((160.0, 90.0), (168.0, 80.0)),
            ((0.0, 90.0), (-6.0, 94.0)),
        ] {
            let (px, py) = project(&h, x, y);
            assert!(
                (px - qx).abs() < 1e-9 && (py - qy).abs() < 1e-9,
                "{x},{y}: {px},{py}"
            );
        }
        let i = invert(&h).unwrap();
        let (sx, sy) = project(&i, 136.0, 14.0);
        assert!((sx - 160.0).abs() < 1e-9 && sy.abs() < 1e-9);
    }

    #[test]
    fn a_pin_scales_with_its_picture_and_a_zero_pin_moves_nothing() {
        let p = CornerPin {
            reference: [Some(80.0), Some(45.0)],
            ..pin([10.0, 6.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0])
        };
        assert_eq!(p.for_size(160.0, 90.0).top_left, [20.0, 12.0]);
        assert!(!pin([0.0; 2], [0.0; 2], [0.0; 2], [0.0; 2]).moves());
        let m = mesh(
            160.0,
            90.0,
            &pin([10.0, 6.0], [-24.0, 14.0], [8.0, -10.0], [-6.0, 4.0]),
            (80.0, 45.0),
        )
        .unwrap();
        assert_eq!(m.quad[0], [90.0, 51.0]);
        assert_eq!(m.quad[2], [248.0, 125.0]);
        assert_eq!(m.src_rect, [0.0, 0.0, 160.0, 90.0]);
    }
}
