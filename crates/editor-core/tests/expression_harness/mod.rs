//! The stub project and the compile-and-evaluate path shared by `tests/expression_fuzz_replay.rs`
//! and the `expression_parser` cargo-fuzz target (`fuzz/fuzz_targets/expression_parser.rs`), so
//! the replay test runs exactly what the fuzzer runs. Public expression API only.
//!
//! The stub is a 1920x1080 composition at 30 fps holding three layers and a 1000x500 one at 25 fps
//! holding one: keyed and fixed properties, an effect per Expression Control kind, source
//! rectangles, an invertible affine and a singular one, and a path property expressions cannot
//! read. Keyed properties interpolate linearly between keys and hold outside them.

use std::rc::Rc;

use editor_core::expression::{
    CompInfo, Diagnostic, EffectInfo, Host, Input, Key, LayerInfo, LayerRef, Lookup, Program,
    legacy,
};
use editor_core::property_registry::PropertyRegistry;
use editor_types::layer::PathVertex;
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};

/// How far past its budget the host may be charged: the evaluator charges in small pieces and
/// stops at the first one the host refuses.
const BUDGET_SLACK: u64 = 64;

/// Compiles `source` and, when it compiles, evaluates it on the stub's `self` layer at
/// [`frame_for`]`(source)`, on its keyed rotation (a scalar) and its keyed position (a vector),
/// each against a fresh host holding `budget` operations. Also runs the 0.1.11 language on the
/// same source. `Err` when it does not compile, else the scalar and vector results.
///
/// Fails (panics) when an evaluation charges the host more than [`BUDGET_SLACK`] past `budget`.
pub fn exercise(
    source: &str,
    budget: u64,
) -> Result<[Result<PropertyValue, Diagnostic>; 2], Diagnostic> {
    let frame = frame_for(source);
    run_legacy(source, frame);
    let program = Program::compile(source)?;
    Ok(
        [PropertyId::Rotation, PropertyId::Position].map(|property| {
            let mut host = StubHost::new(budget);
            let value = host.input_value(&property, frame);
            let result = program.evaluate(
                &mut host,
                &Input {
                    layer: Rc::from("self"),
                    property: &property,
                    frame,
                    value: &value,
                },
            );
            assert!(
                host.spent <= budget.saturating_add(BUDGET_SLACK),
                "{property:?} spent {} of a {budget} operation budget on {:?}",
                host.spent,
                source.chars().take(120).collect::<String>()
            );
            result
        }),
    )
}

/// A frame from -150 to 450 in eighths, from an FNV-1a hash of the whole input, so seeds stay plain
/// expression text and inputs land before, between and after the keys.
pub fn frame_for(source: &str) -> f64 {
    let hash = source.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    (hash % 4801) as f64 / 8.0 - 150.0
}

fn run_legacy(source: &str, frame: f64) {
    let mut resolve = |item: &str, property: &str| match (item, property) {
        ("title", "position") => Some(legacy::Value::Vector([0.0, 0.0])),
        ("title", "rotation") => Some(legacy::Value::Scalar(frame)),
        (_, "opacity") => Some(legacy::Value::Scalar(0.5)),
        _ => None,
    };
    for pre_value in [
        legacy::Value::Scalar(42.0),
        legacy::Value::Vector([10.0, -20.0]),
    ] {
        let _ = legacy::evaluate(
            source,
            &mut legacy::Context {
                pre_value,
                global_frame: frame,
                fps: 30.0,
                resolve: &mut resolve,
            },
        );
    }
    let _ = legacy::referenced_properties(source);
}

enum Track {
    Fixed(PropertyValue),
    Keys(Vec<Key>),
}

struct StubLayer {
    comp: Option<&'static str>,
    id: &'static str,
    info: LayerInfo,
    props: Vec<(PropertyId, Track)>,
    effects: Vec<EffectInfo>,
    rect: Option<[f64; 4]>,
    affine: Option<[f64; 6]>,
}

struct StubHost {
    comps: Vec<(Option<&'static str>, CompInfo)>,
    layers: Vec<StubLayer>,
    budget: u64,
    spent: u64,
}

fn control(kind: ExpressionControlKind, id: &str) -> PropertyId {
    PropertyId::ExpressionControl {
        kind,
        control_id: id.to_owned(),
    }
}

fn keyed(points: &[(f64, PropertyValue)]) -> Track {
    Track::Keys(
        points
            .iter()
            .map(|(frame, value)| Key {
                frame: *frame,
                value: value.clone(),
            })
            .collect(),
    )
}

fn info(name: &str, index: usize, size: [f64; 2], parent: Option<&str>) -> LayerInfo {
    LayerInfo {
        name: name.to_owned(),
        index,
        in_frame: 0.0,
        out_frame: 300.0,
        start_frame: 0.0,
        width: size[0],
        height: size[1],
        parent: parent.map(Rc::from),
    }
}

fn effect(name: &str, param: &str, id: PropertyId) -> EffectInfo {
    EffectInfo {
        name: name.to_owned(),
        params: vec![(param.to_owned(), id)],
    }
}

fn comp(name: &str, size: [f64; 2], fps: f64, duration_frames: f64, layers: usize) -> CompInfo {
    CompInfo {
        name: name.to_owned(),
        width: size[0],
        height: size[1],
        fps,
        duration_frames,
        num_layers: layers,
    }
}

impl StubHost {
    fn new(budget: u64) -> Self {
        use ExpressionControlKind as K;
        use PropertyValue as V;
        let vertex = PathVertex {
            position: [0.0, 0.0],
            in_handle: [0.0, 0.0],
            out_handle: [10.0, 0.0],
        };
        let this = StubLayer {
            comp: None,
            id: "self",
            info: info("Shape Layer 1", 1, [400.0, 200.0], Some("null")),
            props: vec![
                (
                    PropertyId::Rotation,
                    keyed(&[
                        (0.0, V::Scalar(0.0)),
                        (30.0, V::Scalar(100.0)),
                        (60.0, V::Scalar(50.0)),
                    ]),
                ),
                (
                    PropertyId::Position,
                    keyed(&[
                        (0.0, V::Vec2([0.0, 0.0])),
                        (45.0, V::Vec2([100.0, -50.0])),
                        (90.0, V::Vec2([0.0, 0.0])),
                    ]),
                ),
                (PropertyId::Anchor, Track::Fixed(V::Vec2([200.0, 100.0]))),
                (PropertyId::X, Track::Fixed(V::Scalar(5.0))),
                (PropertyId::Y, Track::Fixed(V::Scalar(-5.0))),
                (PropertyId::Scale, Track::Fixed(V::Vec2([100.0, 100.0]))),
                (PropertyId::Opacity, Track::Fixed(V::Scalar(0.5))),
                (
                    PropertyId::SourceText,
                    Track::Fixed(V::Text("Hello World".into())),
                ),
                (PropertyId::MaskPath, Track::Fixed(V::Path(vec![vertex]))),
                (control(K::Slider, "amount"), Track::Fixed(V::Scalar(42.0))),
                (control(K::Point, "pt"), Track::Fixed(V::Vec2([3.0, 4.0]))),
                (
                    control(K::Point3D, "p3"),
                    Track::Fixed(V::Vec3([1.0, 2.0, 3.0])),
                ),
                (control(K::Angle, "ang"), Track::Fixed(V::Scalar(90.0))),
                (control(K::Checkbox, "on"), Track::Fixed(V::Bool(true))),
                (
                    control(K::Color, "accent"),
                    Track::Fixed(V::ColorRgba([1.0, 0.5, 0.0, 1.0])),
                ),
                (
                    control(K::Layer, "target"),
                    Track::Fixed(V::Enum("title".into())),
                ),
            ],
            effects: vec![
                effect("Slider Control", "Slider", control(K::Slider, "amount")),
                effect("Point Control", "Point", control(K::Point, "pt")),
                effect("3D Point Control", "3D Point", control(K::Point3D, "p3")),
                effect("Angle Control", "Angle", control(K::Angle, "ang")),
                effect("Checkbox Control", "Checkbox", control(K::Checkbox, "on")),
                effect("Color Control", "Color", control(K::Color, "accent")),
                effect("Layer Control", "Layer", control(K::Layer, "target")),
            ],
            rect: Some([0.0, 10.0, 400.0, 180.0]),
            affine: Some([2.0, 0.0, 0.0, 2.0, 100.0, 50.0]),
        };
        let title = StubLayer {
            comp: None,
            id: "title",
            info: info("Title", 2, [800.0, 100.0], None),
            props: vec![
                (PropertyId::Position, Track::Fixed(V::Vec2([0.0, 0.0]))),
                (PropertyId::FontSize, Track::Fixed(V::Scalar(48.0))),
                (
                    PropertyId::SourceText,
                    Track::Fixed(V::Text("Title Text".into())),
                ),
                (
                    PropertyId::Rotation,
                    keyed(&[(0.0, V::Scalar(0.0)), (30.0, V::Scalar(30.0))]),
                ),
            ],
            effects: Vec::new(),
            rect: Some([5.0, -40.0, 300.0, 80.0]),
            affine: None,
        };
        let null = StubLayer {
            comp: None,
            id: "null",
            info: info("Null 1", 3, [100.0, 100.0], None),
            props: vec![(PropertyId::Position, Track::Fixed(V::Vec2([0.0, 0.0])))],
            effects: Vec::new(),
            rect: None,
            affine: Some([0.0; 6]),
        };
        let logo = StubLayer {
            comp: Some("Other"),
            id: "logo",
            info: info("Logo", 1, [50.0, 50.0], None),
            props: vec![
                (PropertyId::Position, Track::Fixed(V::Vec2([0.0, 0.0]))),
                (
                    PropertyId::Rotation,
                    keyed(&[(0.0, V::Scalar(0.0)), (25.0, V::Scalar(10.0))]),
                ),
            ],
            effects: Vec::new(),
            rect: None,
            affine: None,
        };
        StubHost {
            comps: vec![
                (None, comp("Main", [1920.0, 1080.0], 30.0, 300.0, 3)),
                (
                    Some("Other"),
                    comp("Other", [1000.0, 500.0], 25.0, 250.0, 1),
                ),
            ],
            layers: vec![this, title, null, logo],
            budget,
            spent: 0,
        }
    }

    fn find(&self, layer: &LayerRef) -> Option<&StubLayer> {
        self.layers
            .iter()
            .find(|l| l.comp == layer.comp.as_deref() && l.id == &*layer.item)
    }

    fn track(&self, layer: &LayerRef, property: &PropertyId) -> Option<&Track> {
        self.find(layer)?
            .props
            .iter()
            .find(|(id, _)| id == property)
            .map(|(_, track)| track)
    }

    fn input_value(&self, property: &PropertyId, frame: f64) -> PropertyValue {
        let layer = LayerRef {
            comp: None,
            item: Rc::from("self"),
        };
        self.track(&layer, property)
            .map_or(PropertyValue::Scalar(0.0), |track| sample(track, frame))
    }
}

fn lerp(a: &PropertyValue, b: &PropertyValue, u: f64) -> PropertyValue {
    let mix = |p: f64, q: f64| p + (q - p) * u;
    match (a, b) {
        (PropertyValue::Scalar(p), PropertyValue::Scalar(q)) => PropertyValue::Scalar(mix(*p, *q)),
        (PropertyValue::Vec2(p), PropertyValue::Vec2(q)) => {
            PropertyValue::Vec2([mix(p[0], q[0]), mix(p[1], q[1])])
        }
        _ if u < 1.0 => a.clone(),
        _ => b.clone(),
    }
}

fn sample(track: &Track, frame: f64) -> PropertyValue {
    let keys = match track {
        Track::Fixed(value) => return value.clone(),
        Track::Keys(keys) => keys,
    };
    let mut previous: Option<&Key> = None;
    for key in keys {
        if frame <= key.frame {
            return match previous {
                Some(a) => lerp(
                    &a.value,
                    &key.value,
                    (frame - a.frame) / (key.frame - a.frame),
                ),
                None => key.value.clone(),
            };
        }
        previous = Some(key);
    }
    previous.map_or(PropertyValue::Scalar(0.0), |key| key.value.clone())
}

impl Host for StubHost {
    fn charge(&mut self, operations: u64) -> bool {
        self.spent = self.spent.saturating_add(operations);
        self.spent <= self.budget
    }

    fn comp(&mut self, comp: Option<&str>) -> Option<CompInfo> {
        self.comps
            .iter()
            .find(|(name, _)| *name == comp)
            .map(|(_, info)| info.clone())
    }

    fn layer_id(&mut self, comp: Option<&str>, key: Lookup<'_>) -> Option<Rc<str>> {
        self.layers
            .iter()
            .filter(|l| l.comp == comp)
            .find(|l| match key {
                Lookup::Name(name) => l.id == name || l.info.name == name,
                Lookup::Index(index) => l.info.index == index,
            })
            .map(|l| Rc::from(l.id))
    }

    fn layer(&mut self, layer: &LayerRef) -> Option<LayerInfo> {
        self.find(layer).map(|l| l.info.clone())
    }

    fn value(
        &mut self,
        layer: &LayerRef,
        property: &PropertyId,
        frame: f64,
        _pre_expression: bool,
    ) -> Result<PropertyValue, String> {
        if self.find(layer).is_none() {
            return Err("ReferenceError: no such layer".to_owned());
        }
        self.track(layer, property)
            .map(|track| sample(track, frame))
            .ok_or_else(|| format!("ReferenceError: the layer has no property {property:?}"))
    }

    fn keys(&mut self, layer: &LayerRef, property: &PropertyId) -> Vec<Key> {
        match self.track(layer, property) {
            Some(Track::Keys(keys)) => keys.clone(),
            _ => Vec::new(),
        }
    }

    fn effect(&mut self, layer: &LayerRef, key: Lookup<'_>) -> Option<EffectInfo> {
        let effects = &self.find(layer)?.effects;
        match key {
            Lookup::Name(name) => effects.iter().find(|e| e.name == name).cloned(),
            Lookup::Index(index) => effects.get(index.checked_sub(1)?).cloned(),
        }
    }

    fn source_rect(
        &mut self,
        layer: &LayerRef,
        _frame: f64,
        _include_extents: bool,
    ) -> Option<[f64; 4]> {
        self.find(layer)?.rect
    }

    fn layer_to_comp(&mut self, layer: &LayerRef, _frame: f64) -> Option<[f64; 6]> {
        self.find(layer)?.affine
    }

    fn property_id(&mut self, key: &str) -> Option<PropertyId> {
        PropertyRegistry::parse_id(key)
    }

    fn property_key(&mut self, property: &PropertyId) -> String {
        PropertyRegistry::canonical_key(property)
    }
}
