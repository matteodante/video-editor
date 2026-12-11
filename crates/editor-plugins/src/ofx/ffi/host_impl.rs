//! OpenFX 1.5 Host Suite C implementation (`OfxPropertySuiteV1`, `OfxParameterSuiteV1`,
//! `OfxImageEffectSuiteV1`, `OfxMemorySuiteV1`, `OfxMultiThreadSuiteV1`, `OfxMessageSuiteV1`),
//! plugin lifecycle driver, and built-in reference OpenFX 1.5 test plugins (`org.editor.ofx.gain`,
//! `org.editor.ofx.crasher`).

#![allow(non_upper_case_globals)]

use crate::ofx::ffi::abi::*;
use crate::ofx::ffi::dynlib::OfxDynamicLibrary;
use crate::ofx::params::{OfxParamDescriptor, OfxParamType, OfxParamValue};
use crate::ofx::platform::PlatformGpuNegotiation;
use crate::{OfxGpuSupport, OfxHostError, OfxPluginDescriptor};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_uint, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub const BUILTIN_OFX_GAIN_ID: &str = "org.editor.ofx.gain";
pub const BUILTIN_OFX_CRASHER_ID: &str = "org.editor.ofx.crasher";

#[derive(Clone, Debug)]
enum PropEntry {
    Pointers(Vec<*mut c_void>),
    Strings(Vec<CString>),
    Doubles(Vec<c_double>),
    Ints(Vec<c_int>),
}

/// Rust-backed OpenFX property set passed across FFI as [`OfxPropertySetHandle`].
#[derive(Default)]
pub(crate) struct PropertySet {
    entries: BTreeMap<String, PropEntry>,
}

impl PropertySet {
    fn set_pointer(&mut self, key: &str, index: usize, value: *mut c_void) {
        let entry = self
            .entries
            .entry(key.to_owned())
            .or_insert_with(|| PropEntry::Pointers(Vec::new()));
        if !matches!(entry, PropEntry::Pointers(_)) {
            *entry = PropEntry::Pointers(Vec::new());
        }
        if let PropEntry::Pointers(vec) = entry {
            if vec.len() <= index {
                vec.resize(index + 1, std::ptr::null_mut());
            }
            vec[index] = value;
        }
    }

    fn set_string(&mut self, key: &str, index: usize, value: &str) {
        let cstr = CString::new(value).unwrap_or_default();
        let entry = self
            .entries
            .entry(key.to_owned())
            .or_insert_with(|| PropEntry::Strings(Vec::new()));
        if !matches!(entry, PropEntry::Strings(_)) {
            *entry = PropEntry::Strings(Vec::new());
        }
        if let PropEntry::Strings(vec) = entry {
            if vec.len() <= index {
                vec.resize(index + 1, CString::default());
            }
            vec[index] = cstr;
        }
    }

    fn set_double(&mut self, key: &str, index: usize, value: c_double) {
        let entry = self
            .entries
            .entry(key.to_owned())
            .or_insert_with(|| PropEntry::Doubles(Vec::new()));
        if !matches!(entry, PropEntry::Doubles(_)) {
            *entry = PropEntry::Doubles(Vec::new());
        }
        if let PropEntry::Doubles(vec) = entry {
            if vec.len() <= index {
                vec.resize(index + 1, 0.0);
            }
            vec[index] = value;
        }
    }

    fn set_int(&mut self, key: &str, index: usize, value: c_int) {
        let entry = self
            .entries
            .entry(key.to_owned())
            .or_insert_with(|| PropEntry::Ints(Vec::new()));
        if !matches!(entry, PropEntry::Ints(_)) {
            *entry = PropEntry::Ints(Vec::new());
        }
        if let PropEntry::Ints(vec) = entry {
            if vec.len() <= index {
                vec.resize(index + 1, 0);
            }
            vec[index] = value;
        }
    }

    fn get_pointer(&self, key: &str, index: usize) -> Result<*mut c_void, OfxStatus> {
        match self.entries.get(key) {
            Some(PropEntry::Pointers(v)) => v.get(index).copied().ok_or(kOfxStatErrBadIndex),
            Some(_) => Err(kOfxStatErrValue),
            None => Err(kOfxStatErrUnknown),
        }
    }

    fn get_cstr_ptr(&self, key: &str, index: usize) -> Result<*mut c_char, OfxStatus> {
        match self.entries.get(key) {
            Some(PropEntry::Strings(v)) => v
                .get(index)
                .map(|s| s.as_ptr() as *mut c_char)
                .ok_or(kOfxStatErrBadIndex),
            Some(_) => Err(kOfxStatErrValue),
            None => Err(kOfxStatErrUnknown),
        }
    }

    fn get_string(&self, key: &str, index: usize) -> Option<String> {
        match self.entries.get(key) {
            Some(PropEntry::Strings(v)) => v.get(index).map(|s| s.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    fn get_strings(&self, key: &str) -> Vec<String> {
        match self.entries.get(key) {
            Some(PropEntry::Strings(v)) => {
                v.iter().map(|s| s.to_string_lossy().into_owned()).collect()
            }
            _ => Vec::new(),
        }
    }

    fn get_double(&self, key: &str, index: usize) -> Result<c_double, OfxStatus> {
        match self.entries.get(key) {
            Some(PropEntry::Doubles(v)) => v.get(index).copied().ok_or(kOfxStatErrBadIndex),
            Some(PropEntry::Ints(v)) => v
                .get(index)
                .map(|&x| f64::from(x))
                .ok_or(kOfxStatErrBadIndex),
            Some(_) => Err(kOfxStatErrValue),
            None => Err(kOfxStatErrUnknown),
        }
    }

    fn get_int(&self, key: &str, index: usize) -> Result<c_int, OfxStatus> {
        match self.entries.get(key) {
            Some(PropEntry::Ints(v)) => v.get(index).copied().ok_or(kOfxStatErrBadIndex),
            Some(PropEntry::Doubles(v)) => {
                v.get(index).map(|&x| x as c_int).ok_or(kOfxStatErrBadIndex)
            }
            Some(_) => Err(kOfxStatErrValue),
            None => Err(kOfxStatErrUnknown),
        }
    }

    fn dimension(&self, key: &str) -> usize {
        match self.entries.get(key) {
            Some(PropEntry::Pointers(v)) => v.len(),
            Some(PropEntry::Strings(v)) => v.len(),
            Some(PropEntry::Doubles(v)) => v.len(),
            Some(PropEntry::Ints(v)) => v.len(),
            None => 0,
        }
    }

    fn reset(&mut self, key: &str) {
        self.entries.remove(key);
    }

    fn as_handle(&mut self) -> OfxPropertySetHandle {
        (self as *mut PropertySet).cast::<OfxPropertySetStruct>()
    }
}

struct ParamRecord {
    name: String,
    ofx_type: String,
    props: Box<PropertySet>,
    value: Option<OfxParamValue>,
    cached_string: CString,
}

impl ParamRecord {
    fn new(name: String, ofx_type: String) -> Self {
        let mut props = Box::new(PropertySet::default());
        props.set_string(kOfxPropType, 0, "OfxTypeParameter");
        props.set_string(kOfxPropName, 0, &name);
        props.set_string(kOfxPropLabel, 0, &name);
        props.set_string(kOfxParamPropScriptName, 0, &name);
        props.set_string(kOfxParamPropType, 0, &ofx_type);
        props.set_int(kOfxParamPropAnimates, 0, 1);
        props.set_int(kOfxParamPropEnabled, 0, 1);
        props.set_int(kOfxParamPropSecret, 0, 0);
        Self {
            name,
            ofx_type,
            props,
            value: None,
            cached_string: CString::default(),
        }
    }

    fn default_value(&self) -> Option<OfxParamValue> {
        match OfxParamType::from_ofx_type(&self.ofx_type)? {
            OfxParamType::Double => Some(OfxParamValue::Double(
                self.props
                    .get_double(kOfxParamPropDefault, 0)
                    .unwrap_or(0.0),
            )),
            OfxParamType::Int => Some(OfxParamValue::Int(
                self.props.get_int(kOfxParamPropDefault, 0).unwrap_or(0),
            )),
            OfxParamType::Boolean => Some(OfxParamValue::Boolean(
                self.props.get_int(kOfxParamPropDefault, 0).unwrap_or(0) != 0,
            )),
            OfxParamType::Rgba => Some(OfxParamValue::Rgba([
                self.props
                    .get_double(kOfxParamPropDefault, 0)
                    .unwrap_or(1.0),
                self.props
                    .get_double(kOfxParamPropDefault, 1)
                    .unwrap_or(1.0),
                self.props
                    .get_double(kOfxParamPropDefault, 2)
                    .unwrap_or(1.0),
                self.props
                    .get_double(kOfxParamPropDefault, 3)
                    .unwrap_or(1.0),
            ])),
            OfxParamType::Rgb => Some(OfxParamValue::Rgb([
                self.props
                    .get_double(kOfxParamPropDefault, 0)
                    .unwrap_or(1.0),
                self.props
                    .get_double(kOfxParamPropDefault, 1)
                    .unwrap_or(1.0),
                self.props
                    .get_double(kOfxParamPropDefault, 2)
                    .unwrap_or(1.0),
            ])),
            OfxParamType::Double2D => Some(OfxParamValue::Double2D([
                self.props
                    .get_double(kOfxParamPropDefault, 0)
                    .unwrap_or(0.0),
                self.props
                    .get_double(kOfxParamPropDefault, 1)
                    .unwrap_or(0.0),
            ])),
            OfxParamType::Choice => Some(OfxParamValue::Choice(
                self.props.get_int(kOfxParamPropDefault, 0).unwrap_or(0),
            )),
            OfxParamType::String => Some(OfxParamValue::String(
                self.props
                    .get_string(kOfxParamPropDefault, 0)
                    .unwrap_or_default(),
            )),
            OfxParamType::Group => None,
        }
    }

    fn effective_value(&self) -> Option<OfxParamValue> {
        self.value.clone().or_else(|| self.default_value())
    }

    fn to_descriptor(&self) -> Option<OfxParamDescriptor> {
        let param_type = OfxParamType::from_ofx_type(&self.ofx_type)?;
        let label = self
            .props
            .get_string(kOfxPropLabel, 0)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.name.clone());
        let script_name = self
            .props
            .get_string(kOfxParamPropScriptName, 0)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.name.clone());
        let hint = self
            .props
            .get_string(kOfxParamPropHint, 0)
            .unwrap_or_default();
        let parent_group = self
            .props
            .get_string(kOfxParamPropParent, 0)
            .filter(|s| !s.is_empty());
        let choices = self.props.get_strings(kOfxParamPropChoiceOption);
        let animatable = self.props.get_int(kOfxParamPropAnimates, 0).unwrap_or(1) != 0;
        let secret = self.props.get_int(kOfxParamPropSecret, 0).unwrap_or(0) != 0;
        let enabled = self.props.get_int(kOfxParamPropEnabled, 0).unwrap_or(1) != 0;
        Some(OfxParamDescriptor {
            name: self.name.clone(),
            label,
            script_name,
            hint,
            param_type,
            parent_group,
            default_value: self.default_value(),
            min: self.props.get_double(kOfxParamPropMin, 0).ok(),
            max: self.props.get_double(kOfxParamPropMax, 0).ok(),
            display_min: self.props.get_double(kOfxParamPropDisplayMin, 0).ok(),
            display_max: self.props.get_double(kOfxParamPropDisplayMax, 0).ok(),
            increment: self.props.get_double(kOfxParamPropIncrement, 0).ok(),
            choices,
            animatable,
            secret,
            enabled,
        })
    }
}

struct ParamSet {
    props: Box<PropertySet>,
    order: Vec<String>,
    params: BTreeMap<String, Box<ParamRecord>>,
}

impl ParamSet {
    fn new() -> Self {
        let mut props = Box::new(PropertySet::default());
        props.set_string(kOfxPropType, 0, "OfxTypeParameterSet");
        Self {
            props,
            order: Vec::new(),
            params: BTreeMap::new(),
        }
    }

    fn define(&mut self, name: &str, ofx_type: &str) -> &mut ParamRecord {
        self.params
            .entry(name.to_owned())
            .or_insert_with(|| {
                self.order.push(name.to_owned());
                Box::new(ParamRecord::new(name.to_owned(), ofx_type.to_owned()))
            })
            .as_mut()
    }

    fn as_handle(&mut self) -> OfxParamSetHandle {
        (self as *mut ParamSet).cast::<OfxParamSetStruct>()
    }
}

struct ActiveFrameBinding {
    width: u32,
    height: u32,
    input_ptr: *const f32,
    output_ptr: *mut f32,
}

struct ClipRecord {
    name: String,
    props: Box<PropertySet>,
    is_output: bool,
    frame_binding: *const ActiveFrameBinding,
}

impl ClipRecord {
    fn new(name: &str) -> Self {
        let is_output = name == kOfxImageEffectOutputClipName;
        let mut props = Box::new(PropertySet::default());
        props.set_string(kOfxPropType, 0, "OfxTypeClip");
        props.set_string(kOfxPropName, 0, name);
        props.set_int(kOfxImageClipPropConnected, 0, 1);
        props.set_int(kOfxImageClipPropOptional, 0, 0);
        props.set_string(kOfxImageEffectPropComponents, 0, kOfxImageComponentRGBA);
        props.set_string(kOfxImageEffectPropPixelDepth, 0, kOfxBitDepthFloat);
        props.set_string(
            kOfxImageEffectPropPreMultiplication,
            0,
            kOfxImageUnPreMultiplied,
        );
        props.set_string(kOfxImageClipPropFieldOrder, 0, kOfxImageFieldNone);
        props.set_double(kOfxImageClipPropFrameRate, 0, 30.0);
        props.set_double(kOfxImageClipPropFrameRange, 0, 0.0);
        props.set_double(kOfxImageClipPropFrameRange, 1, 10_000.0);
        props.set_double(kOfxImagePropPixelAspectRatio, 0, 1.0);
        Self {
            name: name.to_owned(),
            props,
            is_output,
            frame_binding: std::ptr::null(),
        }
    }
}

struct ImageEffectHandle {
    props: Box<PropertySet>,
    param_set: Box<ParamSet>,
    clips: BTreeMap<String, Box<ClipRecord>>,
    frame_binding: Box<ActiveFrameBinding>,
}

impl ImageEffectHandle {
    fn new(context: &str) -> Self {
        let mut props = Box::new(PropertySet::default());
        props.set_string(kOfxPropType, 0, "OfxTypeImageEffectInstance");
        props.set_string(kOfxImageEffectPropContext, 0, context);
        props.set_double(kOfxImageEffectPropProjectExtent, 0, 1920.0);
        props.set_double(kOfxImageEffectPropProjectExtent, 1, 1080.0);
        props.set_double(kOfxImageEffectPropProjectSize, 0, 1920.0);
        props.set_double(kOfxImageEffectPropProjectSize, 1, 1080.0);
        props.set_double(kOfxImageEffectPropProjectOffset, 0, 0.0);
        props.set_double(kOfxImageEffectPropProjectOffset, 1, 0.0);
        props.set_double(kOfxImageEffectPropProjectPixelAspectRatio, 0, 1.0);
        props.set_double(kOfxImageEffectPropFrameRate, 0, 30.0);
        props.set_int(kOfxPropIsInteractive, 0, 0);
        props.set_pointer(kOfxPropInstanceData, 0, std::ptr::null_mut());
        Self {
            props,
            param_set: Box::new(ParamSet::new()),
            clips: BTreeMap::new(),
            frame_binding: Box::new(ActiveFrameBinding {
                width: 0,
                height: 0,
                input_ptr: std::ptr::null(),
                output_ptr: std::ptr::null_mut(),
            }),
        }
    }

    fn define_clip(&mut self, name: &str) -> &mut ClipRecord {
        let binding_ptr = self.frame_binding.as_ref() as *const ActiveFrameBinding;
        let rec = self.clips.entry(name.to_owned()).or_insert_with(|| {
            let mut c = Box::new(ClipRecord::new(name));
            c.frame_binding = binding_ptr;
            c
        });
        rec.frame_binding = binding_ptr;
        rec.as_mut()
    }

    fn as_handle(&mut self) -> OfxImageEffectHandle {
        (self as *mut ImageEffectHandle).cast::<OfxImageEffectStruct>()
    }
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Caller passes a valid NUL-terminated C string from OpenFX ABI.
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

// ---------------------------------------------------------------------------
// OfxPropertySuiteV1 C callbacks
// ---------------------------------------------------------------------------

unsafe extern "C" fn prop_set_pointer(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: *mut c_void,
) -> OfxStatus {
    if properties.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &mut *properties.cast::<PropertySet>() };
    bag.set_pointer(key, index as usize, value);
    kOfxStatOK
}

unsafe extern "C" fn prop_set_string(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: *const c_char,
) -> OfxStatus {
    if properties.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let val = if value.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned()
    };
    let bag = unsafe { &mut *properties.cast::<PropertySet>() };
    bag.set_string(key, index as usize, &val);
    kOfxStatOK
}

unsafe extern "C" fn prop_set_double(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: c_double,
) -> OfxStatus {
    if properties.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &mut *properties.cast::<PropertySet>() };
    bag.set_double(key, index as usize, value);
    kOfxStatOK
}

unsafe extern "C" fn prop_set_int(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: c_int,
) -> OfxStatus {
    if properties.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &mut *properties.cast::<PropertySet>() };
    bag.set_int(key, index as usize, value);
    kOfxStatOK
}

unsafe extern "C" fn prop_set_pointer_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *const *mut c_void,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let v = unsafe { *value.add(i as usize) };
        let st = unsafe { prop_set_pointer(properties, property, i, v) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_set_string_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *const *const c_char,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let v = unsafe { *value.add(i as usize) };
        let st = unsafe { prop_set_string(properties, property, i, v) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_set_double_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *const c_double,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let v = unsafe { *value.add(i as usize) };
        let st = unsafe { prop_set_double(properties, property, i, v) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_set_int_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *const c_int,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let v = unsafe { *value.add(i as usize) };
        let st = unsafe { prop_set_int(properties, property, i, v) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_get_pointer(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: *mut *mut c_void,
) -> OfxStatus {
    if properties.is_null() || value.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &*properties.cast::<PropertySet>() };
    match bag.get_pointer(key, index as usize) {
        Ok(v) => {
            unsafe { *value = v };
            kOfxStatOK
        }
        Err(st) => st,
    }
}

unsafe extern "C" fn prop_get_string(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: *mut *mut c_char,
) -> OfxStatus {
    if properties.is_null() || value.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &*properties.cast::<PropertySet>() };
    match bag.get_cstr_ptr(key, index as usize) {
        Ok(v) => {
            unsafe { *value = v };
            kOfxStatOK
        }
        Err(st) => st,
    }
}

unsafe extern "C" fn prop_get_double(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: *mut c_double,
) -> OfxStatus {
    if properties.is_null() || value.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &*properties.cast::<PropertySet>() };
    match bag.get_double(key, index as usize) {
        Ok(v) => {
            unsafe { *value = v };
            kOfxStatOK
        }
        Err(st) => st,
    }
}

unsafe extern "C" fn prop_get_int(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    index: c_int,
    value: *mut c_int,
) -> OfxStatus {
    if properties.is_null() || value.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &*properties.cast::<PropertySet>() };
    match bag.get_int(key, index as usize) {
        Ok(v) => {
            unsafe { *value = v };
            kOfxStatOK
        }
        Err(st) => st,
    }
}

unsafe extern "C" fn prop_get_pointer_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *mut *mut c_void,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let st = unsafe { prop_get_pointer(properties, property, i, value.add(i as usize)) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_get_string_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *mut *mut c_char,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let st = unsafe { prop_get_string(properties, property, i, value.add(i as usize)) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_get_double_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *mut c_double,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let st = unsafe { prop_get_double(properties, property, i, value.add(i as usize)) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_get_int_n(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: c_int,
    value: *mut c_int,
) -> OfxStatus {
    if properties.is_null() || count < 0 || (count > 0 && value.is_null()) {
        return kOfxStatErrBadHandle;
    }
    for i in 0..count {
        let st = unsafe { prop_get_int(properties, property, i, value.add(i as usize)) };
        if st != kOfxStatOK {
            return st;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn prop_reset(
    properties: OfxPropertySetHandle,
    property: *const c_char,
) -> OfxStatus {
    if properties.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &mut *properties.cast::<PropertySet>() };
    bag.reset(key);
    kOfxStatOK
}

unsafe extern "C" fn prop_get_dimension(
    properties: OfxPropertySetHandle,
    property: *const c_char,
    count: *mut c_int,
) -> OfxStatus {
    if properties.is_null() || count.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(key) = (unsafe { cstr_to_str(property) }) else {
        return kOfxStatErrUnknown;
    };
    let bag = unsafe { &*properties.cast::<PropertySet>() };
    unsafe { *count = bag.dimension(key) as c_int };
    kOfxStatOK
}

// ---------------------------------------------------------------------------
// OfxParameterSuiteV1 C callbacks
// ---------------------------------------------------------------------------

unsafe extern "C" fn param_define(
    param_set: OfxParamSetHandle,
    param_type: *const c_char,
    name: *const c_char,
    property_set: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if param_set.is_null() {
        return kOfxStatErrBadHandle;
    }
    let (Some(ty), Some(pname)) = (unsafe { cstr_to_str(param_type) }, unsafe {
        cstr_to_str(name)
    }) else {
        return kOfxStatErrValue;
    };
    let ps = unsafe { &mut *param_set.cast::<ParamSet>() };
    let rec = ps.define(pname, ty);
    if !property_set.is_null() {
        unsafe { *property_set = rec.props.as_handle() };
    }
    kOfxStatOK
}

unsafe extern "C" fn param_get_handle(
    param_set: OfxParamSetHandle,
    name: *const c_char,
    param: *mut OfxParamHandle,
    property_set: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if param_set.is_null() || param.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(pname) = (unsafe { cstr_to_str(name) }) else {
        return kOfxStatErrUnknown;
    };
    let ps = unsafe { &mut *param_set.cast::<ParamSet>() };
    let Some(rec) = ps.params.get_mut(pname) else {
        return kOfxStatErrUnknown;
    };
    unsafe {
        *param = (rec.as_mut() as *mut ParamRecord).cast::<OfxParamStruct>();
        if !property_set.is_null() {
            *property_set = rec.props.as_handle();
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn param_set_get_property_set(
    param_set: OfxParamSetHandle,
    prop_handle: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if param_set.is_null() || prop_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let ps = unsafe { &mut *param_set.cast::<ParamSet>() };
    unsafe { *prop_handle = ps.props.as_handle() };
    kOfxStatOK
}

unsafe extern "C" fn param_get_property_set(
    param: OfxParamHandle,
    prop_handle: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if param.is_null() || prop_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let rec = unsafe { &mut *param.cast::<ParamRecord>() };
    unsafe { *prop_handle = rec.props.as_handle() };
    kOfxStatOK
}

unsafe fn write_param_value_out(
    rec: &mut ParamRecord,
    out0: *mut c_void,
    out1: *mut c_void,
    out2: *mut c_void,
    out3: *mut c_void,
) -> OfxStatus {
    let Some(val) = rec.effective_value() else {
        return kOfxStatErrUnsupported;
    };
    match val {
        OfxParamValue::Double(v) => {
            if out0.is_null() {
                return kOfxStatErrBadHandle;
            }
            unsafe { *out0.cast::<c_double>() = v };
        }
        OfxParamValue::Int(v) | OfxParamValue::Choice(v) => {
            if out0.is_null() {
                return kOfxStatErrBadHandle;
            }
            unsafe { *out0.cast::<c_int>() = v };
        }
        OfxParamValue::Boolean(b) => {
            if out0.is_null() {
                return kOfxStatErrBadHandle;
            }
            unsafe { *out0.cast::<c_int>() = if b { 1 } else { 0 } };
        }
        OfxParamValue::Double2D([x, y]) => {
            if out0.is_null() || out1.is_null() {
                return kOfxStatErrBadHandle;
            }
            unsafe {
                *out0.cast::<c_double>() = x;
                *out1.cast::<c_double>() = y;
            }
        }
        OfxParamValue::Rgb([r, g, b]) => {
            if out0.is_null() || out1.is_null() || out2.is_null() {
                return kOfxStatErrBadHandle;
            }
            unsafe {
                *out0.cast::<c_double>() = r;
                *out1.cast::<c_double>() = g;
                *out2.cast::<c_double>() = b;
            }
        }
        OfxParamValue::Rgba([r, g, b, a]) => {
            if out0.is_null() || out1.is_null() || out2.is_null() || out3.is_null() {
                return kOfxStatErrBadHandle;
            }
            unsafe {
                *out0.cast::<c_double>() = r;
                *out1.cast::<c_double>() = g;
                *out2.cast::<c_double>() = b;
                *out3.cast::<c_double>() = a;
            }
        }
        OfxParamValue::String(s) => {
            if out0.is_null() {
                return kOfxStatErrBadHandle;
            }
            rec.cached_string = CString::new(s).unwrap_or_default();
            unsafe { *out0.cast::<*mut c_char>() = rec.cached_string.as_ptr() as *mut c_char };
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn param_get_value(
    param_handle: OfxParamHandle,
    out0: *mut c_void,
    out1: *mut c_void,
    out2: *mut c_void,
    out3: *mut c_void,
) -> OfxStatus {
    if param_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let rec = unsafe { &mut *param_handle.cast::<ParamRecord>() };
    unsafe { write_param_value_out(rec, out0, out1, out2, out3) }
}

unsafe extern "C" fn param_get_value_at_time(
    param_handle: OfxParamHandle,
    _time: OfxTime,
    out0: *mut c_void,
    out1: *mut c_void,
    out2: *mut c_void,
    out3: *mut c_void,
) -> OfxStatus {
    unsafe { param_get_value(param_handle, out0, out1, out2, out3) }
}

unsafe extern "C" fn param_get_derivative(
    _param_handle: OfxParamHandle,
    _time: OfxTime,
    _out0: *mut c_void,
    _out1: *mut c_void,
    _out2: *mut c_void,
    _out3: *mut c_void,
) -> OfxStatus {
    kOfxStatErrUnsupported
}

unsafe extern "C" fn param_get_integral(
    _param_handle: OfxParamHandle,
    _time1: OfxTime,
    _time2: OfxTime,
    _out0: *mut c_void,
    _out1: *mut c_void,
    _out2: *mut c_void,
    _out3: *mut c_void,
) -> OfxStatus {
    kOfxStatErrUnsupported
}

unsafe extern "C" fn param_set_value(
    _param_handle: OfxParamHandle,
    _in0: *const c_void,
    _in1: *const c_void,
    _in2: *const c_void,
    _in3: *const c_void,
) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn param_set_value_at_time(
    _param_handle: OfxParamHandle,
    _time: OfxTime,
    _in0: *const c_void,
    _in1: *const c_void,
    _in2: *const c_void,
    _in3: *const c_void,
) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn param_get_num_keys(
    _param_handle: OfxParamHandle,
    number_of_keys: *mut c_uint,
) -> OfxStatus {
    if !number_of_keys.is_null() {
        unsafe { *number_of_keys = 0 };
    }
    kOfxStatOK
}

unsafe extern "C" fn param_get_key_time(
    _param_handle: OfxParamHandle,
    _nth_key: c_uint,
    _time: *mut OfxTime,
) -> OfxStatus {
    kOfxStatErrBadIndex
}

unsafe extern "C" fn param_get_key_index(
    _param_handle: OfxParamHandle,
    _time: OfxTime,
    _direction: c_int,
    index: *mut c_int,
) -> OfxStatus {
    if !index.is_null() {
        unsafe { *index = -1 };
    }
    kOfxStatFailed
}

unsafe extern "C" fn param_delete_key(_param_handle: OfxParamHandle, _time: OfxTime) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn param_delete_all_keys(_param_handle: OfxParamHandle) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn param_copy(
    _param_to: OfxParamHandle,
    _param_from: OfxParamHandle,
    _dst_offset: OfxTime,
    _frame_range: *const OfxRangeD,
) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn param_edit_begin(
    _param_set: OfxParamSetHandle,
    _name: *const c_char,
) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn param_edit_end(_param_set: OfxParamSetHandle) -> OfxStatus {
    kOfxStatOK
}

// ---------------------------------------------------------------------------
// OfxImageEffectSuiteV1 C callbacks
// ---------------------------------------------------------------------------

unsafe extern "C" fn effect_get_property_set(
    image_effect: OfxImageEffectHandle,
    prop_handle: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if image_effect.is_null() || prop_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let effect = unsafe { &mut *image_effect.cast::<ImageEffectHandle>() };
    unsafe { *prop_handle = effect.props.as_handle() };
    kOfxStatOK
}

unsafe extern "C" fn effect_get_param_set(
    image_effect: OfxImageEffectHandle,
    param_set: *mut OfxParamSetHandle,
) -> OfxStatus {
    if image_effect.is_null() || param_set.is_null() {
        return kOfxStatErrBadHandle;
    }
    let effect = unsafe { &mut *image_effect.cast::<ImageEffectHandle>() };
    unsafe { *param_set = effect.param_set.as_handle() };
    kOfxStatOK
}

unsafe extern "C" fn clip_define(
    image_effect: OfxImageEffectHandle,
    name: *const c_char,
    property_set: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if image_effect.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(cname) = (unsafe { cstr_to_str(name) }) else {
        return kOfxStatErrValue;
    };
    let effect = unsafe { &mut *image_effect.cast::<ImageEffectHandle>() };
    let clip = effect.define_clip(cname);
    if !property_set.is_null() {
        unsafe { *property_set = clip.props.as_handle() };
    }
    kOfxStatOK
}

unsafe extern "C" fn clip_get_handle(
    image_effect: OfxImageEffectHandle,
    name: *const c_char,
    clip: *mut OfxImageClipHandle,
    property_set: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if image_effect.is_null() || clip.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(cname) = (unsafe { cstr_to_str(name) }) else {
        return kOfxStatErrUnknown;
    };
    let effect = unsafe { &mut *image_effect.cast::<ImageEffectHandle>() };
    let rec = effect.define_clip(cname);
    unsafe {
        *clip = (rec as *mut ClipRecord).cast::<OfxImageClipStruct>();
        if !property_set.is_null() {
            *property_set = rec.props.as_handle();
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn clip_get_property_set(
    clip: OfxImageClipHandle,
    prop_handle: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if clip.is_null() || prop_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let rec = unsafe { &mut *clip.cast::<ClipRecord>() };
    unsafe { *prop_handle = rec.props.as_handle() };
    kOfxStatOK
}

unsafe extern "C" fn clip_get_image(
    clip: OfxImageClipHandle,
    _time: OfxTime,
    _region: *const OfxRectD,
    image_handle: *mut OfxPropertySetHandle,
) -> OfxStatus {
    if clip.is_null() || image_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let rec = unsafe { &*clip.cast::<ClipRecord>() };
    if rec.frame_binding.is_null() {
        return kOfxStatFailed;
    }
    let fb = unsafe { &*rec.frame_binding };
    if fb.width == 0 || fb.height == 0 {
        return kOfxStatFailed;
    }
    let data_ptr = if rec.is_output {
        fb.output_ptr.cast::<c_void>()
    } else {
        fb.input_ptr as *mut c_void
    };
    if data_ptr.is_null() {
        return kOfxStatFailed;
    }

    let mut img = Box::new(PropertySet::default());
    img.set_string(kOfxPropType, 0, "OfxTypeImage");
    img.set_string(kOfxImageEffectPropComponents, 0, kOfxImageComponentRGBA);
    img.set_string(kOfxImageEffectPropPixelDepth, 0, kOfxBitDepthFloat);
    img.set_string(
        kOfxImageEffectPropPreMultiplication,
        0,
        kOfxImageUnPreMultiplied,
    );
    img.set_string(kOfxImagePropField, 0, kOfxImageFieldNone);
    img.set_double(kOfxImagePropPixelAspectRatio, 0, 1.0);
    img.set_string(kOfxImagePropUniqueIdentifier, 0, &rec.name);
    img.set_pointer(kOfxImagePropData, 0, data_ptr);
    img.set_int(kOfxImagePropRowBytes, 0, (fb.width * 16) as c_int);
    img.set_int(kOfxImagePropBounds, 0, 0);
    img.set_int(kOfxImagePropBounds, 1, 0);
    img.set_int(kOfxImagePropBounds, 2, fb.width as c_int);
    img.set_int(kOfxImagePropBounds, 3, fb.height as c_int);
    img.set_int(kOfxImagePropRegionOfDefinition, 0, 0);
    img.set_int(kOfxImagePropRegionOfDefinition, 1, 0);
    img.set_int(kOfxImagePropRegionOfDefinition, 2, fb.width as c_int);
    img.set_int(kOfxImagePropRegionOfDefinition, 3, fb.height as c_int);

    let raw = Box::into_raw(img).cast::<OfxPropertySetStruct>();
    unsafe { *image_handle = raw };
    kOfxStatOK
}

unsafe extern "C" fn clip_release_image(image_handle: OfxPropertySetHandle) -> OfxStatus {
    if image_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    // SAFETY: `image_handle` was created with `Box::into_raw` in `clip_get_image`.
    let _ = unsafe { Box::from_raw(image_handle.cast::<PropertySet>()) };
    kOfxStatOK
}

unsafe extern "C" fn clip_get_rod(
    clip: OfxImageClipHandle,
    _time: OfxTime,
    bounds: *mut OfxRectD,
) -> OfxStatus {
    if clip.is_null() || bounds.is_null() {
        return kOfxStatErrBadHandle;
    }
    let rec = unsafe { &*clip.cast::<ClipRecord>() };
    let (w, h) = if rec.frame_binding.is_null() {
        (1920.0, 1080.0)
    } else {
        let fb = unsafe { &*rec.frame_binding };
        (f64::from(fb.width.max(1)), f64::from(fb.height.max(1)))
    };
    unsafe {
        *bounds = OfxRectD {
            x1: 0.0,
            y1: 0.0,
            x2: w,
            y2: h,
        };
    }
    kOfxStatOK
}

unsafe extern "C" fn effect_abort(_image_effect: OfxImageEffectHandle) -> c_int {
    0
}

struct ImageMemoryBlock {
    buf: Vec<u8>,
}

unsafe extern "C" fn image_memory_alloc(
    _instance_handle: OfxImageEffectHandle,
    n_bytes: usize,
    memory_handle: *mut OfxImageMemoryHandle,
) -> OfxStatus {
    if memory_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let block = Box::new(ImageMemoryBlock {
        buf: vec![0u8; n_bytes.max(1)],
    });
    unsafe { *memory_handle = Box::into_raw(block).cast::<OfxImageMemoryStruct>() };
    kOfxStatOK
}

unsafe extern "C" fn image_memory_free(memory_handle: OfxImageMemoryHandle) -> OfxStatus {
    if memory_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let _ = unsafe { Box::from_raw(memory_handle.cast::<ImageMemoryBlock>()) };
    kOfxStatOK
}

unsafe extern "C" fn image_memory_lock(
    memory_handle: OfxImageMemoryHandle,
    returned_ptr: *mut *mut c_void,
) -> OfxStatus {
    if memory_handle.is_null() || returned_ptr.is_null() {
        return kOfxStatErrBadHandle;
    }
    let block = unsafe { &mut *memory_handle.cast::<ImageMemoryBlock>() };
    unsafe { *returned_ptr = block.buf.as_mut_ptr().cast::<c_void>() };
    kOfxStatOK
}

unsafe extern "C" fn image_memory_unlock(_memory_handle: OfxImageMemoryHandle) -> OfxStatus {
    kOfxStatOK
}

// ---------------------------------------------------------------------------
// OfxMemorySuiteV1 C callbacks (16-byte size-prefixed aligned heap allocator)
// ---------------------------------------------------------------------------

const ALLOC_HEADER_BYTES: usize = 16;

unsafe extern "C" fn memory_alloc(
    _handle: *mut c_void,
    n_bytes: usize,
    allocated_data: *mut *mut c_void,
) -> OfxStatus {
    if allocated_data.is_null() {
        return kOfxStatErrBadHandle;
    }
    let total = match n_bytes.checked_add(ALLOC_HEADER_BYTES) {
        Some(t) => t,
        None => return kOfxStatErrMemory,
    };
    let Ok(layout) = std::alloc::Layout::from_size_align(total, ALLOC_HEADER_BYTES) else {
        return kOfxStatErrMemory;
    };
    let raw = unsafe { std::alloc::alloc_zeroed(layout) };
    if raw.is_null() {
        return kOfxStatErrMemory;
    }
    unsafe {
        *raw.cast::<usize>() = total;
        *allocated_data = raw.add(ALLOC_HEADER_BYTES).cast::<c_void>();
    }
    kOfxStatOK
}

unsafe extern "C" fn memory_free(allocated_data: *mut c_void) -> OfxStatus {
    if allocated_data.is_null() {
        return kOfxStatOK;
    }
    let base = unsafe { allocated_data.cast::<u8>().sub(ALLOC_HEADER_BYTES) };
    let total = unsafe { *base.cast::<usize>() };
    if let Ok(layout) = std::alloc::Layout::from_size_align(total, ALLOC_HEADER_BYTES) {
        unsafe { std::alloc::dealloc(base, layout) };
    }
    kOfxStatOK
}

// ---------------------------------------------------------------------------
// OfxMultiThreadSuiteV1 & OfxMessageSuiteV1 C callbacks
// ---------------------------------------------------------------------------

struct SimpleMutex {
    locked: AtomicBool,
}

unsafe extern "C" fn multi_thread_exec(
    func: Option<OfxThreadFunctionV1>,
    _n_threads: c_uint,
    custom_arg: *mut c_void,
) -> OfxStatus {
    let Some(f) = func else {
        return kOfxStatErrBadHandle;
    };
    // OpenFX 1.5 permits synchronous single-thread execution (`nThreads = 1`) in isolated workers.
    unsafe { f(0, 1, custom_arg) };
    kOfxStatOK
}

unsafe extern "C" fn multi_thread_num_cpus(n_cpus: *mut c_uint) -> OfxStatus {
    if n_cpus.is_null() {
        return kOfxStatErrBadHandle;
    }
    unsafe { *n_cpus = 1 };
    kOfxStatOK
}

unsafe extern "C" fn multi_thread_index(thread_index: *mut c_uint) -> OfxStatus {
    if thread_index.is_null() {
        return kOfxStatErrBadHandle;
    }
    unsafe { *thread_index = 0 };
    kOfxStatOK
}

unsafe extern "C" fn multi_thread_is_spawned() -> c_int {
    0
}

unsafe extern "C" fn mutex_create(mutex: *mut OfxMutexHandle, lock_count: c_int) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    let m = Box::new(SimpleMutex {
        locked: AtomicBool::new(lock_count > 0),
    });
    unsafe { *mutex = Box::into_raw(m).cast::<OfxMutexStruct>() };
    kOfxStatOK
}

unsafe extern "C" fn mutex_destroy(mutex: OfxMutexHandle) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    let _ = unsafe { Box::from_raw(mutex.cast::<SimpleMutex>()) };
    kOfxStatOK
}

unsafe extern "C" fn mutex_lock(mutex: OfxMutexHandle) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    let m = unsafe { &*mutex.cast::<SimpleMutex>() };
    while m
        .locked
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        std::hint::spin_loop();
    }
    kOfxStatOK
}

unsafe extern "C" fn mutex_unlock(mutex: OfxMutexHandle) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    let m = unsafe { &*mutex.cast::<SimpleMutex>() };
    m.locked.store(false, Ordering::Release);
    kOfxStatOK
}

unsafe extern "C" fn mutex_try_lock(mutex: OfxMutexHandle) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    let m = unsafe { &*mutex.cast::<SimpleMutex>() };
    if m.locked
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        kOfxStatOK
    } else {
        kOfxStatFailed
    }
}

unsafe extern "C" fn message_emit(
    _handle: *mut c_void,
    _message_type: *const c_char,
    _message_id: *const c_char,
    _format: *const c_char,
) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn message_set_persistent(
    _handle: *mut c_void,
    _message_type: *const c_char,
    _message_id: *const c_char,
    _format: *const c_char,
) -> OfxStatus {
    kOfxStatOK
}

unsafe extern "C" fn message_clear_persistent(_handle: *mut c_void) -> OfxStatus {
    kOfxStatOK
}

// Immutable static suite tables (plain function-pointer structs, zero mutable global state).
static PROPERTY_SUITE_V1: OfxPropertySuiteV1 = OfxPropertySuiteV1 {
    propSetPointer: prop_set_pointer,
    propSetString: prop_set_string,
    propSetDouble: prop_set_double,
    propSetInt: prop_set_int,
    propSetPointerN: prop_set_pointer_n,
    propSetStringN: prop_set_string_n,
    propSetDoubleN: prop_set_double_n,
    propSetIntN: prop_set_int_n,
    propGetPointer: prop_get_pointer,
    propGetString: prop_get_string,
    propGetDouble: prop_get_double,
    propGetInt: prop_get_int,
    propGetPointerN: prop_get_pointer_n,
    propGetStringN: prop_get_string_n,
    propGetDoubleN: prop_get_double_n,
    propGetIntN: prop_get_int_n,
    propReset: prop_reset,
    propGetDimension: prop_get_dimension,
};

static PARAMETER_SUITE_V1: OfxParameterSuiteV1 = OfxParameterSuiteV1 {
    paramDefine: param_define,
    paramGetHandle: param_get_handle,
    paramSetGetPropertySet: param_set_get_property_set,
    paramGetPropertySet: param_get_property_set,
    paramGetValue: param_get_value,
    paramGetValueAtTime: param_get_value_at_time,
    paramGetDerivative: param_get_derivative,
    paramGetIntegral: param_get_integral,
    paramSetValue: param_set_value,
    paramSetValueAtTime: param_set_value_at_time,
    paramGetNumKeys: param_get_num_keys,
    paramGetKeyTime: param_get_key_time,
    paramGetKeyIndex: param_get_key_index,
    paramDeleteKey: param_delete_key,
    paramDeleteAllKeys: param_delete_all_keys,
    paramCopy: param_copy,
    paramEditBegin: param_edit_begin,
    paramEditEnd: param_edit_end,
};

static IMAGE_EFFECT_SUITE_V1: OfxImageEffectSuiteV1 = OfxImageEffectSuiteV1 {
    getPropertySet: effect_get_property_set,
    getParamSet: effect_get_param_set,
    clipDefine: clip_define,
    clipGetHandle: clip_get_handle,
    clipGetPropertySet: clip_get_property_set,
    clipGetImage: clip_get_image,
    clipReleaseImage: clip_release_image,
    clipGetRegionOfDefinition: clip_get_rod,
    abort: effect_abort,
    imageMemoryAlloc: image_memory_alloc,
    imageMemoryFree: image_memory_free,
    imageMemoryLock: image_memory_lock,
    imageMemoryUnlock: image_memory_unlock,
};

static MEMORY_SUITE_V1: OfxMemorySuiteV1 = OfxMemorySuiteV1 {
    memoryAlloc: memory_alloc,
    memoryFree: memory_free,
};

static MULTI_THREAD_SUITE_V1: OfxMultiThreadSuiteV1 = OfxMultiThreadSuiteV1 {
    multiThread: multi_thread_exec,
    multiThreadNumCPUs: multi_thread_num_cpus,
    multiThreadIndex: multi_thread_index,
    multiThreadIsSpawnedThread: multi_thread_is_spawned,
    mutexCreate: mutex_create,
    mutexDestroy: mutex_destroy,
    mutexLock: mutex_lock,
    mutexUnLock: mutex_unlock,
    mutexTryLock: mutex_try_lock,
};

static MESSAGE_SUITE_V1: OfxMessageSuiteV1 = OfxMessageSuiteV1 {
    message: message_emit,
    setPersistentMessage: message_set_persistent,
    clearPersistentMessage: message_clear_persistent,
};

unsafe extern "C" fn host_fetch_suite(
    _host: OfxPropertySetHandle,
    suite_name: *const c_char,
    suite_version: c_int,
) -> *const c_void {
    let Some(name) = (unsafe { cstr_to_str(suite_name) }) else {
        return std::ptr::null();
    };
    if suite_version != 1 {
        return std::ptr::null();
    }
    match name {
        kOfxPropertySuite => (&PROPERTY_SUITE_V1 as *const OfxPropertySuiteV1).cast::<c_void>(),
        kOfxParameterSuite => (&PARAMETER_SUITE_V1 as *const OfxParameterSuiteV1).cast::<c_void>(),
        kOfxImageEffectSuite => {
            (&IMAGE_EFFECT_SUITE_V1 as *const OfxImageEffectSuiteV1).cast::<c_void>()
        }
        kOfxMemorySuite => (&MEMORY_SUITE_V1 as *const OfxMemorySuiteV1).cast::<c_void>(),
        kOfxMultiThreadSuite => {
            (&MULTI_THREAD_SUITE_V1 as *const OfxMultiThreadSuiteV1).cast::<c_void>()
        }
        kOfxMessageSuite => (&MESSAGE_SUITE_V1 as *const OfxMessageSuiteV1).cast::<c_void>(),
        _ => std::ptr::null(),
    }
}

fn build_host_property_set() -> Box<PropertySet> {
    let gpu = PlatformGpuNegotiation::host_default();
    let mut props = Box::new(PropertySet::default());
    props.set_string(kOfxPropType, 0, "OfxTypeImageEffectHost");
    props.set_string(kOfxPropName, 0, "org.editor.ofx.host");
    props.set_string(kOfxPropLabel, 0, "Video Editor OpenFX 1.5 Host");
    props.set_int(kOfxPropAPIVersion, 0, 1);
    props.set_int(kOfxPropAPIVersion, 1, 5);
    props.set_int(kOfxPropVersion, 0, 2);
    props.set_int(kOfxPropVersion, 1, 1);
    props.set_int(kOfxPropVersion, 2, 0);
    props.set_string(kOfxPropVersionLabel, 0, "2.1.0");
    props.set_pointer(kOfxPropHostOSHandle, 0, std::ptr::null_mut());
    props.set_string(
        "OfxImageEffectHostPropNativeOrigin",
        0,
        "OfxHostNativeOriginBottomLeft",
    );
    props.set_int("OfxImageEffectHostPropIsBackground", 0, 0);
    props.set_int(kOfxImageEffectPropSupportsOverlays, 0, 0);
    props.set_int(kOfxImageEffectPropSupportsMultiResolution, 0, 1);
    props.set_int(kOfxImageEffectPropSupportsTiles, 0, 0);
    props.set_int(kOfxImageEffectPropTemporalClipAccess, 0, 0);
    props.set_int(kOfxImageEffectPropSupportsMultipleClipDepths, 0, 0);
    props.set_int(kOfxImageEffectPropSupportsMultipleClipPARs, 0, 0);
    props.set_int("OfxImageEffectPropSetableFrameRate", 0, 0);
    props.set_int("OfxImageEffectPropSetableFielding", 0, 0);
    props.set_int(kOfxImageEffectPropSequentialRender, 0, 0);
    props.set_int("OfxParamHostPropSupportsCustomInteract", 0, 0);
    props.set_int(kOfxParamHostPropSupportsCustomAnimation, 0, 0);
    props.set_int(kOfxParamHostPropSupportsStringAnimation, 0, 1);
    props.set_int(kOfxParamHostPropSupportsBooleanAnimation, 0, 1);
    props.set_int(kOfxParamHostPropSupportsChoiceAnimation, 0, 1);
    props.set_int(kOfxParamHostPropMaxParameters, 0, -1);
    props.set_int(kOfxParamHostPropMaxPages, 0, 0);
    props.set_int(kOfxParamHostPropPageRowColumnCount, 0, 0);
    props.set_int(kOfxParamHostPropPageRowColumnCount, 1, 0);
    props.set_string(
        kOfxImageEffectPropSupportedComponents,
        0,
        kOfxImageComponentRGBA,
    );
    props.set_string(
        kOfxImageEffectPropSupportedComponents,
        1,
        kOfxImageComponentRGB,
    );
    props.set_string(
        kOfxImageEffectPropSupportedComponents,
        2,
        kOfxImageComponentAlpha,
    );
    props.set_string(
        kOfxImageEffectPropSupportedContexts,
        0,
        kOfxImageEffectContextFilter,
    );
    props.set_string(
        kOfxImageEffectPropSupportedContexts,
        1,
        kOfxImageEffectContextGeneral,
    );
    props.set_string(
        kOfxImageEffectPropSupportedContexts,
        2,
        kOfxImageEffectContextGenerator,
    );
    props.set_string(
        kOfxImageEffectPropSupportedContexts,
        3,
        kOfxImageEffectContextTransition,
    );
    props.set_string(
        kOfxImageEffectPropSupportedPixelDepths,
        0,
        kOfxBitDepthFloat,
    );
    props.set_string(
        kOfxImageEffectPropSupportedPixelDepths,
        1,
        kOfxBitDepthShort,
    );
    props.set_string(kOfxImageEffectPropSupportedPixelDepths, 2, kOfxBitDepthByte);
    props.set_string(
        kOfxImageEffectPropMetalRenderSupported,
        0,
        if gpu.metal_supported { "true" } else { "false" },
    );
    props.set_string(
        kOfxImageEffectPropCudaRenderSupported,
        0,
        if gpu.cuda_supported { "true" } else { "false" },
    );
    props.set_string(
        kOfxImageEffectPropOpenCLRenderSupported,
        0,
        if gpu.opencl_supported {
            "true"
        } else {
            "false"
        },
    );
    props.set_string(
        kOfxImageEffectPropOpenGLRenderSupported,
        0,
        if gpu.opengl_supported {
            "true"
        } else {
            "false"
        },
    );
    props
}

fn parse_gpu_flag(props: &PropertySet, key: &str) -> bool {
    if let Some(s) = props.get_string(key, 0) {
        return s.eq_ignore_ascii_case("true") || s == "1";
    }
    props.get_int(key, 0).unwrap_or(0) != 0
}

fn call_action(
    entry: OfxPluginEntryPoint,
    action: &str,
    handle: *const c_void,
    in_args: Option<&mut PropertySet>,
    out_args: Option<&mut PropertySet>,
) -> OfxStatus {
    let Ok(c_action) = CString::new(action) else {
        return kOfxStatErrValue;
    };
    let in_ptr = in_args.map_or(std::ptr::null_mut(), PropertySet::as_handle);
    let out_ptr = out_args.map_or(std::ptr::null_mut(), PropertySet::as_handle);
    // SAFETY: `c_action` is NUL-terminated; handles belong to this host for the duration of the call.
    unsafe { entry(c_action.as_ptr(), handle, in_ptr, out_ptr) }
}

fn status_ok_or_default(st: OfxStatus) -> bool {
    st == kOfxStatOK || st == kOfxStatReplyDefault
}

/// Live OpenFX 1.5 plugin instance hosted inside `editor-ofx-worker`.
pub struct LiveOfxPlugin {
    _lib: Option<OfxDynamicLibrary>,
    _host_props: Box<PropertySet>,
    _host: Box<OfxHost>,
    entry: OfxPluginEntryPoint,
    effect: Box<ImageEffectHandle>,
    descriptor: OfxPluginDescriptor,
    sequence_started: bool,
}

impl LiveOfxPlugin {
    /// Instantiates either a built-in reference OpenFX 1.5 plugin or an external `.ofx` binary.
    pub fn load(plugin_id: &str, bundle_path: Option<&Path>) -> Result<Self, OfxHostError> {
        if plugin_id == BUILTIN_OFX_GAIN_ID {
            let plugin = builtin_gain_plugin_struct();
            return Self::from_raw_plugin(None, plugin, String::new());
        }
        if plugin_id == BUILTIN_OFX_CRASHER_ID {
            let plugin = builtin_crasher_plugin_struct();
            return Self::from_raw_plugin(None, plugin, String::new());
        }

        let path = bundle_path.ok_or_else(|| {
            OfxHostError::InvalidPlugin(format!(
                "missing bundle path for OpenFX plugin `{plugin_id}`"
            ))
        })?;
        let lib = OfxDynamicLibrary::open(path)?;
        let count = lib.plugin_count();
        for idx in 0..count {
            let Some(ptr) = lib.plugin_ptr(idx) else {
                continue;
            };
            // SAFETY: `ptr` points to a valid `OfxPlugin` owned by `lib`.
            let raw = unsafe { &*ptr };
            let id = unsafe { cstr_to_str(raw.pluginIdentifier) }.unwrap_or("");
            if id == plugin_id {
                let copy = OfxPlugin {
                    pluginApi: raw.pluginApi,
                    apiVersion: raw.apiVersion,
                    pluginIdentifier: raw.pluginIdentifier,
                    pluginVersionMajor: raw.pluginVersionMajor,
                    pluginVersionMinor: raw.pluginVersionMinor,
                    setHost: raw.setHost,
                    mainEntry: raw.mainEntry,
                };
                return Self::from_raw_plugin(Some(lib), copy, path.to_string_lossy().into_owned());
            }
        }
        Err(OfxHostError::InvalidPlugin(format!(
            "plugin `{plugin_id}` not found in {}",
            path.display()
        )))
    }

    fn from_raw_plugin(
        lib: Option<OfxDynamicLibrary>,
        plugin: OfxPlugin,
        bundle_path: String,
    ) -> Result<Self, OfxHostError> {
        let api = unsafe { cstr_to_str(plugin.pluginApi) }.unwrap_or("");
        if api != kOfxImageEffectPluginApi {
            return Err(OfxHostError::InvalidPlugin(format!(
                "unsupported OpenFX plugin API `{api}`"
            )));
        }
        let id = unsafe { cstr_to_str(plugin.pluginIdentifier) }
            .unwrap_or("unknown")
            .to_owned();
        let entry = plugin.mainEntry.ok_or_else(|| {
            OfxHostError::InvalidPlugin(format!("OpenFX plugin `{id}` has null mainEntry"))
        })?;

        let mut host_props = build_host_property_set();
        let mut host = Box::new(OfxHost {
            host: host_props.as_handle(),
            fetchSuite: Some(host_fetch_suite),
        });
        if let Some(set_host) = plugin.setHost {
            // SAFETY: `host` stays boxed at a stable heap address for the lifetime of `LiveOfxPlugin`.
            unsafe { set_host(host.as_mut() as *mut OfxHost) };
        }

        let load_st = call_action(entry, kOfxActionLoad, std::ptr::null(), None, None);
        if !status_ok_or_default(load_st) {
            return Err(OfxHostError::ActionFailed {
                action: kOfxActionLoad.to_owned(),
                status: load_st,
            });
        }

        let mut effect = Box::new(ImageEffectHandle::new(kOfxImageEffectContextFilter));
        let desc_st = call_action(
            entry,
            kOfxActionDescribe,
            effect.as_handle().cast::<c_void>(),
            None,
            None,
        );
        if !status_ok_or_default(desc_st) {
            let _ = call_action(entry, kOfxActionUnload, std::ptr::null(), None, None);
            return Err(OfxHostError::ActionFailed {
                action: kOfxActionDescribe.to_owned(),
                status: desc_st,
            });
        }

        let supported_contexts = effect
            .props
            .get_strings(kOfxImageEffectPropSupportedContexts);
        let preferred_context = if supported_contexts
            .iter()
            .any(|c| c == kOfxImageEffectContextFilter)
        {
            kOfxImageEffectContextFilter
        } else if supported_contexts
            .iter()
            .any(|c| c == kOfxImageEffectContextGeneral)
        {
            kOfxImageEffectContextGeneral
        } else if let Some(first) = supported_contexts.first() {
            first.as_str()
        } else {
            kOfxImageEffectContextFilter
        };

        effect
            .props
            .set_string(kOfxImageEffectPropContext, 0, preferred_context);
        let mut ctx_in = PropertySet::default();
        ctx_in.set_string(kOfxImageEffectPropContext, 0, preferred_context);
        let dic_st = call_action(
            entry,
            kOfxImageEffectActionDescribeInContext,
            effect.as_handle().cast::<c_void>(),
            Some(&mut ctx_in),
            None,
        );
        if !status_ok_or_default(dic_st) {
            let _ = call_action(entry, kOfxActionUnload, std::ptr::null(), None, None);
            return Err(OfxHostError::ActionFailed {
                action: kOfxImageEffectActionDescribeInContext.to_owned(),
                status: dic_st,
            });
        }

        // Ensure standard Source and Output clips exist even if a plugin relies on implicit clips.
        let _ = effect.define_clip(kOfxImageEffectSimpleSourceClipName);
        let _ = effect.define_clip(kOfxImageEffectOutputClipName);

        let descriptor =
            extract_descriptor(&id, &plugin, &bundle_path, &effect, supported_contexts);

        let create_st = call_action(
            entry,
            kOfxActionCreateInstance,
            effect.as_handle().cast::<c_void>(),
            None,
            None,
        );
        if !status_ok_or_default(create_st) {
            let _ = call_action(entry, kOfxActionUnload, std::ptr::null(), None, None);
            return Err(OfxHostError::ActionFailed {
                action: kOfxActionCreateInstance.to_owned(),
                status: create_st,
            });
        }

        Ok(Self {
            _lib: lib,
            _host_props: host_props,
            _host: host,
            entry,
            effect,
            descriptor,
            sequence_started: false,
        })
    }

    pub fn descriptor(&self) -> &OfxPluginDescriptor {
        &self.descriptor
    }

    /// Updates parameter values and executes `OfxImageEffectActionRender` directly over the
    /// caller-provided float32 RGBA input/output buffers (zero extra frame copy).
    pub fn render_rgba_f32(
        &mut self,
        time: f64,
        width: u32,
        height: u32,
        params: &BTreeMap<String, OfxParamValue>,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<(), OfxHostError> {
        let expected = (width as usize) * (height as usize) * 4;
        if input.len() < expected || output.len() < expected {
            return Err(OfxHostError::InvalidArgument(format!(
                "buffer size mismatch for {width}x{height} RGBA float32 frame"
            )));
        }

        for (name, val) in params {
            if let Some(rec) = self.effect.param_set.params.get_mut(name) {
                rec.value = Some(val.clone());
            }
        }

        self.effect.frame_binding.width = width;
        self.effect.frame_binding.height = height;
        self.effect.frame_binding.input_ptr = input.as_ptr();
        self.effect.frame_binding.output_ptr = output.as_mut_ptr();
        self.effect
            .props
            .set_double(kOfxImageEffectPropProjectExtent, 0, f64::from(width));
        self.effect
            .props
            .set_double(kOfxImageEffectPropProjectExtent, 1, f64::from(height));
        self.effect
            .props
            .set_double(kOfxImageEffectPropProjectSize, 0, f64::from(width));
        self.effect
            .props
            .set_double(kOfxImageEffectPropProjectSize, 1, f64::from(height));

        if !self.sequence_started {
            let mut seq_in = PropertySet::default();
            seq_in.set_double("OfxImageEffectPropFrameRange", 0, 0.0);
            seq_in.set_double("OfxImageEffectPropFrameRange", 1, 10_000.0);
            seq_in.set_double("OfxImageEffectPropFrameStep", 0, 1.0);
            seq_in.set_int(kOfxPropIsInteractive, 0, 0);
            seq_in.set_double(kOfxImageEffectPropRenderScale, 0, 1.0);
            seq_in.set_double(kOfxImageEffectPropRenderScale, 1, 1.0);
            let _ = call_action(
                self.entry,
                kOfxImageEffectActionBeginSequenceRender,
                self.effect.as_handle().cast::<c_void>(),
                Some(&mut seq_in),
                None,
            );
            self.sequence_started = true;
        }

        let mut render_in = PropertySet::default();
        render_in.set_double(kOfxPropTime, 0, time);
        render_in.set_string(kOfxImageEffectPropFieldToRender, 0, kOfxImageFieldNone);
        render_in.set_int(kOfxImageEffectPropRenderWindow, 0, 0);
        render_in.set_int(kOfxImageEffectPropRenderWindow, 1, 0);
        render_in.set_int(kOfxImageEffectPropRenderWindow, 2, width as c_int);
        render_in.set_int(kOfxImageEffectPropRenderWindow, 3, height as c_int);
        render_in.set_double(kOfxImageEffectPropRenderScale, 0, 1.0);
        render_in.set_double(kOfxImageEffectPropRenderScale, 1, 1.0);

        let st = call_action(
            self.entry,
            kOfxImageEffectActionRender,
            self.effect.as_handle().cast::<c_void>(),
            Some(&mut render_in),
            None,
        );
        self.effect.frame_binding.input_ptr = std::ptr::null();
        self.effect.frame_binding.output_ptr = std::ptr::null_mut();

        if status_ok_or_default(st) {
            Ok(())
        } else {
            Err(OfxHostError::ActionFailed {
                action: kOfxImageEffectActionRender.to_owned(),
                status: st,
            })
        }
    }
}

impl Drop for LiveOfxPlugin {
    fn drop(&mut self) {
        if self.sequence_started {
            let _ = call_action(
                self.entry,
                kOfxImageEffectActionEndSequenceRender,
                self.effect.as_handle().cast::<c_void>(),
                None,
                None,
            );
        }
        let _ = call_action(
            self.entry,
            kOfxActionDestroyInstance,
            self.effect.as_handle().cast::<c_void>(),
            None,
            None,
        );
        let _ = call_action(self.entry, kOfxActionUnload, std::ptr::null(), None, None);
    }
}

fn extract_descriptor(
    id: &str,
    plugin: &OfxPlugin,
    bundle_path: &str,
    effect: &ImageEffectHandle,
    supported_contexts: Vec<String>,
) -> OfxPluginDescriptor {
    let name = effect
        .props
        .get_string(kOfxPropLabel, 0)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.to_owned());
    let grouping = effect
        .props
        .get_string(kOfxImageEffectPluginPropGrouping, 0)
        .unwrap_or_else(|| "OpenFX".to_owned());
    let description = effect
        .props
        .get_string(kOfxPropPluginDescription, 0)
        .unwrap_or_default();
    let version = format!(
        "{}.{}",
        plugin.pluginVersionMajor, plugin.pluginVersionMinor
    );
    let gpu = OfxGpuSupport {
        metal: parse_gpu_flag(&effect.props, kOfxImageEffectPropMetalRenderSupported),
        cuda: parse_gpu_flag(&effect.props, kOfxImageEffectPropCudaRenderSupported),
        opencl: parse_gpu_flag(&effect.props, kOfxImageEffectPropOpenCLRenderSupported),
        opengl: parse_gpu_flag(&effect.props, kOfxImageEffectPropOpenGLRenderSupported),
    };
    let parameters: Vec<OfxParamDescriptor> = effect
        .param_set
        .order
        .iter()
        .filter_map(|pname| effect.param_set.params.get(pname))
        .filter_map(|rec| rec.to_descriptor())
        .collect();
    OfxPluginDescriptor {
        id: id.to_owned(),
        name,
        grouping,
        description,
        version,
        api_version: plugin.apiVersion,
        bundle_path: bundle_path.to_owned(),
        supported_contexts,
        gpu,
        parameters,
        builtin: bundle_path.is_empty(),
    }
}

/// Probes an external `.ofx` binary in-process, describing every exported `OfxImageEffectPluginAPI`
/// plugin without instantiating render instances. Intended to run strictly inside `editor-ofx-worker`.
pub fn inspect_ofx_binary_in_process(
    path: &Path,
) -> Result<Vec<OfxPluginDescriptor>, OfxHostError> {
    let lib = OfxDynamicLibrary::open(path)?;
    let count = lib.plugin_count();
    let mut out = Vec::with_capacity(count);
    let bundle_path = path.to_string_lossy().into_owned();

    for idx in 0..count {
        let Some(ptr) = lib.plugin_ptr(idx) else {
            continue;
        };
        let raw = unsafe { &*ptr };
        let api = unsafe { cstr_to_str(raw.pluginApi) }.unwrap_or("");
        if api != kOfxImageEffectPluginApi {
            continue;
        }
        let id = unsafe { cstr_to_str(raw.pluginIdentifier) }
            .unwrap_or("unknown")
            .to_owned();
        let Some(entry) = raw.mainEntry else {
            continue;
        };

        let mut host_props = build_host_property_set();
        let mut host = Box::new(OfxHost {
            host: host_props.as_handle(),
            fetchSuite: Some(host_fetch_suite),
        });
        if let Some(set_host) = raw.setHost {
            unsafe { set_host(host.as_mut() as *mut OfxHost) };
        }

        let load_st = call_action(entry, kOfxActionLoad, std::ptr::null(), None, None);
        if !status_ok_or_default(load_st) {
            continue;
        }

        let mut effect = Box::new(ImageEffectHandle::new(kOfxImageEffectContextFilter));
        let desc_st = call_action(
            entry,
            kOfxActionDescribe,
            effect.as_handle().cast::<c_void>(),
            None,
            None,
        );
        if !status_ok_or_default(desc_st) {
            let _ = call_action(entry, kOfxActionUnload, std::ptr::null(), None, None);
            continue;
        }

        let supported_contexts = effect
            .props
            .get_strings(kOfxImageEffectPropSupportedContexts);
        let preferred_context = if supported_contexts
            .iter()
            .any(|c| c == kOfxImageEffectContextFilter)
        {
            kOfxImageEffectContextFilter
        } else if supported_contexts
            .iter()
            .any(|c| c == kOfxImageEffectContextGeneral)
        {
            kOfxImageEffectContextGeneral
        } else if let Some(first) = supported_contexts.first() {
            first.as_str()
        } else {
            kOfxImageEffectContextFilter
        };

        effect
            .props
            .set_string(kOfxImageEffectPropContext, 0, preferred_context);
        let mut ctx_in = PropertySet::default();
        ctx_in.set_string(kOfxImageEffectPropContext, 0, preferred_context);
        let _ = call_action(
            entry,
            kOfxImageEffectActionDescribeInContext,
            effect.as_handle().cast::<c_void>(),
            Some(&mut ctx_in),
            None,
        );

        out.push(extract_descriptor(
            &id,
            raw,
            &bundle_path,
            &effect,
            supported_contexts,
        ));
        let _ = call_action(entry, kOfxActionUnload, std::ptr::null(), None, None);
    }

    Ok(out)
}

/// Returns descriptors for the deterministic built-in OpenFX 1.5 reference plugins.
pub fn builtin_ofx_descriptors() -> Vec<OfxPluginDescriptor> {
    let mut out = Vec::new();
    for id in [BUILTIN_OFX_GAIN_ID, BUILTIN_OFX_CRASHER_ID] {
        if let Ok(live) = LiveOfxPlugin::load(id, None) {
            out.push(live.descriptor().clone());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Built-in reference OpenFX 1.5 plugins implementing the genuine C ABI
// ---------------------------------------------------------------------------

const API_CSTR: &CStr = c"OfxImageEffectPluginAPI";
const GAIN_ID_CSTR: &CStr = c"org.editor.ofx.gain";
const CRASHER_ID_CSTR: &CStr = c"org.editor.ofx.crasher";

fn builtin_gain_plugin_struct() -> OfxPlugin {
    OfxPlugin {
        pluginApi: API_CSTR.as_ptr(),
        apiVersion: kOfxImageEffectPluginApiVersion,
        pluginIdentifier: GAIN_ID_CSTR.as_ptr(),
        pluginVersionMajor: 1,
        pluginVersionMinor: 5,
        setHost: Some(builtin_gain_set_host),
        mainEntry: Some(builtin_gain_main),
    }
}

fn builtin_crasher_plugin_struct() -> OfxPlugin {
    OfxPlugin {
        pluginApi: API_CSTR.as_ptr(),
        apiVersion: kOfxImageEffectPluginApiVersion,
        pluginIdentifier: CRASHER_ID_CSTR.as_ptr(),
        pluginVersionMajor: 1,
        pluginVersionMinor: 5,
        setHost: Some(builtin_crasher_set_host),
        mainEntry: Some(builtin_crasher_main),
    }
}

unsafe fn set_str_prop(props: OfxPropertySetHandle, key: &CStr, idx: c_int, val: &CStr) {
    unsafe {
        (PROPERTY_SUITE_V1.propSetString)(props, key.as_ptr(), idx, val.as_ptr());
    }
}

unsafe fn set_dbl_prop(props: OfxPropertySetHandle, key: &CStr, idx: c_int, val: f64) {
    unsafe {
        (PROPERTY_SUITE_V1.propSetDouble)(props, key.as_ptr(), idx, val);
    }
}

unsafe fn set_int_prop(props: OfxPropertySetHandle, key: &CStr, idx: c_int, val: c_int) {
    unsafe {
        (PROPERTY_SUITE_V1.propSetInt)(props, key.as_ptr(), idx, val);
    }
}

unsafe extern "C" fn builtin_gain_set_host(_host: *mut OfxHost) {}

unsafe extern "C" fn builtin_gain_main(
    action: *const c_char,
    handle: *const c_void,
    in_args: OfxPropertySetHandle,
    _out_args: OfxPropertySetHandle,
) -> OfxStatus {
    let Some(act) = (unsafe { cstr_to_str(action) }) else {
        return kOfxStatErrUnknown;
    };
    let effect = handle as OfxImageEffectHandle;
    match act {
        kOfxActionLoad
        | kOfxActionUnload
        | kOfxActionCreateInstance
        | kOfxActionDestroyInstance
        | kOfxImageEffectActionBeginSequenceRender
        | kOfxImageEffectActionEndSequenceRender => kOfxStatOK,
        kOfxActionDescribe => {
            let mut props: OfxPropertySetHandle = std::ptr::null_mut();
            unsafe {
                (IMAGE_EFFECT_SUITE_V1.getPropertySet)(effect, &mut props);
                set_str_prop(props, c"OfxPropLabel", 0, c"Reference Gain & Tint");
                set_str_prop(props, c"OfxImageEffectPluginPropGrouping", 0, c"Reference");
                set_str_prop(
                    props,
                    c"OfxPropPluginDescription",
                    0,
                    c"Deterministic float32 RGBA gain and tint OpenFX 1.5 reference effect",
                );
                set_str_prop(
                    props,
                    c"OfxImageEffectPropSupportedContexts",
                    0,
                    c"OfxImageEffectContextFilter",
                );
                set_str_prop(
                    props,
                    c"OfxImageEffectPropSupportedPixelDepths",
                    0,
                    c"OfxBitDepthFloat",
                );
                set_str_prop(
                    props,
                    c"OfxImageEffectPropMetalRenderSupported",
                    0,
                    c"false",
                );
            }
            kOfxStatOK
        }
        kOfxImageEffectActionDescribeInContext => {
            let mut clip_props: OfxPropertySetHandle = std::ptr::null_mut();
            let mut param_set: OfxParamSetHandle = std::ptr::null_mut();
            let mut p: OfxPropertySetHandle = std::ptr::null_mut();
            unsafe {
                (IMAGE_EFFECT_SUITE_V1.clipDefine)(effect, c"Output".as_ptr(), &mut clip_props);
                set_str_prop(
                    clip_props,
                    c"OfxImageEffectPropSupportedComponents",
                    0,
                    c"OfxImageComponentRGBA",
                );
                (IMAGE_EFFECT_SUITE_V1.clipDefine)(effect, c"Source".as_ptr(), &mut clip_props);
                set_str_prop(
                    clip_props,
                    c"OfxImageEffectPropSupportedComponents",
                    0,
                    c"OfxImageComponentRGBA",
                );

                (IMAGE_EFFECT_SUITE_V1.getParamSet)(effect, &mut param_set);

                // Group container
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeGroup".as_ptr(),
                    c"controls".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Controls");

                // Double: gain
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeDouble".as_ptr(),
                    c"gain".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Gain");
                set_str_prop(p, c"OfxParamPropParent", 0, c"controls");
                set_dbl_prop(p, c"OfxParamPropDefault", 0, 1.0);
                set_dbl_prop(p, c"OfxParamPropMin", 0, 0.0);
                set_dbl_prop(p, c"OfxParamPropMax", 0, 8.0);
                set_dbl_prop(p, c"OfxParamPropDisplayMin", 0, 0.0);
                set_dbl_prop(p, c"OfxParamPropDisplayMax", 0, 4.0);
                set_dbl_prop(p, c"OfxParamPropIncrement", 0, 0.05);

                // RGBA: tint
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeRGBA".as_ptr(),
                    c"tint".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Tint");
                set_str_prop(p, c"OfxParamPropParent", 0, c"controls");
                set_dbl_prop(p, c"OfxParamPropDefault", 0, 1.0);
                set_dbl_prop(p, c"OfxParamPropDefault", 1, 1.0);
                set_dbl_prop(p, c"OfxParamPropDefault", 2, 1.0);
                set_dbl_prop(p, c"OfxParamPropDefault", 3, 1.0);

                // Boolean: invert
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeBoolean".as_ptr(),
                    c"invert".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Invert");
                set_str_prop(p, c"OfxParamPropParent", 0, c"controls");
                set_int_prop(p, c"OfxParamPropDefault", 0, 0);

                // Choice: channelMode
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeChoice".as_ptr(),
                    c"channelMode".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Channel Mode");
                set_int_prop(p, c"OfxParamPropDefault", 0, 0);
                set_str_prop(p, c"OfxParamPropChoiceOption", 0, c"RGBA");
                set_str_prop(p, c"OfxParamPropChoiceOption", 1, c"Luma");

                // Int: iterations
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeInteger".as_ptr(),
                    c"iterations".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Iterations");
                set_int_prop(p, c"OfxParamPropDefault", 0, 1);
                set_int_prop(p, c"OfxParamPropMin", 0, 1);
                set_int_prop(p, c"OfxParamPropMax", 0, 4);

                // RGB: lift
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeRGB".as_ptr(),
                    c"lift".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Lift");
                set_dbl_prop(p, c"OfxParamPropDefault", 0, 0.0);
                set_dbl_prop(p, c"OfxParamPropDefault", 1, 0.0);
                set_dbl_prop(p, c"OfxParamPropDefault", 2, 0.0);

                // Double2D: pivot
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeDouble2D".as_ptr(),
                    c"pivot".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Pivot");
                set_dbl_prop(p, c"OfxParamPropDefault", 0, 0.5);
                set_dbl_prop(p, c"OfxParamPropDefault", 1, 0.5);

                // String: note
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeString".as_ptr(),
                    c"note".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Note");
                set_str_prop(p, c"OfxParamPropDefault", 0, c"");
            }
            kOfxStatOK
        }
        kOfxImageEffectActionRender => {
            let mut time: OfxTime = 0.0;
            let mut win = [0 as c_int; 4];
            let mut src_clip: OfxImageClipHandle = std::ptr::null_mut();
            let mut dst_clip: OfxImageClipHandle = std::ptr::null_mut();
            let mut src_img: OfxPropertySetHandle = std::ptr::null_mut();
            let mut dst_img: OfxPropertySetHandle = std::ptr::null_mut();
            let mut param_set: OfxParamSetHandle = std::ptr::null_mut();
            unsafe {
                (PROPERTY_SUITE_V1.propGetDouble)(in_args, c"OfxPropTime".as_ptr(), 0, &mut time);
                (PROPERTY_SUITE_V1.propGetIntN)(
                    in_args,
                    c"OfxImageEffectPropRenderWindow".as_ptr(),
                    4,
                    win.as_mut_ptr(),
                );
                (IMAGE_EFFECT_SUITE_V1.clipGetHandle)(
                    effect,
                    c"Source".as_ptr(),
                    &mut src_clip,
                    std::ptr::null_mut(),
                );
                (IMAGE_EFFECT_SUITE_V1.clipGetHandle)(
                    effect,
                    c"Output".as_ptr(),
                    &mut dst_clip,
                    std::ptr::null_mut(),
                );
                if (IMAGE_EFFECT_SUITE_V1.clipGetImage)(
                    src_clip,
                    time,
                    std::ptr::null(),
                    &mut src_img,
                ) != kOfxStatOK
                {
                    return kOfxStatFailed;
                }
                if (IMAGE_EFFECT_SUITE_V1.clipGetImage)(
                    dst_clip,
                    time,
                    std::ptr::null(),
                    &mut dst_img,
                ) != kOfxStatOK
                {
                    let _ = (IMAGE_EFFECT_SUITE_V1.clipReleaseImage)(src_img);
                    return kOfxStatFailed;
                }

                let mut gain: c_double = 1.0;
                let mut tr: c_double = 1.0;
                let mut tg: c_double = 1.0;
                let mut tb: c_double = 1.0;
                let mut ta: c_double = 1.0;
                let mut lr: c_double = 0.0;
                let mut lg: c_double = 0.0;
                let mut lb: c_double = 0.0;
                let mut invert: c_int = 0;
                let mut mode: c_int = 0;

                (IMAGE_EFFECT_SUITE_V1.getParamSet)(effect, &mut param_set);
                let mut ph: OfxParamHandle = std::ptr::null_mut();
                if (PARAMETER_SUITE_V1.paramGetHandle)(
                    param_set,
                    c"gain".as_ptr(),
                    &mut ph,
                    std::ptr::null_mut(),
                ) == kOfxStatOK
                {
                    (PARAMETER_SUITE_V1.paramGetValueAtTime)(
                        ph,
                        time,
                        (&mut gain as *mut c_double).cast(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }
                if (PARAMETER_SUITE_V1.paramGetHandle)(
                    param_set,
                    c"tint".as_ptr(),
                    &mut ph,
                    std::ptr::null_mut(),
                ) == kOfxStatOK
                {
                    (PARAMETER_SUITE_V1.paramGetValueAtTime)(
                        ph,
                        time,
                        (&mut tr as *mut c_double).cast(),
                        (&mut tg as *mut c_double).cast(),
                        (&mut tb as *mut c_double).cast(),
                        (&mut ta as *mut c_double).cast(),
                    );
                }
                if (PARAMETER_SUITE_V1.paramGetHandle)(
                    param_set,
                    c"lift".as_ptr(),
                    &mut ph,
                    std::ptr::null_mut(),
                ) == kOfxStatOK
                {
                    (PARAMETER_SUITE_V1.paramGetValueAtTime)(
                        ph,
                        time,
                        (&mut lr as *mut c_double).cast(),
                        (&mut lg as *mut c_double).cast(),
                        (&mut lb as *mut c_double).cast(),
                        std::ptr::null_mut(),
                    );
                }
                if (PARAMETER_SUITE_V1.paramGetHandle)(
                    param_set,
                    c"invert".as_ptr(),
                    &mut ph,
                    std::ptr::null_mut(),
                ) == kOfxStatOK
                {
                    (PARAMETER_SUITE_V1.paramGetValueAtTime)(
                        ph,
                        time,
                        (&mut invert as *mut c_int).cast(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }
                if (PARAMETER_SUITE_V1.paramGetHandle)(
                    param_set,
                    c"channelMode".as_ptr(),
                    &mut ph,
                    std::ptr::null_mut(),
                ) == kOfxStatOK
                {
                    (PARAMETER_SUITE_V1.paramGetValueAtTime)(
                        ph,
                        time,
                        (&mut mode as *mut c_int).cast(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }

                let mut src_data: *mut c_void = std::ptr::null_mut();
                let mut dst_data: *mut c_void = std::ptr::null_mut();
                (PROPERTY_SUITE_V1.propGetPointer)(
                    src_img,
                    c"OfxImagePropData".as_ptr(),
                    0,
                    &mut src_data,
                );
                (PROPERTY_SUITE_V1.propGetPointer)(
                    dst_img,
                    c"OfxImagePropData".as_ptr(),
                    0,
                    &mut dst_data,
                );

                let width = (win[2] - win[0]).max(0) as usize;
                let height = (win[3] - win[1]).max(0) as usize;
                let pixels = width * height;
                let src_slice = std::slice::from_raw_parts(src_data.cast::<f32>(), pixels * 4);
                let dst_slice = std::slice::from_raw_parts_mut(dst_data.cast::<f32>(), pixels * 4);

                let g_r = (gain * tr) as f32;
                let g_g = (gain * tg) as f32;
                let g_b = (gain * tb) as f32;
                let g_a = ta as f32;
                let lift_r = lr as f32;
                let lift_g = lg as f32;
                let lift_b = lb as f32;
                let is_identity = (g_r - 1.0).abs() < 1e-7
                    && (g_g - 1.0).abs() < 1e-7
                    && (g_b - 1.0).abs() < 1e-7
                    && (g_a - 1.0).abs() < 1e-7
                    && lift_r == 0.0
                    && lift_g == 0.0
                    && lift_b == 0.0
                    && invert == 0
                    && mode == 0;

                if is_identity {
                    dst_slice.copy_from_slice(src_slice);
                } else {
                    for (s, d) in src_slice
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(dst_slice.as_chunks_mut::<4>().0.iter_mut())
                    {
                        let mut r = s[0] * g_r + lift_r;
                        let mut g = s[1] * g_g + lift_g;
                        let mut b = s[2] * g_b + lift_b;
                        let a = s[3] * g_a;
                        if mode == 1 {
                            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                            r = luma;
                            g = luma;
                            b = luma;
                        }
                        if invert != 0 {
                            r = 1.0 - r;
                            g = 1.0 - g;
                            b = 1.0 - b;
                        }
                        d[0] = r;
                        d[1] = g;
                        d[2] = b;
                        d[3] = a;
                    }
                }

                let _ = (IMAGE_EFFECT_SUITE_V1.clipReleaseImage)(src_img);
                let _ = (IMAGE_EFFECT_SUITE_V1.clipReleaseImage)(dst_img);
            }
            kOfxStatOK
        }
        _ => kOfxStatReplyDefault,
    }
}

unsafe extern "C" fn builtin_crasher_set_host(_host: *mut OfxHost) {}

/// Intentional OS-level crash (`SIGSEGV` / `STATUS_ACCESS_VIOLATION`) used solely by the built-in
/// `org.editor.ofx.crasher` reference plugin inside `editor-ofx-worker` to verify crash isolation.
#[inline(never)]
unsafe fn trigger_real_os_crash() -> ! {
    // SAFETY: Intentional invalid memory write in isolated worker process for crash-isolation test.
    unsafe {
        let null_ptr: *mut u8 = std::ptr::null_mut();
        std::ptr::write_volatile(null_ptr, 0x42);
    }
    std::process::abort()
}

unsafe extern "C" fn builtin_crasher_main(
    action: *const c_char,
    handle: *const c_void,
    in_args: OfxPropertySetHandle,
    out_args: OfxPropertySetHandle,
) -> OfxStatus {
    let Some(act) = (unsafe { cstr_to_str(action) }) else {
        return kOfxStatErrUnknown;
    };
    let effect = handle as OfxImageEffectHandle;
    match act {
        kOfxActionLoad
        | kOfxActionUnload
        | kOfxActionCreateInstance
        | kOfxActionDestroyInstance
        | kOfxImageEffectActionBeginSequenceRender
        | kOfxImageEffectActionEndSequenceRender => kOfxStatOK,
        kOfxActionDescribe => {
            let mut props: OfxPropertySetHandle = std::ptr::null_mut();
            unsafe {
                (IMAGE_EFFECT_SUITE_V1.getPropertySet)(effect, &mut props);
                set_str_prop(props, c"OfxPropLabel", 0, c"Reference Crasher");
                set_str_prop(props, c"OfxImageEffectPluginPropGrouping", 0, c"Reference");
                set_str_prop(
                    props,
                    c"OfxPropPluginDescription",
                    0,
                    c"Deterministic OpenFX 1.5 crash-isolation test plugin",
                );
                set_str_prop(
                    props,
                    c"OfxImageEffectPropSupportedContexts",
                    0,
                    c"OfxImageEffectContextFilter",
                );
                set_str_prop(
                    props,
                    c"OfxImageEffectPropSupportedPixelDepths",
                    0,
                    c"OfxBitDepthFloat",
                );
            }
            kOfxStatOK
        }
        kOfxImageEffectActionDescribeInContext => {
            let st = unsafe { builtin_gain_main(action, handle, in_args, out_args) };
            if st != kOfxStatOK {
                return st;
            }
            let mut param_set: OfxParamSetHandle = std::ptr::null_mut();
            let mut p: OfxPropertySetHandle = std::ptr::null_mut();
            unsafe {
                (IMAGE_EFFECT_SUITE_V1.getParamSet)(effect, &mut param_set);
                (PARAMETER_SUITE_V1.paramDefine)(
                    param_set,
                    c"OfxParamTypeBoolean".as_ptr(),
                    c"triggerCrash".as_ptr(),
                    &mut p,
                );
                set_str_prop(p, c"OfxPropLabel", 0, c"Trigger Crash");
                set_int_prop(p, c"OfxParamPropDefault", 0, 0);
            }
            kOfxStatOK
        }
        kOfxImageEffectActionRender => {
            let mut param_set: OfxParamSetHandle = std::ptr::null_mut();
            let mut ph: OfxParamHandle = std::ptr::null_mut();
            let mut trigger: c_int = 0;
            unsafe {
                (IMAGE_EFFECT_SUITE_V1.getParamSet)(effect, &mut param_set);
                if (PARAMETER_SUITE_V1.paramGetHandle)(
                    param_set,
                    c"triggerCrash".as_ptr(),
                    &mut ph,
                    std::ptr::null_mut(),
                ) == kOfxStatOK
                {
                    (PARAMETER_SUITE_V1.paramGetValue)(
                        ph,
                        (&mut trigger as *mut c_int).cast(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }
                if trigger != 0 {
                    trigger_real_os_crash();
                }
                builtin_gain_main(action, handle, in_args, out_args)
            }
        }
        _ => kOfxStatReplyDefault,
    }
}
