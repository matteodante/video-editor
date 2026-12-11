//! Clean-room OpenFX 1.5 C ABI definitions (`ofxCore.h`, `ofxProperty.h`, `ofxParam.h`,
//! `ofxImageEffect.h`, `ofxMemory.h`, `ofxMultiThread.h`, `ofxMessage.h`, `ofxGPURender.h`).
//!
//! OpenFX 1.5 is published under the BSD-3-Clause licence by the Academy Software Foundation.
//! Note: OpenFX 1.5 exposes GPU render capabilities (Metal, CUDA, OpenCL, OpenGL) via host and
//! plugin properties on `OfxPropertySuiteV1` rather than a separate `OfxMetalSuiteV1`.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

use std::ffi::{c_char, c_double, c_int, c_uint, c_void};

pub type OfxStatus = c_int;
pub type OfxTime = c_double;

// Standard OpenFX 1.5 status codes (`ofxCore.h`).
pub const kOfxStatOK: OfxStatus = 0;
pub const kOfxStatFailed: OfxStatus = 1;
pub const kOfxStatErrFatal: OfxStatus = 2;
pub const kOfxStatErrUnknown: OfxStatus = 3;
pub const kOfxStatErrMissingHostFeature: OfxStatus = 4;
pub const kOfxStatErrUnsupported: OfxStatus = 5;
pub const kOfxStatErrExists: OfxStatus = 6;
pub const kOfxStatErrFormat: OfxStatus = 7;
pub const kOfxStatErrMemory: OfxStatus = 8;
pub const kOfxStatErrBadHandle: OfxStatus = 9;
pub const kOfxStatErrBadIndex: OfxStatus = 10;
pub const kOfxStatErrValue: OfxStatus = 11;
pub const kOfxStatReplyYes: OfxStatus = 12;
pub const kOfxStatReplyNo: OfxStatus = 13;
pub const kOfxStatReplyDefault: OfxStatus = 14;

// Opaque OpenFX handles.
#[repr(C)]
pub struct OfxPropertySetStruct {
    _private: [u8; 0],
}
pub type OfxPropertySetHandle = *mut OfxPropertySetStruct;

#[repr(C)]
pub struct OfxParamSetStruct {
    _private: [u8; 0],
}
pub type OfxParamSetHandle = *mut OfxParamSetStruct;

#[repr(C)]
pub struct OfxParamStruct {
    _private: [u8; 0],
}
pub type OfxParamHandle = *mut OfxParamStruct;

#[repr(C)]
pub struct OfxImageEffectStruct {
    _private: [u8; 0],
}
pub type OfxImageEffectHandle = *mut OfxImageEffectStruct;

#[repr(C)]
pub struct OfxImageClipStruct {
    _private: [u8; 0],
}
pub type OfxImageClipHandle = *mut OfxImageClipStruct;

#[repr(C)]
pub struct OfxImageMemoryStruct {
    _private: [u8; 0],
}
pub type OfxImageMemoryHandle = *mut OfxImageMemoryStruct;

#[repr(C)]
pub struct OfxMutexStruct {
    _private: [u8; 0],
}
pub type OfxMutexHandle = *mut OfxMutexStruct;

// Geometry primitives (`ofxCore.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfxPointI {
    pub x: c_int,
    pub y: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxPointD {
    pub x: c_double,
    pub y: c_double,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfxRectI {
    pub x1: c_int,
    pub y1: c_int,
    pub x2: c_int,
    pub y2: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxRectD {
    pub x1: c_double,
    pub y1: c_double,
    pub x2: c_double,
    pub y2: c_double,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfxRangeD {
    pub min: c_double,
    pub max: c_double,
}

// Host & plugin entry structs (`ofxCore.h`).
pub type OfxFetchSuiteFn = unsafe extern "C" fn(
    host: OfxPropertySetHandle,
    suiteName: *const c_char,
    suiteVersion: c_int,
) -> *const c_void;

#[repr(C)]
pub struct OfxHost {
    pub host: OfxPropertySetHandle,
    pub fetchSuite: Option<OfxFetchSuiteFn>,
}

pub type OfxPluginEntryPoint = unsafe extern "C" fn(
    action: *const c_char,
    handle: *const c_void,
    inArgs: OfxPropertySetHandle,
    outArgs: OfxPropertySetHandle,
) -> OfxStatus;

pub type OfxSetHostFn = unsafe extern "C" fn(host: *mut OfxHost);

#[repr(C)]
pub struct OfxPlugin {
    pub pluginApi: *const c_char,
    pub apiVersion: c_int,
    pub pluginIdentifier: *const c_char,
    pub pluginVersionMajor: c_uint,
    pub pluginVersionMinor: c_uint,
    pub setHost: Option<OfxSetHostFn>,
    pub mainEntry: Option<OfxPluginEntryPoint>,
}

// Binary exported symbols (`ofxCore.h`).
pub type OfxGetNumberOfPluginsFn = unsafe extern "C" fn() -> c_int;
pub type OfxGetPluginFn = unsafe extern "C" fn(nth: c_int) -> *mut OfxPlugin;

// Suite names.
pub const kOfxPropertySuite: &str = "OfxPropertySuite";
pub const kOfxParameterSuite: &str = "OfxParameterSuite";
pub const kOfxImageEffectSuite: &str = "OfxImageEffectSuite";
pub const kOfxMemorySuite: &str = "OfxMemorySuite";
pub const kOfxMultiThreadSuite: &str = "OfxMultiThreadSuite";
pub const kOfxMessageSuite: &str = "OfxMessageSuite";

// Plugin API identifier.
pub const kOfxImageEffectPluginApi: &str = "OfxImageEffectPluginAPI";
pub const kOfxImageEffectPluginApiVersion: c_int = 1;

// Core & Image Effect Actions.
pub const kOfxActionLoad: &str = "OfxActionLoad";
pub const kOfxActionUnload: &str = "OfxActionUnload";
pub const kOfxActionDescribe: &str = "OfxActionDescribe";
pub const kOfxActionCreateInstance: &str = "OfxActionCreateInstance";
pub const kOfxActionDestroyInstance: &str = "OfxActionDestroyInstance";
pub const kOfxActionInstanceChanged: &str = "OfxActionInstanceChanged";
pub const kOfxActionPurgeCaches: &str = "OfxActionPurgeCaches";
pub const kOfxActionSyncPrivateData: &str = "OfxActionSyncPrivateData";

pub const kOfxImageEffectActionDescribeInContext: &str = "OfxImageEffectActionDescribeInContext";
pub const kOfxImageEffectActionGetRegionOfDefinition: &str =
    "OfxImageEffectActionGetRegionOfDefinition";
pub const kOfxImageEffectActionGetRegionsOfInterest: &str =
    "OfxImageEffectActionGetRegionsOfInterest";
pub const kOfxImageEffectActionGetClipPreferences: &str = "OfxImageEffectActionGetClipPreferences";
pub const kOfxImageEffectActionIsIdentity: &str = "OfxImageEffectActionIsIdentity";
pub const kOfxImageEffectActionBeginSequenceRender: &str =
    "OfxImageEffectActionBeginSequenceRender";
pub const kOfxImageEffectActionRender: &str = "OfxImageEffectActionRender";
pub const kOfxImageEffectActionEndSequenceRender: &str = "OfxImageEffectActionEndSequenceRender";

// Standard Image Effect Contexts.
pub const kOfxImageEffectContextFilter: &str = "OfxImageEffectContextFilter";
pub const kOfxImageEffectContextGeneral: &str = "OfxImageEffectContextGeneral";
pub const kOfxImageEffectContextGenerator: &str = "OfxImageEffectContextGenerator";
pub const kOfxImageEffectContextTransition: &str = "OfxImageEffectContextTransition";
pub const kOfxImageEffectContextRetimer: &str = "OfxImageEffectContextRetimer";

// Standard clip names.
pub const kOfxImageEffectSimpleSourceClipName: &str = "Source";
pub const kOfxImageEffectOutputClipName: &str = "Output";

// Common properties.
pub const kOfxPropType: &str = "OfxPropType";
pub const kOfxPropName: &str = "OfxPropName";
pub const kOfxPropLabel: &str = "OfxPropLabel";
pub const kOfxPropShortLabel: &str = "OfxPropShortLabel";
pub const kOfxPropLongLabel: &str = "OfxPropLongLabel";
pub const kOfxPropVersion: &str = "OfxPropVersion";
pub const kOfxPropVersionLabel: &str = "OfxPropVersionLabel";
pub const kOfxPropPluginDescription: &str = "OfxPropPluginDescription";
pub const kOfxPropAPIVersion: &str = "OfxPropAPIVersion";
pub const kOfxPropTime: &str = "OfxPropTime";
pub const kOfxPropIsInteractive: &str = "OfxPropIsInteractive";
pub const kOfxPropInstanceData: &str = "OfxPropInstanceData";
pub const kOfxPropHostOSHandle: &str = "OfxPropHostOSHandle";

// Image effect & host properties.
pub const kOfxImageEffectPropContext: &str = "OfxImageEffectPropContext";
pub const kOfxImageEffectPropSupportedContexts: &str = "OfxImageEffectPropSupportedContexts";
pub const kOfxImageEffectPropSupportedPixelDepths: &str = "OfxImageEffectPropSupportedPixelDepths";
pub const kOfxImageEffectPropSupportedComponents: &str = "OfxImageEffectPropSupportedComponents";
pub const kOfxImageEffectPropSupportsMultipleClipDepths: &str =
    "OfxImageEffectPropSupportsMultipleClipDepths";
pub const kOfxImageEffectPropSupportsMultipleClipPARs: &str =
    "OfxImageEffectPropSupportsMultipleClipPARs";
pub const kOfxImageEffectPropSupportsOverlays: &str = "OfxImageEffectPropSupportsOverlays";
pub const kOfxImageEffectPropSupportsMultiResolution: &str =
    "OfxImageEffectPropSupportsMultiResolution";
pub const kOfxImageEffectPropSupportsTiles: &str = "OfxImageEffectPropSupportsTiles";
pub const kOfxImageEffectPropTemporalClipAccess: &str = "OfxImageEffectPropTemporalClipAccess";
pub const kOfxImageEffectPropSequentialRender: &str = "OfxImageEffectPropSequentialRender";
pub const kOfxImageEffectPluginPropGrouping: &str = "OfxImageEffectPluginPropGrouping";
pub const kOfxImageEffectPluginPropSingleInstance: &str = "OfxImageEffectPluginPropSingleInstance";
pub const kOfxImageEffectPluginPropHostFrameThreading: &str =
    "OfxImageEffectPluginPropHostFrameThreading";
pub const kOfxImageEffectPluginRenderThreadSafety: &str = "OfxImageEffectPluginRenderThreadSafety";
pub const kOfxImageEffectRenderUnsafe: &str = "OfxImageEffectRenderUnsafe";
pub const kOfxImageEffectRenderInstanceSafe: &str = "OfxImageEffectRenderInstanceSafe";
pub const kOfxImageEffectRenderFullySafe: &str = "OfxImageEffectRenderFullySafe";
pub const kOfxImageEffectPropRenderWindow: &str = "OfxImageEffectPropRenderWindow";
pub const kOfxImageEffectPropRenderScale: &str = "OfxImageEffectPropRenderScale";
pub const kOfxImageEffectPropProjectExtent: &str = "OfxImageEffectPropProjectExtent";
pub const kOfxImageEffectPropProjectSize: &str = "OfxImageEffectPropProjectSize";
pub const kOfxImageEffectPropProjectOffset: &str = "OfxImageEffectPropProjectOffset";
pub const kOfxImageEffectPropProjectPixelAspectRatio: &str =
    "OfxImageEffectPropProjectPixelAspectRatio";
pub const kOfxImageEffectPropFrameRate: &str = "OfxImageEffectPropFrameRate";
pub const kOfxImageEffectPropFieldToRender: &str = "OfxImageEffectPropFieldToRender";
pub const kOfxImageFieldNone: &str = "OfxFieldNone";
pub const kOfxImageEffectPropComponents: &str = "OfxImageEffectPropComponents";
pub const kOfxImageEffectPropPixelDepth: &str = "OfxImageEffectPropPixelDepth";
pub const kOfxImageEffectPropPreMultiplication: &str = "OfxImageEffectPropPreMultiplication";
pub const kOfxImageUnPreMultiplied: &str = "OfxImageUnPreMultiplied";
pub const kOfxImagePreMultiplied: &str = "OfxImagePreMultiplied";
pub const kOfxImageOpaque: &str = "OfxImageOpaque";
pub const kOfxImageClipPropConnected: &str = "OfxImageClipPropConnected";
pub const kOfxImageClipPropOptional: &str = "OfxImageClipPropOptional";
pub const kOfxImageClipPropFieldOrder: &str = "OfxImageClipPropFieldOrder";
pub const kOfxImageClipPropFrameRate: &str = "OfxImageClipPropFrameRate";
pub const kOfxImageClipPropFrameRange: &str = "OfxImageClipPropFrameRange";
pub const kOfxImagePropData: &str = "OfxImagePropData";
pub const kOfxImagePropBounds: &str = "OfxImagePropBounds";
pub const kOfxImagePropRegionOfDefinition: &str = "OfxImagePropRegionOfDefinition";
pub const kOfxImagePropRowBytes: &str = "OfxImagePropRowBytes";
pub const kOfxImagePropField: &str = "OfxImagePropField";
pub const kOfxImagePropPixelAspectRatio: &str = "OfxImagePropPixelAspectRatio";
pub const kOfxImagePropUniqueIdentifier: &str = "OfxImagePropUniqueIdentifier";

// Pixel depths & components.
pub const kOfxBitDepthNone: &str = "OfxBitDepthNone";
pub const kOfxBitDepthByte: &str = "OfxBitDepthByte";
pub const kOfxBitDepthShort: &str = "OfxBitDepthShort";
pub const kOfxBitDepthHalf: &str = "OfxBitDepthHalf";
pub const kOfxBitDepthFloat: &str = "OfxBitDepthFloat";
pub const kOfxImageComponentNone: &str = "OfxImageComponentNone";
pub const kOfxImageComponentRGBA: &str = "OfxImageComponentRGBA";
pub const kOfxImageComponentRGB: &str = "OfxImageComponentRGB";
pub const kOfxImageComponentAlpha: &str = "OfxImageComponentAlpha";

// OpenFX 1.5 GPU Render Properties (`ofxGPURender.h`).
// OpenFX 1.5 defines Metal, CUDA, OpenCL, and OpenGL acceleration via properties (no OfxMetalSuiteV1).
pub const kOfxImageEffectPropMetalRenderSupported: &str = "OfxImageEffectPropMetalRenderSupported";
pub const kOfxImageEffectPropOpenCLRenderSupported: &str =
    "OfxImageEffectPropOpenCLRenderSupported";
pub const kOfxImageEffectPropCudaRenderSupported: &str = "OfxImageEffectPropCudaRenderSupported";
pub const kOfxImageEffectPropOpenGLRenderSupported: &str =
    "OfxImageEffectPropOpenGLRenderSupported";
pub const kOfxImageEffectPropMetalEnabled: &str = "OfxImageEffectPropMetalEnabled";
pub const kOfxImageEffectPropOpenCLEnabled: &str = "OfxImageEffectPropOpenCLEnabled";
pub const kOfxImageEffectPropCudaEnabled: &str = "OfxImageEffectPropCudaEnabled";
pub const kOfxImageEffectPropOpenGLEnabled: &str = "OfxImageEffectPropOpenGLEnabled";
pub const kOfxImageEffectPropMetalCommandQueue: &str = "OfxImageEffectPropMetalCommandQueue";
pub const kOfxImageEffectPropOpenCLCommandQueue: &str = "OfxImageEffectPropOpenCLCommandQueue";
pub const kOfxImageEffectPropCudaStream: &str = "OfxImageEffectPropCudaStream";

// Parameter types & properties (`ofxParam.h`).
pub const kOfxParamTypeInteger: &str = "OfxParamTypeInteger";
pub const kOfxParamTypeDouble: &str = "OfxParamTypeDouble";
pub const kOfxParamTypeBoolean: &str = "OfxParamTypeBoolean";
pub const kOfxParamTypeChoice: &str = "OfxParamTypeChoice";
pub const kOfxParamTypeRGBA: &str = "OfxParamTypeRGBA";
pub const kOfxParamTypeRGB: &str = "OfxParamTypeRGB";
pub const kOfxParamTypeDouble2D: &str = "OfxParamTypeDouble2D";
pub const kOfxParamTypeInteger2D: &str = "OfxParamTypeInteger2D";
pub const kOfxParamTypeDouble3D: &str = "OfxParamTypeDouble3D";
pub const kOfxParamTypeInteger3D: &str = "OfxParamTypeInteger3D";
pub const kOfxParamTypeString: &str = "OfxParamTypeString";
pub const kOfxParamTypeCustom: &str = "OfxParamTypeCustom";
pub const kOfxParamTypeGroup: &str = "OfxParamTypeGroup";
pub const kOfxParamTypePage: &str = "OfxParamTypePage";
pub const kOfxParamTypePushButton: &str = "OfxParamTypePushButton";

pub const kOfxParamPropType: &str = "OfxParamPropType";
pub const kOfxParamPropDefault: &str = "OfxParamPropDefault";
pub const kOfxParamPropMin: &str = "OfxParamPropMin";
pub const kOfxParamPropMax: &str = "OfxParamPropMax";
pub const kOfxParamPropDisplayMin: &str = "OfxParamPropDisplayMin";
pub const kOfxParamPropDisplayMax: &str = "OfxParamPropDisplayMax";
pub const kOfxParamPropIncrement: &str = "OfxParamPropIncrement";
pub const kOfxParamPropHint: &str = "OfxParamPropHint";
pub const kOfxParamPropScriptName: &str = "OfxParamPropScriptName";
pub const kOfxParamPropParent: &str = "OfxParamPropParent";
pub const kOfxParamPropAnimates: &str = "OfxParamPropAnimates";
pub const kOfxParamPropSecret: &str = "OfxParamPropSecret";
pub const kOfxParamPropEnabled: &str = "OfxParamPropEnabled";
pub const kOfxParamPropChoiceOption: &str = "OfxParamPropChoiceOption";
pub const kOfxParamPropDoubleType: &str = "OfxParamPropDoubleType";
pub const kOfxParamPropDimensionLabel: &str = "OfxParamPropDimensionLabel";
pub const kOfxParamHostPropSupportsCustomAnimation: &str =
    "OfxParamHostPropSupportsCustomAnimation";
pub const kOfxParamHostPropSupportsStringAnimation: &str =
    "OfxParamHostPropSupportsStringAnimation";
pub const kOfxParamHostPropSupportsBooleanAnimation: &str =
    "OfxParamHostPropSupportsBooleanAnimation";
pub const kOfxParamHostPropSupportsChoiceAnimation: &str =
    "OfxParamHostPropSupportsChoiceAnimation";
pub const kOfxParamHostPropMaxParameters: &str = "OfxParamHostPropMaxParameters";
pub const kOfxParamHostPropMaxPages: &str = "OfxParamHostPropMaxPages";
pub const kOfxParamHostPropPageRowColumnCount: &str = "OfxParamHostPropPageRowColumnCount";

/// `OfxPropertySuiteV1` (`ofxProperty.h`). Exact OpenFX 1.5 vtable layout (18 entries).
#[repr(C)]
pub struct OfxPropertySuiteV1 {
    pub propSetPointer: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: *mut c_void,
    ) -> OfxStatus,
    pub propSetString: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: *const c_char,
    ) -> OfxStatus,
    pub propSetDouble: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: c_double,
    ) -> OfxStatus,
    pub propSetInt: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: c_int,
    ) -> OfxStatus,
    pub propSetPointerN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *const *mut c_void,
    ) -> OfxStatus,
    pub propSetStringN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *const *const c_char,
    ) -> OfxStatus,
    pub propSetDoubleN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *const c_double,
    ) -> OfxStatus,
    pub propSetIntN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *const c_int,
    ) -> OfxStatus,
    pub propGetPointer: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: *mut *mut c_void,
    ) -> OfxStatus,
    pub propGetString: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: *mut *mut c_char,
    ) -> OfxStatus,
    pub propGetDouble: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: *mut c_double,
    ) -> OfxStatus,
    pub propGetInt: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        index: c_int,
        value: *mut c_int,
    ) -> OfxStatus,
    pub propGetPointerN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *mut *mut c_void,
    ) -> OfxStatus,
    pub propGetStringN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *mut *mut c_char,
    ) -> OfxStatus,
    pub propGetDoubleN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *mut c_double,
    ) -> OfxStatus,
    pub propGetIntN: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: c_int,
        value: *mut c_int,
    ) -> OfxStatus,
    pub propReset: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
    ) -> OfxStatus,
    pub propGetDimension: unsafe extern "C" fn(
        properties: OfxPropertySetHandle,
        property: *const c_char,
        count: *mut c_int,
    ) -> OfxStatus,
}

/// `OfxParameterSuiteV1` (`ofxParam.h`). Exact OpenFX 1.5 vtable layout (18 entries).
///
/// Variadic C slots (`paramGetValue`, `paramGetValueAtTime`, `paramGetDerivative`,
/// `paramGetIntegral`, `paramSetValue`, `paramSetValueAtTime`) accept up to 4 pointer/value slots
/// matching OpenFX scalar/2D/RGB/RGBA parameters.
#[repr(C)]
pub struct OfxParameterSuiteV1 {
    pub paramDefine: unsafe extern "C" fn(
        paramSet: OfxParamSetHandle,
        paramType: *const c_char,
        name: *const c_char,
        propertySet: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub paramGetHandle: unsafe extern "C" fn(
        paramSet: OfxParamSetHandle,
        name: *const c_char,
        param: *mut OfxParamHandle,
        propertySet: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub paramSetGetPropertySet: unsafe extern "C" fn(
        paramSet: OfxParamSetHandle,
        propHandle: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub paramGetPropertySet: unsafe extern "C" fn(
        param: OfxParamHandle,
        propHandle: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub paramGetValue: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        out0: *mut c_void,
        out1: *mut c_void,
        out2: *mut c_void,
        out3: *mut c_void,
    ) -> OfxStatus,
    pub paramGetValueAtTime: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        time: OfxTime,
        out0: *mut c_void,
        out1: *mut c_void,
        out2: *mut c_void,
        out3: *mut c_void,
    ) -> OfxStatus,
    pub paramGetDerivative: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        time: OfxTime,
        out0: *mut c_void,
        out1: *mut c_void,
        out2: *mut c_void,
        out3: *mut c_void,
    ) -> OfxStatus,
    pub paramGetIntegral: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        time1: OfxTime,
        time2: OfxTime,
        out0: *mut c_void,
        out1: *mut c_void,
        out2: *mut c_void,
        out3: *mut c_void,
    ) -> OfxStatus,
    pub paramSetValue: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        in0: *const c_void,
        in1: *const c_void,
        in2: *const c_void,
        in3: *const c_void,
    ) -> OfxStatus,
    pub paramSetValueAtTime: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        time: OfxTime,
        in0: *const c_void,
        in1: *const c_void,
        in2: *const c_void,
        in3: *const c_void,
    ) -> OfxStatus,
    pub paramGetNumKeys:
        unsafe extern "C" fn(paramHandle: OfxParamHandle, numberOfKeys: *mut c_uint) -> OfxStatus,
    pub paramGetKeyTime: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        nthKey: c_uint,
        time: *mut OfxTime,
    ) -> OfxStatus,
    pub paramGetKeyIndex: unsafe extern "C" fn(
        paramHandle: OfxParamHandle,
        time: OfxTime,
        direction: c_int,
        index: *mut c_int,
    ) -> OfxStatus,
    pub paramDeleteKey:
        unsafe extern "C" fn(paramHandle: OfxParamHandle, time: OfxTime) -> OfxStatus,
    pub paramDeleteAllKeys: unsafe extern "C" fn(paramHandle: OfxParamHandle) -> OfxStatus,
    pub paramCopy: unsafe extern "C" fn(
        paramTo: OfxParamHandle,
        paramFrom: OfxParamHandle,
        dstOffset: OfxTime,
        frameRange: *const OfxRangeD,
    ) -> OfxStatus,
    pub paramEditBegin:
        unsafe extern "C" fn(paramSet: OfxParamSetHandle, name: *const c_char) -> OfxStatus,
    pub paramEditEnd: unsafe extern "C" fn(paramSet: OfxParamSetHandle) -> OfxStatus,
}

/// `OfxImageEffectSuiteV1` (`ofxImageEffect.h`). Exact OpenFX 1.5 vtable layout (13 entries).
#[repr(C)]
pub struct OfxImageEffectSuiteV1 {
    pub getPropertySet: unsafe extern "C" fn(
        imageEffect: OfxImageEffectHandle,
        propHandle: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub getParamSet: unsafe extern "C" fn(
        imageEffect: OfxImageEffectHandle,
        paramSet: *mut OfxParamSetHandle,
    ) -> OfxStatus,
    pub clipDefine: unsafe extern "C" fn(
        imageEffect: OfxImageEffectHandle,
        name: *const c_char,
        propertySet: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub clipGetHandle: unsafe extern "C" fn(
        imageEffect: OfxImageEffectHandle,
        name: *const c_char,
        clip: *mut OfxImageClipHandle,
        propertySet: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub clipGetPropertySet: unsafe extern "C" fn(
        clip: OfxImageClipHandle,
        propHandle: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub clipGetImage: unsafe extern "C" fn(
        clip: OfxImageClipHandle,
        time: OfxTime,
        region: *const OfxRectD,
        imageHandle: *mut OfxPropertySetHandle,
    ) -> OfxStatus,
    pub clipReleaseImage: unsafe extern "C" fn(imageHandle: OfxPropertySetHandle) -> OfxStatus,
    pub clipGetRegionOfDefinition: unsafe extern "C" fn(
        clip: OfxImageClipHandle,
        time: OfxTime,
        bounds: *mut OfxRectD,
    ) -> OfxStatus,
    pub abort: unsafe extern "C" fn(imageEffect: OfxImageEffectHandle) -> c_int,
    pub imageMemoryAlloc: unsafe extern "C" fn(
        instanceHandle: OfxImageEffectHandle,
        nBytes: usize,
        memoryHandle: *mut OfxImageMemoryHandle,
    ) -> OfxStatus,
    pub imageMemoryFree: unsafe extern "C" fn(memoryHandle: OfxImageMemoryHandle) -> OfxStatus,
    pub imageMemoryLock: unsafe extern "C" fn(
        memoryHandle: OfxImageMemoryHandle,
        returnedPtr: *mut *mut c_void,
    ) -> OfxStatus,
    pub imageMemoryUnlock: unsafe extern "C" fn(memoryHandle: OfxImageMemoryHandle) -> OfxStatus,
}

/// `OfxMemorySuiteV1` (`ofxMemory.h`).
#[repr(C)]
pub struct OfxMemorySuiteV1 {
    pub memoryAlloc: unsafe extern "C" fn(
        handle: *mut c_void,
        nBytes: usize,
        allocatedData: *mut *mut c_void,
    ) -> OfxStatus,
    pub memoryFree: unsafe extern "C" fn(allocatedData: *mut c_void) -> OfxStatus,
}

pub type OfxThreadFunctionV1 =
    unsafe extern "C" fn(threadIndex: c_uint, threadMax: c_uint, customArg: *mut c_void);

/// `OfxMultiThreadSuiteV1` (`ofxMultiThread.h`).
#[repr(C)]
pub struct OfxMultiThreadSuiteV1 {
    pub multiThread: unsafe extern "C" fn(
        func: Option<OfxThreadFunctionV1>,
        nThreads: c_uint,
        customArg: *mut c_void,
    ) -> OfxStatus,
    pub multiThreadNumCPUs: unsafe extern "C" fn(nCPUs: *mut c_uint) -> OfxStatus,
    pub multiThreadIndex: unsafe extern "C" fn(threadIndex: *mut c_uint) -> OfxStatus,
    pub multiThreadIsSpawnedThread: unsafe extern "C" fn() -> c_int,
    pub mutexCreate:
        unsafe extern "C" fn(mutex: *mut OfxMutexHandle, lockCount: c_int) -> OfxStatus,
    pub mutexDestroy: unsafe extern "C" fn(mutex: OfxMutexHandle) -> OfxStatus,
    pub mutexLock: unsafe extern "C" fn(mutex: OfxMutexHandle) -> OfxStatus,
    pub mutexUnLock: unsafe extern "C" fn(mutex: OfxMutexHandle) -> OfxStatus,
    pub mutexTryLock: unsafe extern "C" fn(mutex: OfxMutexHandle) -> OfxStatus,
}

/// `OfxMessageSuiteV1` (`ofxMessage.h`).
#[repr(C)]
pub struct OfxMessageSuiteV1 {
    pub message: unsafe extern "C" fn(
        handle: *mut c_void,
        messageType: *const c_char,
        messageId: *const c_char,
        format: *const c_char,
    ) -> OfxStatus,
    pub setPersistentMessage: unsafe extern "C" fn(
        handle: *mut c_void,
        messageType: *const c_char,
        messageId: *const c_char,
        format: *const c_char,
    ) -> OfxStatus,
    pub clearPersistentMessage: unsafe extern "C" fn(handle: *mut c_void) -> OfxStatus,
}
