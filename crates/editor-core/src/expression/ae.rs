//! After Effects objects: layers, compositions, properties, effects, the transform and text
//! groups, and everything that reads the project through the [`Host`](super::Host): property
//! values at a time, keys, loops, `wiggle`, `random` and `smooth`.
//!
//! Times are seconds in the expression and composition frames on the host: a frame is
//! `seconds * fps` of the composition the layer belongs to, snapped to the whole frame when it is
//! within rounding error of one (so `valueAtTime(1)` reads frame 30 exactly at 30 fps).

use std::rc::Rc;

use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};

use super::ast::{Atom, Span};
use super::builtins::Vector;
use super::eval::{
    Args, BUDGET_MESSAGE, Eval, R, STACK_MESSAGE, Throw, array_index, error, fatal, range_error,
    reference_error, to_number, truthy, type_error, zip_padded,
};
use super::noise;
use super::units;
use super::value::*;
use super::{CompInfo, LayerInfo, LayerRef, Lookup};

/// The spread `gaussRandom` gives: 90% of draws fall between `min` and `max`, as in After
/// Effects, so the standard deviation is half the range over the 95th percentile of a normal.
const GAUSS_Z95: f64 = 1.644_853_626_951_472_2;

/// The most samples `smooth()` averages.
const MAX_SMOOTH_SAMPLES: f64 = 1000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Loop {
    Cycle,
    PingPong,
    Offset,
    Continue,
}

/// A frame number, snapped to the whole frame when it is within rounding error of one.
fn snap(frame: f64) -> f64 {
    let whole = frame.round();
    if (frame - whole).abs() <= 1e-9 * whole.abs().max(1.0) {
        whole
    } else {
        frame
    }
}

/// The components of a numeric value (`None` for text, enums and paths).
fn numbers_of(pv: &PropertyValue) -> Option<Vec<f64>> {
    match pv {
        PropertyValue::Scalar(x) => Some(vec![*x]),
        PropertyValue::Vec2(v) => Some(v.to_vec()),
        PropertyValue::Vec3(v) => Some(v.to_vec()),
        PropertyValue::ColorRgba(c) => Some(c.iter().map(|&x| f64::from(x)).collect()),
        PropertyValue::Bool(b) => Some(vec![f64::from(u8::from(*b))]),
        PropertyValue::Path(_) | PropertyValue::Enum(_) | PropertyValue::Text(_) => None,
    }
}

fn is_scalar(pv: &PropertyValue) -> bool {
    matches!(pv, PropertyValue::Scalar(_) | PropertyValue::Bool(_))
}

/// The bits a seed hashes: `-0` is `0` and every `NaN` is the same.
fn seed_bits(x: f64) -> u64 {
    if x == 0.0 {
        0
    } else if x.is_nan() {
        f64::NAN.to_bits()
    } else {
        x.to_bits()
    }
}

fn hash_property(item: &str, comp: Option<&str>, key: &str) -> u64 {
    let mut h = noise::fnv1a(item.as_bytes());
    if let Some(c) = comp {
        h = noise::combine(h, noise::fnv1a(c.as_bytes()));
    }
    noise::combine(h, noise::fnv1a(key.as_bytes()))
}

/// A standard normal draw (Box-Muller) from the hash `h`.
fn gaussian(h: u64) -> f64 {
    let u1 = 1.0 - noise::unit(noise::combine(h, 1));
    let u2 = noise::unit(noise::combine(h, 2));
    (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
}

/// An error a host read returned, with its JavaScript name kept when it has one. Running out of
/// budget or stack inside a nested expression stays uncatchable.
fn host_error<'s>(message: String, span: Span) -> Box<Throw<'s>> {
    if message == BUDGET_MESSAGE || message == STACK_MESSAGE {
        return fatal(&message, span);
    }
    for name in [
        "SyntaxError",
        "ReferenceError",
        "TypeError",
        "RangeError",
        "Error",
    ] {
        if let Some(rest) = message
            .strip_prefix(name)
            .and_then(|r| r.strip_prefix(": "))
        {
            return error(name, rest, span);
        }
    }
    error("Error", message, span)
}

fn not_member<'s>(object: &str, name: &str, span: Span) -> Box<Throw<'s>> {
    type_error(
        format!("'{name}' is not a member of a {object} in expressions"),
        span,
    )
}

impl<'s> Eval<'s, '_> {
    // ---- compositions and time ----

    fn comp_slot(&mut self, comp: Option<&Rc<str>>, span: Span) -> R<'s, usize> {
        let key = comp.map(|c| &**c);
        if let Some(i) = self.comps.iter().position(|(c, _)| c.as_deref() == key) {
            return Ok(i);
        }
        self.flush(span)?;
        match self.host.comp(key) {
            Some(info) => {
                self.comps.push((comp.cloned(), info));
                Ok(self.comps.len() - 1)
            }
            None => Err(reference_error(
                match key {
                    Some(c) => format!("composition \"{c}\" not found"),
                    None => "the composition being evaluated is not available".to_owned(),
                },
                span,
            )),
        }
    }

    pub fn comp_info(&mut self, comp: Option<&Rc<str>>, span: Span) -> R<'s, &CompInfo> {
        let i = self.comp_slot(comp, span)?;
        match self.comps.get(i) {
            Some((_, info)) => Ok(info),
            None => Err(reference_error("composition not found", span)),
        }
    }

    /// The frame rate of a composition (the one being evaluated when `None`).
    pub fn comp_fps(&mut self, comp: Option<&Rc<str>>, span: Span) -> R<'s, f64> {
        let fps = self.comp_info(comp, span)?.fps;
        if fps > 0.0 && fps.is_finite() {
            Ok(fps)
        } else {
            Err(range_error(
                format!(
                    "the composition frame rate must be positive, not {}",
                    number_to_string(fps)
                ),
                span,
            ))
        }
    }

    pub fn comp_size(&mut self, comp: Option<&Rc<str>>, span: Span) -> R<'s, (f64, f64)> {
        let info = self.comp_info(comp, span)?;
        Ok((info.width, info.height))
    }

    /// `time`: the frame being evaluated in seconds, stepped by `posterizeTime`.
    pub fn time(&mut self, span: Span) -> R<'s, f64> {
        let t = self.input.frame / self.comp_fps(None, span)?;
        Ok(match self.posterize {
            None => t,
            // The epsilon keeps `frame / fps * rate` from flooring one step early.
            Some(rate) if rate > 0.0 && rate.is_finite() => (t * rate + 1e-9).floor() / rate,
            Some(_) => 0.0,
        })
    }

    /// Seconds to a frame on the timeline of the composition `layer` belongs to.
    fn frame_at(&mut self, layer: &LayerRef, t: f64, span: Span) -> R<'s, f64> {
        Ok(snap(t * self.comp_fps(layer.comp.as_ref(), span)?))
    }

    /// The current frame on `layer`'s timeline.
    fn now_frame(&mut self, layer: &LayerRef, span: Span) -> R<'s, f64> {
        if self.posterize.is_none() && layer.comp.is_none() {
            return Ok(self.input.frame);
        }
        let t = self.time(span)?;
        self.frame_at(layer, t, span)
    }

    // ---- the objects of the evaluation ----

    fn self_layer(&self) -> LayerRef {
        LayerRef {
            comp: None,
            item: self.input.layer.clone(),
        }
    }

    pub fn this_layer(&mut self) -> u32 {
        if let Some(h) = self.cache.this_layer {
            return h;
        }
        let h = self.heap.push_layer(self.self_layer());
        self.cache.this_layer = Some(h);
        h
    }

    pub fn this_prop(&mut self) -> u32 {
        if let Some(h) = self.cache.this_prop {
            return h;
        }
        let prop = PropRef {
            layer: self.self_layer(),
            id: self.input.property.clone(),
        };
        let h = self.heap.push_prop(prop);
        self.cache.this_prop = Some(h);
        h
    }

    pub fn this_comp(&mut self) -> u32 {
        if let Some(h) = self.cache.this_comp {
            return h;
        }
        let h = self.heap.push_comp(None);
        self.cache.this_comp = Some(h);
        h
    }

    fn layer_ref(&self, h: u32, span: Span) -> R<'s, LayerRef> {
        self.heap
            .layers
            .get(h as usize)
            .cloned()
            .ok_or_else(|| type_error("invalid layer", span))
    }

    fn prop_ref(&self, h: u32, span: Span) -> R<'s, PropRef> {
        self.heap
            .props
            .get(h as usize)
            .cloned()
            .ok_or_else(|| type_error("invalid property", span))
    }

    fn layer_info(&mut self, layer: &LayerRef, span: Span) -> R<'s, LayerInfo> {
        self.flush(span)?;
        self.host
            .layer(layer)
            .ok_or_else(|| reference_error(format!("layer \"{}\" not found", layer.item), span))
    }

    /// Whether `prop` is the property being evaluated (which reads itself before expressions).
    fn is_self(&self, prop: &PropRef) -> bool {
        prop.layer.comp.is_none()
            && *prop.layer.item == *self.input.layer
            && prop.id == *self.input.property
    }

    // ---- values ----

    fn native_to_ae(
        &mut self,
        id: &PropertyId,
        comp: Option<&Rc<str>>,
        native: PropertyValue,
        span: Span,
    ) -> R<'s, PropertyValue> {
        let (width, height) = if units::needs_comp_size(id) {
            self.comp_size(comp, span)?
        } else {
            (0.0, 0.0)
        };
        Ok(units::to_ae(id, native, width, height))
    }

    /// A value in After Effects units as the expression sees it. A Checkbox Control reads 0 or
    /// 1, a Layer Control a layer of its composition (`null` when empty).
    fn expression_value(
        &mut self,
        id: &PropertyId,
        comp: Option<&Rc<str>>,
        pv: &PropertyValue,
        span: Span,
    ) -> R<'s, Value<'s>> {
        Ok(match pv {
            PropertyValue::Scalar(x) => Value::Num(*x),
            PropertyValue::Vec2(v) => self.alloc_nums(v, span)?,
            PropertyValue::Vec3(v) => self.alloc_nums(v, span)?,
            PropertyValue::ColorRgba(c) => self.alloc_nums(&c.map(f64::from), span)?,
            PropertyValue::Bool(b) => match id {
                PropertyId::ExpressionControl {
                    kind: ExpressionControlKind::Checkbox,
                    ..
                } => Value::Num(f64::from(u8::from(*b))),
                _ => Value::Bool(*b),
            },
            PropertyValue::Enum(item)
                if matches!(
                    id,
                    PropertyId::ExpressionControl {
                        kind: ExpressionControlKind::Layer,
                        ..
                    }
                ) =>
            {
                if item.is_empty() {
                    Value::Null
                } else {
                    Value::Layer(self.heap.push_layer(LayerRef {
                        comp: comp.cloned(),
                        item: Rc::from(item.as_str()),
                    }))
                }
            }
            PropertyValue::Enum(text) | PropertyValue::Text(text) => {
                self.alloc_str(text.clone(), span)?
            }
            PropertyValue::Path(_) => {
                return Err(type_error(
                    "path values are not supported in expressions",
                    span,
                ));
            }
        })
    }

    /// A property's value at `frame`, in After Effects units.
    fn sample(&mut self, prop: &PropRef, frame: f64, span: Span) -> R<'s, PropertyValue> {
        self.spend(1, span)?;
        self.flush(span)?;
        let pre_expression = self.is_self(prop);
        let native = self
            .host
            .value(&prop.layer, &prop.id, frame, pre_expression);
        self.after_read(span)?;
        let native = native.map_err(|m| host_error(m, span))?;
        self.native_to_ae(&prop.id, prop.layer.comp.as_ref(), native, span)
    }

    /// `value`: the property's own value before the expression, in After Effects units.
    fn self_value(&mut self, span: Span) -> R<'s, PropertyValue> {
        if let Some(pv) = &self.cache.value {
            return Ok(pv.clone());
        }
        let input = self.input;
        let native = if self.posterize.is_none() {
            input.value.clone()
        } else {
            let layer = self.self_layer();
            let frame = self.now_frame(&layer, span)?;
            self.flush(span)?;
            let native = self.host.value(&layer, input.property, frame, true);
            self.after_read(span)?;
            native.map_err(|m| host_error(m, span))?
        };
        let pv = self.native_to_ae(input.property, None, native, span)?;
        self.cache.value = Some(pv.clone());
        Ok(pv)
    }

    pub fn value_global(&mut self, span: Span) -> R<'s, Value<'s>> {
        let pv = self.self_value(span)?;
        let id = self.input.property;
        self.expression_value(id, None, &pv, span)
    }

    /// A property's value at the current time.
    fn current(&mut self, prop: &PropRef, span: Span) -> R<'s, PropertyValue> {
        if self.is_self(prop) {
            return self.self_value(span);
        }
        let frame = self.now_frame(&prop.layer, span)?;
        self.sample(prop, frame, span)
    }

    /// A property object read as its value now (property objects in arithmetic, comparisons,
    /// strings and results).
    pub fn property_now(&mut self, h: u32, span: Span) -> R<'s, Value<'s>> {
        let prop = self.prop_ref(h, span)?;
        let pv = self.current(&prop, span)?;
        self.expression_value(&prop.id, prop.layer.comp.as_ref(), &pv, span)
    }

    fn value_at(&mut self, prop: &PropRef, t: f64, span: Span) -> R<'s, PropertyValue> {
        let frame = self.frame_at(&prop.layer, t, span)?;
        self.sample(prop, frame, span)
    }

    /// Numbers as a value of the same shape as `like` (a number for a scalar property).
    fn shaped(&mut self, scalar: bool, nums: &[f64], span: Span) -> R<'s, Value<'s>> {
        if scalar {
            Ok(Value::Num(nums.first().copied().unwrap_or(0.0)))
        } else {
            self.alloc_nums(nums, span)
        }
    }

    fn numeric(&self, pv: &PropertyValue, what: &str, span: Span) -> R<'s, Vec<f64>> {
        numbers_of(pv).ok_or_else(|| type_error(format!("{what} needs a numeric property"), span))
    }

    // ---- seeds and random ----

    /// The seed of this layer and property.
    fn self_seed(&mut self) -> u64 {
        if let Some(h) = self.cache.key_hash {
            return h;
        }
        let key = self.host.property_key(self.input.property);
        let h = hash_property(&self.input.layer, None, &key);
        self.cache.key_hash = Some(h);
        h
    }

    fn seed_of(&mut self, prop: &PropRef) -> u64 {
        if self.is_self(prop) {
            return self.self_seed();
        }
        let key = self.host.property_key(&prop.id);
        hash_property(&prop.layer.item, prop.layer.comp.as_deref(), &key)
    }

    /// `random()`, `random(max)`, `random(min, max)` and the same for `gaussRandom`: a pure
    /// function of the layer, the property, the seed, the time (unless `seedRandom(s, true)`)
    /// and how many draws this evaluation made before.
    pub fn random(&mut self, args: &Args<'s>, gauss: bool, span: Span) -> R<'s, Value<'s>> {
        let (lo, hi) = match args.len() {
            0 => (Vector::Num(0.0), Vector::Num(1.0)),
            1 => (Vector::Num(0.0), self.vector(args.get(0), span)?),
            _ => (
                self.vector(args.get(0), span)?,
                self.vector(args.get(1), span)?,
            ),
        };
        let t = if self.rand.timeless {
            0.0
        } else {
            self.time(span)?
        };
        let mut h = self.self_seed();
        h = noise::combine(h, seed_bits(self.rand.seed));
        h = noise::combine(h, seed_bits(t));
        h = noise::combine(h, self.rand.counter);
        self.rand.counter = self.rand.counter.wrapping_add(1);
        let pick = |i: usize, lo: f64, hi: f64| {
            let draw = noise::combine(h, i as u64);
            if gauss {
                (lo + hi) / 2.0 + gaussian(draw) * (hi - lo) / 2.0 / GAUSS_Z95
            } else {
                lo + (hi - lo) * noise::unit(draw)
            }
        };
        match (&lo, &hi) {
            (Vector::Num(a), Vector::Num(b)) => Ok(Value::Num(pick(0, *a, *b))),
            _ => {
                let (a, b) = (lo.comps(), hi.comps());
                let out: Vec<f64> = (0..a.len().max(b.len()))
                    .map(|i| {
                        pick(
                            i,
                            a.get(i).copied().unwrap_or(0.0),
                            b.get(i).copied().unwrap_or(0.0),
                        )
                    })
                    .collect();
                self.alloc_nums(&out, span)
            }
        }
    }

    // ---- global functions ----

    /// `comp(name)`: a composition by id.
    pub fn comp_fn(&mut self, name: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let Value::Str(s) = name else {
            return Err(type_error("comp() needs a composition name", span));
        };
        let key: Rc<str> = Rc::from(self.heap.text(s));
        self.comp_slot(Some(&key), span)?;
        Ok(Value::Comp(self.heap.push_comp(Some(key))))
    }

    /// `prop("layer", "key")`, kept for saved projects: the value of a property of a layer of
    /// this composition, read now.
    pub fn prop_fn(&mut self, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let (Value::Str(layer), Value::Str(key)) = (args.get(0), args.get(1)) else {
            return Err(type_error(
                "prop() needs a layer name and a property name",
                span,
            ));
        };
        self.flush(span)?;
        let item = self
            .host
            .layer_id(None, Lookup::Name(self.heap.text(layer)))
            .ok_or_else(|| {
                reference_error(
                    format!("layer \"{}\" not found", self.heap.text(layer)),
                    span,
                )
            })?;
        let id = self.host.property_id(self.heap.text(key)).ok_or_else(|| {
            reference_error(
                format!("unknown property \"{}\"", self.heap.text(key)),
                span,
            )
        })?;
        let prop = PropRef {
            layer: LayerRef { comp: None, item },
            id,
        };
        let pv = self.current(&prop, span)?;
        self.expression_value(&prop.id, None, &pv, span)
    }

    // ---- members ----

    pub fn host_member(
        &mut self,
        o: Value<'s>,
        atom: Option<Atom>,
        name: &str,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match o {
            Value::Layer(h) => self.layer_member(h, atom, name, span),
            Value::Comp(h) => self.comp_member(h, atom, name, span),
            Value::Property(h) => self.prop_member(h, atom, name, span),
            Value::Effect(h) => {
                let Some(effect) = self.heap.effects.get(h as usize) else {
                    return Err(type_error("invalid effect", span));
                };
                match atom {
                    Some(Atom::Name) => {
                        let text = effect.info.name.clone();
                        self.alloc_str(text, span)
                    }
                    Some(Atom::NumProperties) => Ok(Value::Num(effect.info.params.len() as f64)),
                    Some(Atom::Param) => Ok(Value::Undefined),
                    _ => Err(not_member("effect", name, span)),
                }
            }
            Value::Group(group, h) => self.group_member(group, h, atom, name, span),
            _ => Ok(Value::Undefined),
        }
    }

    fn property_of(&mut self, layer: &LayerRef, id: PropertyId) -> Value<'s> {
        Value::Property(self.heap.push_prop(PropRef {
            layer: layer.clone(),
            id,
        }))
    }

    /// The transform properties a layer or its `transform` group has.
    fn transform_id(atom: Atom) -> Option<PropertyId> {
        Some(match atom {
            Atom::Position => PropertyId::Position,
            Atom::AnchorPoint => PropertyId::Anchor,
            Atom::Scale => PropertyId::Scale,
            Atom::Rotation | Atom::ZRotation => PropertyId::Rotation,
            Atom::Opacity => PropertyId::Opacity,
            Atom::XPosition => PropertyId::X,
            Atom::YPosition => PropertyId::Y,
            Atom::ZPosition => PropertyId::Z,
            Atom::XRotation => PropertyId::RotationX,
            Atom::YRotation => PropertyId::RotationY,
            Atom::Orientation => PropertyId::Orientation,
            _ => return None,
        })
    }

    fn layer_member(
        &mut self,
        h: u32,
        atom: Option<Atom>,
        name: &str,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let layer = self.layer_ref(h, span)?;
        let Some(atom) = atom else {
            return Err(not_member("layer", name, span));
        };
        if let Some(id) = Self::transform_id(atom) {
            return Ok(self.property_of(&layer, id));
        }
        match atom {
            Atom::Transform => Ok(Value::Group(Group::Transform, h)),
            Atom::Text => Ok(Value::Group(Group::Text, h)),
            Atom::Effect
            | Atom::SourceRectAtTime
            | Atom::ToComp
            | Atom::FromComp
            | Atom::ToWorld
            | Atom::FromWorld
            | Atom::Property => Ok(Value::Undefined),
            Atom::Name
            | Atom::Index
            | Atom::InPoint
            | Atom::OutPoint
            | Atom::StartTime
            | Atom::Width
            | Atom::Height
            | Atom::Parent
            | Atom::HasParent => {
                let info = self.layer_info(&layer, span)?;
                let seconds = |ev: &mut Self, frame: f64| -> R<'s, Value<'s>> {
                    Ok(Value::Num(frame / ev.comp_fps(layer.comp.as_ref(), span)?))
                };
                match atom {
                    Atom::Name => self.alloc_str(info.name, span),
                    Atom::Index => Ok(Value::Num(info.index as f64)),
                    Atom::InPoint => seconds(self, info.in_frame),
                    Atom::OutPoint => seconds(self, info.out_frame),
                    Atom::StartTime => seconds(self, info.start_frame),
                    Atom::Width => Ok(Value::Num(info.width)),
                    Atom::Height => Ok(Value::Num(info.height)),
                    Atom::HasParent => Ok(Value::Bool(info.parent.is_some())),
                    _ => match info.parent {
                        Some(item) => Ok(Value::Layer(self.heap.push_layer(LayerRef {
                            comp: layer.comp.clone(),
                            item,
                        }))),
                        None => Err(type_error(
                            format!("layer \"{}\" has no parent", info.name),
                            span,
                        )),
                    },
                }
            }
            _ => Err(not_member("layer", name, span)),
        }
    }

    fn group_member(
        &mut self,
        group: Group,
        h: u32,
        atom: Option<Atom>,
        name: &str,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let layer = self.layer_ref(h, span)?;
        let id = match (group, atom) {
            (Group::Transform, Some(atom)) => Self::transform_id(atom),
            (Group::Text, Some(Atom::SourceText)) => Some(PropertyId::SourceText),
            _ => None,
        };
        match id {
            Some(id) => Ok(self.property_of(&layer, id)),
            None => Err(not_member(
                match group {
                    Group::Transform => "transform group",
                    Group::Text => "text group",
                },
                name,
                span,
            )),
        }
    }

    fn comp_member(
        &mut self,
        h: u32,
        atom: Option<Atom>,
        name: &str,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let Some(comp) = self.heap.comps.get(h as usize).cloned() else {
            return Err(type_error("invalid composition", span));
        };
        let fps = match atom {
            Some(Atom::Duration | Atom::FrameDuration) => self.comp_fps(comp.as_ref(), span)?,
            _ => 1.0,
        };
        let info = self.comp_info(comp.as_ref(), span)?;
        let v = match atom {
            Some(Atom::Width) => Value::Num(info.width),
            Some(Atom::Height) => Value::Num(info.height),
            Some(Atom::Duration) => Value::Num(info.duration_frames / fps),
            Some(Atom::FrameDuration) => Value::Num(1.0 / fps),
            Some(Atom::NumLayers) => Value::Num(info.num_layers as f64),
            Some(Atom::Name) => {
                let text = info.name.clone();
                return self.alloc_str(text, span);
            }
            Some(Atom::Layer) => Value::Undefined,
            _ => return Err(not_member("composition", name, span)),
        };
        Ok(v)
    }

    fn prop_member(
        &mut self,
        h: u32,
        atom: Option<Atom>,
        name: &str,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match atom {
            Some(Atom::Value) => self.property_now(h, span),
            Some(Atom::Velocity | Atom::Speed) => {
                let prop = self.prop_ref(h, span)?;
                let t = self.time(span)?;
                let (v, scalar) = self.velocity(&prop, t, span)?;
                if atom == Some(Atom::Speed) {
                    Ok(Value::Num(v.iter().map(|x| x * x).sum::<f64>().sqrt()))
                } else {
                    self.shaped(scalar, &v, span)
                }
            }
            Some(Atom::NumKeys) => {
                let prop = self.prop_ref(h, span)?;
                let n = self.keys(&prop, span)?.len();
                Ok(Value::Num(n as f64))
            }
            Some(Atom::Name) => {
                let prop = self.prop_ref(h, span)?;
                let key = self.host.property_key(&prop.id);
                self.alloc_str(key, span)
            }
            Some(a) if a.is_property_member() => Ok(Value::Undefined),
            // Anything else is a member of the value (`text.sourceText.length`).
            _ => {
                let v = self.property_now(h, span)?;
                self.get_member(v, atom, name, span)
            }
        }
    }

    // ---- methods ----

    pub fn host_method(
        &mut self,
        recv: Value<'s>,
        atom: Option<Atom>,
        name: &str,
        args: &Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match (recv, atom) {
            (Value::Comp(h), Some(Atom::Layer)) => self.comp_layer(h, args.get(0), span),
            (Value::Layer(h), Some(Atom::Effect)) => self.layer_effect(h, args.get(0), span),
            (Value::Layer(h), Some(Atom::Property)) => self.layer_property(h, args.get(0), span),
            (Value::Layer(h), Some(Atom::SourceRectAtTime)) => self.source_rect(h, args, span),
            (Value::Layer(h), Some(Atom::ToComp | Atom::ToWorld)) => {
                self.transform_point(h, false, name, args, span)
            }
            (Value::Layer(h), Some(Atom::FromComp | Atom::FromWorld)) => {
                self.transform_point(h, true, name, args, span)
            }
            (Value::Effect(h), Some(Atom::Param)) => self.effect_param(h, args.get(0), span),
            (Value::Property(h), Some(atom)) if atom.is_property_member() => {
                self.prop_method(h, atom, args, span)
            }
            (Value::Property(h), _) => {
                // A method of the value (`text.sourceText.split(" ")`).
                let v = self.property_now(h, span)?;
                let mut copy = Args::new();
                for a in args.as_slice() {
                    copy.push(*a);
                }
                self.call_method(v, atom, name, copy, span)
            }
            _ => {
                let f = self.host_member(recv, atom, name, span)?;
                let mut copy = Args::new();
                for a in args.as_slice() {
                    copy.push(*a);
                }
                self.call_value(f, copy, span)
            }
        }
    }

    /// `comp.layer(name)` or `comp.layer(index)` (1-based).
    fn comp_layer(&mut self, h: u32, key: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let Some(comp) = self.heap.comps.get(h as usize).cloned() else {
            return Err(type_error("invalid composition", span));
        };
        self.flush(span)?;
        let item = match key {
            Value::Str(s) => {
                let name = self.heap.text(s);
                self.host
                    .layer_id(comp.as_deref(), Lookup::Name(name))
                    .ok_or_else(|| reference_error(format!("layer \"{name}\" not found"), span))?
            }
            Value::Num(i) => {
                let found = match array_index(i) {
                    Some(index) if index >= 1 => {
                        self.host.layer_id(comp.as_deref(), Lookup::Index(index))
                    }
                    _ => None,
                };
                found.ok_or_else(|| {
                    reference_error(format!("layer {} not found", number_to_string(i)), span)
                })?
            }
            Value::Layer(l) => return Ok(Value::Layer(l)),
            other => {
                return Err(type_error(
                    format!(
                        "layer() needs a layer name or a 1-based index, not {}",
                        other.type_of()
                    ),
                    span,
                ));
            }
        };
        Ok(Value::Layer(self.heap.push_layer(LayerRef { comp, item })))
    }

    fn layer_effect(&mut self, h: u32, key: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let layer = self.layer_ref(h, span)?;
        self.flush(span)?;
        let info = match key {
            Value::Str(s) => {
                let name = self.heap.text(s);
                self.host
                    .effect(&layer, Lookup::Name(name))
                    .ok_or_else(|| reference_error(format!("effect \"{name}\" not found"), span))?
            }
            Value::Num(i) => {
                let found = match array_index(i) {
                    Some(index) if index >= 1 => self.host.effect(&layer, Lookup::Index(index)),
                    _ => None,
                };
                found.ok_or_else(|| {
                    reference_error(format!("effect {} not found", number_to_string(i)), span)
                })?
            }
            other => {
                return Err(type_error(
                    format!(
                        "effect() needs an effect name or a 1-based index, not {}",
                        other.type_of()
                    ),
                    span,
                ));
            }
        };
        Ok(Value::Effect(
            self.heap.push_effect(EffectObj { layer, info }),
        ))
    }

    /// `effect("name")("param")`, `effect("name")(1)` and `.param(...)`.
    pub fn effect_param(&mut self, h: u32, key: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let Some(effect) = self.heap.effects.get(h as usize) else {
            return Err(type_error("invalid effect", span));
        };
        let found = match key {
            Value::Str(s) => {
                let name = self.heap.text(s);
                effect.info.params.iter().find(|(n, _)| n == name)
            }
            Value::Num(i) => array_index(i - 1.0).and_then(|i| effect.info.params.get(i)),
            other => {
                return Err(type_error(
                    format!(
                        "an effect parameter needs a name or a 1-based index, not {}",
                        other.type_of()
                    ),
                    span,
                ));
            }
        };
        let Some((_, id)) = found else {
            let what = match key {
                Value::Str(s) => format!("\"{}\"", self.heap.text(s)),
                Value::Num(i) => number_to_string(i),
                _ => String::new(),
            };
            return Err(reference_error(
                format!("effect \"{}\" has no parameter {what}", effect.info.name),
                span,
            ));
        };
        let prop = PropRef {
            layer: effect.layer.clone(),
            id: id.clone(),
        };
        self.property_object(prop, span)
    }

    /// A property as the expression holds it. A Layer Control is read at once into the layer
    /// it names, as in After Effects (`effect("Target")("Layer").position`).
    fn property_object(&mut self, prop: PropRef, span: Span) -> R<'s, Value<'s>> {
        if matches!(
            prop.id,
            PropertyId::ExpressionControl {
                kind: ExpressionControlKind::Layer,
                ..
            }
        ) {
            return self.current_value(&prop, span);
        }
        Ok(Value::Property(self.heap.push_prop(prop)))
    }

    /// `layer.property("key")` and `layer("key")`: a property by registry key.
    pub fn layer_property(&mut self, h: u32, key: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let layer = self.layer_ref(h, span)?;
        let Value::Str(s) = key else {
            return Err(type_error(
                format!("property() needs a property name, not {}", key.type_of()),
                span,
            ));
        };
        let name = self.heap.text(s);
        let id = self
            .host
            .property_id(name)
            .ok_or_else(|| reference_error(format!("unknown property \"{name}\""), span))?;
        self.property_object(PropRef { layer, id }, span)
    }

    /// `sourceRectAtTime(t = time, includeExtents = false)`: `{top, left, width, height}`, all
    /// zero for a layer without a box.
    fn source_rect(&mut self, h: u32, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let layer = self.layer_ref(h, span)?;
        let frame = match args.opt(0) {
            Some(t) => {
                let t = to_number(&self.heap, t);
                self.frame_at(&layer, t, span)?
            }
            None => self.now_frame(&layer, span)?,
        };
        let include_extents = truthy(&self.heap, args.get(1));
        self.flush(span)?;
        let rect = self.host.source_rect(&layer, frame, include_extents);
        self.after_read(span)?;
        let [left, top, width, height] = rect.unwrap_or([0.0; 4]);
        self.alloc_object(
            vec![
                (Str::Lit("top"), Value::Num(top)),
                (Str::Lit("left"), Value::Num(left)),
                (Str::Lit("width"), Value::Num(width)),
                (Str::Lit("height"), Value::Num(height)),
            ],
            span,
        )
    }

    /// `toComp(point, t = time)` and `fromComp`; a third component passes through.
    fn transform_point(
        &mut self,
        h: u32,
        inverse: bool,
        name: &str,
        args: &Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let layer = self.layer_ref(h, span)?;
        let mut point = match args.get(0) {
            Value::Array(a) => self.numbers(a, span)?,
            _ => Vec::new(),
        };
        let (Some(&x), Some(&y)) = (point.first(), point.get(1)) else {
            return Err(type_error(
                format!("{name}() needs a point [x, y] or [x, y, z]"),
                span,
            ));
        };
        let frame = match args.opt(1) {
            Some(t) => {
                let t = to_number(&self.heap, t);
                self.frame_at(&layer, t, span)?
            }
            None => self.now_frame(&layer, span)?,
        };
        self.flush(span)?;
        let affine = self.host.layer_to_comp(&layer, frame);
        self.after_read(span)?;
        // A layer without a transform maps as the identity.
        let [a, b, c, d, e, f] = affine.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let (nx, ny) = if inverse {
            let det = a * d - b * c;
            if det == 0.0 || !det.is_finite() {
                return Err(range_error(
                    format!("{name}(): the layer's transform cannot be inverted"),
                    span,
                ));
            }
            let (px, py) = (x - e, y - f);
            ((d * px - c * py) / det, (a * py - b * px) / det)
        } else {
            (a * x + c * y + e, b * x + d * y + f)
        };
        if let Some(slot) = point.get_mut(0) {
            *slot = nx;
        }
        if let Some(slot) = point.get_mut(1) {
            *slot = ny;
        }
        self.alloc_nums(&point, span)
    }

    fn keys(&mut self, prop: &PropRef, span: Span) -> R<'s, Vec<super::Key>> {
        self.flush(span)?;
        let mut keys = self.host.keys(&prop.layer, &prop.id);
        self.after_read(span)?;
        keys.retain(|k| k.frame.is_finite());
        keys.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        self.spend(keys.len() as u64, span)?;
        Ok(keys)
    }

    fn key_object(
        &mut self,
        prop: &PropRef,
        key: super::Key,
        index: usize,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let fps = self.comp_fps(prop.layer.comp.as_ref(), span)?;
        let pv = self.native_to_ae(&prop.id, prop.layer.comp.as_ref(), key.value, span)?;
        let value = self.expression_value(&prop.id, prop.layer.comp.as_ref(), &pv, span)?;
        self.alloc_object(
            vec![
                (Str::Lit("time"), Value::Num(key.frame / fps)),
                (Str::Lit("value"), value),
                (Str::Lit("index"), Value::Num(index as f64)),
            ],
            span,
        )
    }

    fn prop_method(&mut self, h: u32, atom: Atom, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let prop = self.prop_ref(h, span)?;
        let num = |ev: &Self, i: usize| args.opt(i).map(|v| to_number(&ev.heap, v));
        let time_arg = |ev: &mut Self, i: usize| -> R<'s, f64> {
            match args.opt(i) {
                Some(v) => Ok(to_number(&ev.heap, v)),
                None => ev.time(span),
            }
        };
        match atom {
            Atom::ValueAtTime => {
                let t = time_arg(self, 0)?;
                let pv = self.value_at(&prop, t, span)?;
                self.expression_value(&prop.id, prop.layer.comp.as_ref(), &pv, span)
            }
            Atom::VelocityAtTime | Atom::Velocity => {
                let t = time_arg(self, 0)?;
                let (v, scalar) = self.velocity(&prop, t, span)?;
                self.shaped(scalar, &v, span)
            }
            Atom::SpeedAtTime | Atom::Speed => {
                let t = time_arg(self, 0)?;
                let (v, _) = self.velocity(&prop, t, span)?;
                Ok(Value::Num(v.iter().map(|x| x * x).sum::<f64>().sqrt()))
            }
            Atom::NumKeys => Ok(Value::Num(self.keys(&prop, span)?.len() as f64)),
            Atom::Key => {
                let keys = self.keys(&prop, span)?;
                let n = keys.len();
                let i = num(self, 0).unwrap_or(f64::NAN);
                let Some(key) = array_index(i - 1.0)
                    .filter(|_| i >= 1.0)
                    .and_then(|k| keys.into_iter().nth(k))
                else {
                    return Err(range_error(
                        format!(
                            "key index {} is out of range: the property has {n} keys",
                            number_to_string(i)
                        ),
                        span,
                    ));
                };
                self.key_object(&prop, key, i as usize, span)
            }
            Atom::NearestKey => {
                let t = time_arg(self, 0)?;
                let frame = self.frame_at(&prop.layer, t, span)?;
                let keys = self.keys(&prop, span)?;
                let mut best: Option<(usize, f64)> = None;
                for (i, k) in keys.iter().enumerate() {
                    let d = (k.frame - frame).abs();
                    if best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((i, d));
                    }
                }
                let Some((i, _)) = best else {
                    return Err(range_error("the property has no keyframes", span));
                };
                let Some(key) = keys.into_iter().nth(i) else {
                    return Err(range_error("the property has no keyframes", span));
                };
                self.key_object(&prop, key, i + 1, span)
            }
            Atom::Wiggle => self.wiggle(&prop, args, span),
            Atom::LoopOut => self.loop_value(&prop, true, false, args, span),
            Atom::LoopIn => self.loop_value(&prop, false, false, args, span),
            Atom::LoopOutDuration => self.loop_value(&prop, true, true, args, span),
            Atom::LoopInDuration => self.loop_value(&prop, false, true, args, span),
            Atom::Smooth => {
                let width = num(self, 0).unwrap_or(0.2);
                let samples = num(self, 1).unwrap_or(5.0);
                let samples = if samples.is_nan() {
                    1.0
                } else {
                    samples.trunc().clamp(1.0, MAX_SMOOTH_SAMPLES)
                } as usize;
                let t = time_arg(self, 2)?;
                if samples == 1 {
                    let pv = self.value_at(&prop, t, span)?;
                    return self.expression_value(&prop.id, prop.layer.comp.as_ref(), &pv, span);
                }
                let mut sum: Vec<f64> = Vec::new();
                let mut scalar = true;
                for i in 0..samples {
                    let ti = t - width / 2.0 + width * i as f64 / (samples - 1) as f64;
                    let pv = self.value_at(&prop, ti, span)?;
                    scalar = is_scalar(&pv);
                    let v = self.numeric(&pv, "smooth()", span)?;
                    sum = zip_padded(&sum, &v, |a, b| a + b);
                }
                let avg: Vec<f64> = sum.iter().map(|x| x / samples as f64).collect();
                self.shaped(scalar, &avg, span)
            }
            _ => Err(type_error(
                format!("{} is not a function", atom.name()),
                span,
            )),
        }
    }

    /// The velocity per second at `t`: a central difference over a sixteenth of a frame.
    fn velocity(&mut self, prop: &PropRef, t: f64, span: Span) -> R<'s, (Vec<f64>, bool)> {
        let fps = self.comp_fps(prop.layer.comp.as_ref(), span)?;
        let h = 1.0 / (fps * 16.0);
        let before = self.value_at(prop, t - h, span)?;
        let after = self.value_at(prop, t + h, span)?;
        let a = self.numeric(&before, "velocityAtTime()", span)?;
        let b = self.numeric(&after, "velocityAtTime()", span)?;
        Ok((
            zip_padded(&b, &a, |q, p| (q - p) / (2.0 * h)),
            is_scalar(&after),
        ))
    }

    /// `wiggle(freq, amp, octaves = 1, amp_mult = 0.5, t = time)`: the value at `t` plus, per
    /// component `i`, `sum_k amp * amp_mult^k * noise1d(seed_ik, t * freq * 2^k + phase_ik)`.
    /// The seed comes from the layer, the property, `seedRandom` and the component, so the
    /// result is a pure function of `t`.
    fn wiggle(&mut self, prop: &PropRef, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let num = |ev: &Self, i: usize| args.opt(i).map(|v| to_number(&ev.heap, v));
        let (Some(freq), Some(amp)) = (num(self, 0), num(self, 1)) else {
            return Err(type_error(
                "wiggle() needs a frequency and an amplitude",
                span,
            ));
        };
        let octaves = match num(self, 2) {
            Some(o) if !o.is_nan() => o.trunc().clamp(1.0, 10.0) as u32,
            _ => 1,
        };
        let mult = num(self, 3).unwrap_or(0.5);
        let (t, base) = match num(self, 4) {
            Some(t) => (t, self.value_at(prop, t, span)?),
            None => (self.time(span)?, self.current(prop, span)?),
        };
        let mut comps = self.numeric(&base, "wiggle()", span)?;
        self.spend(u64::from(octaves) * comps.len() as u64, span)?;
        let seed = noise::combine(self.seed_of(prop), seed_bits(self.rand.seed));
        let x = t * freq;
        for (i, c) in comps.iter_mut().enumerate() {
            let component = noise::combine(seed, i as u64);
            let (mut scale, mut octave_x, mut sum) = (amp, x, 0.0);
            for k in 0..octaves {
                let s = noise::combine(component, u64::from(k));
                let phase = noise::unit(noise::mix(s ^ 0xA5A5_A5A5_A5A5_A5A5));
                sum += scale * noise::noise1d(s, octave_x + phase);
                scale *= mult;
                octave_x *= 2.0;
            }
            *c += sum;
        }
        self.shaped(is_scalar(&base), &comps, span)
    }

    /// `loopOut`, `loopIn`, `loopOutDuration` and `loopInDuration` over the property's keys.
    fn loop_value(
        &mut self,
        prop: &PropRef,
        out: bool,
        by_duration: bool,
        args: &Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let fname = match (out, by_duration) {
            (true, false) => "loopOut",
            (false, false) => "loopIn",
            (true, true) => "loopOutDuration",
            (false, true) => "loopInDuration",
        };
        let kind = match args.opt(0) {
            None => Loop::Cycle,
            Some(Value::Str(s)) => match self.heap.text(s) {
                "cycle" => Loop::Cycle,
                "pingpong" => Loop::PingPong,
                "offset" => Loop::Offset,
                "continue" => Loop::Continue,
                other => {
                    return Err(type_error(
                        format!(
                            "{fname}() type must be \"cycle\", \"pingpong\", \"offset\" or \"continue\", not \"{other}\""
                        ),
                        span,
                    ));
                }
            },
            Some(other) => {
                return Err(type_error(
                    format!("{fname}() type must be a string, not {}", other.type_of()),
                    span,
                ));
            }
        };
        let frames: Vec<f64> = self.keys(prop, span)?.iter().map(|k| k.frame).collect();
        let (Some(&first), Some(&last)) = (frames.first(), frames.last()) else {
            return self.current_value(prop, span);
        };
        let last_i = frames.len() - 1;
        if last_i == 0 {
            return self.current_value(prop, span);
        }
        let amount = args.opt(1).map_or(0.0, |v| to_number(&self.heap, v));
        let amount = if amount.is_nan() { 0.0 } else { amount };
        let (start, end) = if by_duration {
            let fps = self.comp_fps(prop.layer.comp.as_ref(), span)?;
            let span_frames = amount * fps;
            match (out, span_frames > 0.0) {
                (true, true) => ((last - span_frames).max(first), last),
                (false, true) => (first, (first + span_frames).min(last)),
                _ => (first, last),
            }
        } else {
            let n = amount.trunc();
            let all = n <= 0.0 || n >= last_i as f64;
            if out {
                let i = if all { 0 } else { last_i - n as usize };
                (frames.get(i).copied().unwrap_or(first), last)
            } else {
                let i = if all { last_i } else { n as usize };
                (first, frames.get(i).copied().unwrap_or(last))
            }
        };
        let now = self.now_frame(&prop.layer, span)?;
        let length = end - start;
        if (out && now <= end) || (!out && now >= start) || length.is_nan() || length <= 0.0 {
            return self.current_value(prop, span);
        }
        let elapsed = if out { now - end } else { start - now };
        let cycles = (elapsed / length).floor();
        let phase = elapsed - cycles * length;
        let forward = if out { start + phase } else { end - phase };
        let backward = if out { end - phase } else { start + phase };
        let comp = prop.layer.comp.clone();
        match kind {
            Loop::Cycle => {
                let pv = self.sample(prop, forward, span)?;
                self.expression_value(&prop.id, comp.as_ref(), &pv, span)
            }
            Loop::PingPong => {
                let frame = if cycles % 2.0 == 0.0 {
                    backward
                } else {
                    forward
                };
                let pv = self.sample(prop, frame, span)?;
                self.expression_value(&prop.id, comp.as_ref(), &pv, span)
            }
            Loop::Offset => {
                let at = self.sample(prop, forward, span)?;
                let first_value = self.sample(prop, start, span)?;
                let last_value = self.sample(prop, end, span)?;
                let at_n = self.numeric(&at, fname, span)?;
                let a = self.numeric(&first_value, fname, span)?;
                let b = self.numeric(&last_value, fname, span)?;
                let sign = if out { 1.0 } else { -1.0 };
                let shift = zip_padded(&b, &a, |q, p| (q - p) * (cycles + 1.0) * sign);
                let v = zip_padded(&at_n, &shift, |p, q| p + q);
                self.shaped(is_scalar(&at), &v, span)
            }
            Loop::Continue => {
                // The slope at the end key, one-sided from inside the keyed range.
                let step = 1.0 / 16.0;
                let (edge, inner) = if out {
                    (end, end - step)
                } else {
                    (start, start + step)
                };
                let edge_value = self.sample(prop, edge, span)?;
                let inner_value = self.sample(prop, inner, span)?;
                let e = self.numeric(&edge_value, fname, span)?;
                let i = self.numeric(&inner_value, fname, span)?;
                let distance = (now - edge).abs();
                let v = zip_padded(&e, &i, |p, q| p + (p - q) / step * distance);
                self.shaped(is_scalar(&edge_value), &v, span)
            }
        }
    }

    fn current_value(&mut self, prop: &PropRef, span: Span) -> R<'s, Value<'s>> {
        let pv = self.current(prop, span)?;
        self.expression_value(&prop.id, prop.layer.comp.as_ref(), &pv, span)
    }
}
