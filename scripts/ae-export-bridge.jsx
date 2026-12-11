/*
 * After Effects ExtendScript Exporter -> Video Editor 2.1 Bridge JSON
 *
 * Compatible with ES3 ExtendScript (Adobe After Effects CS6 through CC 2026).
 * Exports the active composition (and all referenced nested precompositions) into a
 * versioned JSON interchange file (`aeBridgeVersion: "1.0"`) capturing:
 *   - Compositions (dimensions, fps, duration, background color, markers)
 *   - 2D & 3D layers (AV/footage, Solid, Shape, Text, Null, Adjustment, Precomp with
 *     collapseTransformations, 1-node & 2-node 3D Cameras, Point/Spot/Parallel/Ambient Lights)
 *   - Keyframes with cubic Bezier temporal ease / hold interpolation and spatial tangents
 *   - Layer parenting, track mattes, auto-orient, blend modes
 *   - Closed Bezier masks (modes, inversion, opacity, feather, expansion)
 *   - Text source properties and stacked Text Animators with Range Selectors
 *   - AE expressions and Expression Controls (Slider, Point, 3D Point, Angle, Checkbox, Color, Layer)
 *   - Explicit list of third-party / unsupported AE effects for structured import warnings
 *
 * Usage inside After Effects:
 *   File -> Scripts -> Run Script File... -> select `ae-export-bridge.jsx`
 */

(function () {
    "use strict";

    var AE_BRIDGE_VERSION = "1.0";

    // -------------------------------------------------------------------------
    // ES3 JSON serializer (ExtendScript lacks native JSON in older AE builds)
    // -------------------------------------------------------------------------
    function escapeJsonString(str) {
        var out = "\"";
        var i, ch, code;
        for (i = 0; i < str.length; i++) {
            ch = str.charAt(i);
            code = str.charCodeAt(i);
            if (ch === "\"") {
                out += "\\\"";
            } else if (ch === "\\") {
                out += "\\\\";
            } else if (ch === "\b") {
                out += "\\b";
            } else if (ch === "\f") {
                out += "\\f";
            } else if (ch === "\n") {
                out += "\\n";
            } else if (ch === "\r") {
                out += "\\r";
            } else if (ch === "\t") {
                out += "\\t";
            } else if (code < 0x20) {
                var hex = code.toString(16);
                while (hex.length < 4) {
                    hex = "0" + hex;
                }
                out += "\\u" + hex;
            } else {
                out += ch;
            }
        }
        return out + "\"";
    }

    function jsonStringify(val) {
        var t = typeof val;
        if (val === null || t === "undefined") {
            return "null";
        }
        if (t === "boolean") {
            return val ? "true" : "false";
        }
        if (t === "number") {
            if (!isFinite(val)) {
                return "null";
            }
            return String(val);
        }
        if (t === "string") {
            return escapeJsonString(val);
        }
        if (val instanceof Array) {
            var arrParts = [];
            for (var i = 0; i < val.length; i++) {
                arrParts.push(jsonStringify(val[i]));
            }
            return "[" + arrParts.join(",") + "]";
        }
        var objParts = [];
        for (var k in val) {
            if (val.hasOwnProperty(k) && typeof val[k] !== "undefined" && typeof val[k] !== "function") {
                objParts.push(escapeJsonString(String(k)) + ":" + jsonStringify(val[k]));
            }
        }
        return "{" + objParts.join(",") + "}";
    }

    // -------------------------------------------------------------------------
    // Enum & property serialization helpers
    // -------------------------------------------------------------------------
    function interpTypeToString(interp) {
        if (typeof KeyframeInterpolationType === "undefined") {
            return "linear";
        }
        if (interp === KeyframeInterpolationType.HOLD) {
            return "hold";
        }
        if (interp === KeyframeInterpolationType.BEZIER) {
            return "bezier";
        }
        return "linear";
    }

    function blendModeToString(mode) {
        if (typeof BlendingMode === "undefined") {
            return "normal";
        }
        if (mode === BlendingMode.MULTIPLY) return "multiply";
        if (mode === BlendingMode.SCREEN) return "screen";
        if (mode === BlendingMode.OVERLAY) return "overlay";
        if (mode === BlendingMode.DARKEN) return "darken";
        if (mode === BlendingMode.LIGHTEN) return "lighten";
        if (mode === BlendingMode.COLOR_DODGE || mode === BlendingMode.CLASSIC_COLOR_DODGE) return "color-dodge";
        if (mode === BlendingMode.COLOR_BURN || mode === BlendingMode.CLASSIC_COLOR_BURN) return "color-burn";
        if (mode === BlendingMode.HARD_LIGHT) return "hard-light";
        if (mode === BlendingMode.SOFT_LIGHT) return "soft-light";
        if (mode === BlendingMode.DIFFERENCE || mode === BlendingMode.CLASSIC_DIFFERENCE) return "difference";
        if (mode === BlendingMode.EXCLUSION) return "exclusion";
        if (mode === BlendingMode.ADD) return "add";
        return "normal";
    }

    function maskModeToString(mode) {
        if (typeof MaskMode === "undefined") {
            return "add";
        }
        if (mode === MaskMode.NONE) return "none";
        if (mode === MaskMode.SUBTRACT) return "subtract";
        if (mode === MaskMode.INTERSECT) return "intersect";
        if (mode === MaskMode.DIFFERENCE) return "difference";
        return "add";
    }

    function trackMatteToString(matteType) {
        if (typeof TrackMatteType === "undefined") {
            return "none";
        }
        if (matteType === TrackMatteType.ALPHA) return "alpha";
        if (matteType === TrackMatteType.ALPHA_INVERTED) return "alphaInverted";
        if (matteType === TrackMatteType.LUMA) return "luma";
        if (matteType === TrackMatteType.LUMA_INVERTED) return "lumaInverted";
        return "none";
    }

    function autoOrientToString(orient) {
        if (typeof AutoOrientType === "undefined") {
            return "off";
        }
        if (orient === AutoOrientType.ALONG_PATH) return "alongPath";
        if (orient === AutoOrientType.CAMERA_OR_POINT_OF_INTEREST) return "towardsCamera";
        return "off";
    }

    function lightTypeToString(lt) {
        if (typeof LightType === "undefined") {
            return "spot";
        }
        if (lt === LightType.POINT) return "point";
        if (lt === LightType.PARALLEL) return "parallel";
        if (lt === LightType.AMBIENT) return "ambient";
        return "spot";
    }

    function justificationToString(just) {
        if (typeof ParagraphJustification === "undefined") {
            return "left";
        }
        if (just === ParagraphJustification.CENTER_JUSTIFY) return "center";
        if (just === ParagraphJustification.RIGHT_JUSTIFY) return "right";
        return "left";
    }

    function rangeShapeToString(val) {
        if (val === 2) return "rampUp";
        if (val === 3) return "rampDown";
        if (val === 4) return "triangle";
        if (val === 5) return "round";
        if (val === 6) return "smooth";
        return "square";
    }

    function selectorBasisToString(val) {
        if (val === 2) return "charactersExcludingSpaces";
        if (val === 3) return "words";
        if (val === 4) return "lines";
        return "characters";
    }

    function normalizeValue(v) {
        if (v === null || typeof v === "undefined") {
            return null;
        }
        if (typeof v === "number" || typeof v === "boolean" || typeof v === "string") {
            return v;
        }
        if (v instanceof Array) {
            var arr = [];
            for (var i = 0; i < v.length; i++) {
                arr.push(normalizeValue(v[i]));
            }
            return arr;
        }
        // Shape object (mask / vector path)
        if (typeof v.vertices !== "undefined") {
            return {
                vertices: normalizeValue(v.vertices),
                inTangents: normalizeValue(v.inTangents),
                outTangents: normalizeValue(v.outTangents),
                closed: Boolean(v.closed)
            };
        }
        return String(v);
    }

    function safeProp(group, name) {
        if (!group) return null;
        try {
            return group.property(name);
        } catch (_e) {
            return null;
        }
    }

    function exportEaseArray(eases) {
        var out = [];
        if (!eases) return out;
        for (var i = 0; i < eases.length; i++) {
            out.push({
                speed: Number(eases[i].speed),
                influence: Number(eases[i].influence)
            });
        }
        return out;
    }

    function exportProperty(prop) {
        if (!prop) {
            return null;
        }
        var result = {
            value: null,
            expression: null,
            expressionEnabled: false,
            keyframes: []
        };
        try {
            result.value = normalizeValue(prop.value);
        } catch (_e1) {
            result.value = null;
        }
        try {
            if (prop.canSetExpression && prop.expression && prop.expression.length > 0) {
                result.expression = String(prop.expression);
                result.expressionEnabled = Boolean(prop.expressionEnabled);
            }
        } catch (_e2) {}

        var numKeys = 0;
        try {
            numKeys = prop.numKeys || 0;
        } catch (_e3) {
            numKeys = 0;
        }

        for (var k = 1; k <= numKeys; k++) {
            var kf = {
                time: Number(prop.keyTime(k)),
                value: normalizeValue(prop.keyValue(k)),
                inType: interpTypeToString(prop.keyInInterpolationType(k)),
                outType: interpTypeToString(prop.keyOutInterpolationType(k))
            };
            try {
                kf.inEase = exportEaseArray(prop.keyInTemporalEase(k));
                kf.outEase = exportEaseArray(prop.keyOutTemporalEase(k));
            } catch (_e4) {}
            try {
                if (
                    prop.propertyValueType === PropertyValueType.TwoD_SPATIAL ||
                    prop.propertyValueType === PropertyValueType.ThreeD_SPATIAL
                ) {
                    kf.inSpatialTangent = normalizeValue(prop.keyInSpatialTangent(k));
                    kf.outSpatialTangent = normalizeValue(prop.keyOutSpatialTangent(k));
                }
            } catch (_e5) {}
            result.keyframes.push(kf);
        }
        return result;
    }

    // -------------------------------------------------------------------------
    // Masks, Text, Shapes, Effects & Expression Controls
    // -------------------------------------------------------------------------
    function exportMasks(layer) {
        var masks = [];
        var maskParade = safeProp(layer, "ADBE Mask Parade");
        if (!maskParade) return masks;
        for (var i = 1; i <= maskParade.numProperties; i++) {
            var m = maskParade.property(i);
            var shapeProp = safeProp(m, "ADBE Mask Shape");
            var opacityProp = safeProp(m, "ADBE Mask Opacity");
            var featherProp = safeProp(m, "ADBE Mask Feather");
            var expansionProp = safeProp(m, "ADBE Mask Offset");
            var exportedShape = exportProperty(shapeProp);
            masks.push({
                name: String(m.name),
                mode: maskModeToString(m.maskMode),
                inverted: Boolean(m.inverted),
                path: exportedShape ? exportedShape.value : null,
                pathKeyframes: exportedShape ? exportedShape.keyframes : [],
                opacity: exportProperty(opacityProp),
                feather: exportProperty(featherProp),
                expansion: exportProperty(expansionProp)
            });
        }
        return masks;
    }

    function exportTextLayer(layer) {
        var textGroup = safeProp(layer, "ADBE Text Properties");
        if (!textGroup) return null;
        var docProp = safeProp(textGroup, "ADBE Text Document");
        var doc = null;
        try {
            doc = docProp ? docProp.value : null;
        } catch (_e) {}

        var sourceText = {
            text: doc ? String(doc.text) : "",
            font: doc && doc.font ? String(doc.font) : "Inter",
            fontSize: doc && doc.fontSize ? Number(doc.fontSize) : 64,
            fillColor: doc && doc.applyFill && doc.fillColor ? normalizeValue(doc.fillColor) : [1, 1, 1],
            strokeColor: doc && doc.applyStroke && doc.strokeColor ? normalizeValue(doc.strokeColor) : null,
            strokeWidth: doc && doc.applyStroke && doc.strokeWidth ? Number(doc.strokeWidth) : 0,
            justification: doc ? justificationToString(doc.justification) : "center",
            tracking: doc && typeof doc.tracking === "number" ? Number(doc.tracking) : 0,
            leading: doc && typeof doc.leading === "number" && doc.leading > 0 ? Number(doc.leading) : null,
            expression: docProp && docProp.expression ? String(docProp.expression) : null,
            expressionEnabled: docProp ? Boolean(docProp.expressionEnabled) : false
        };

        var animators = [];
        var animGroup = safeProp(textGroup, "ADBE Text Animators");
        if (animGroup) {
            for (var a = 1; a <= animGroup.numProperties; a++) {
                var anim = animGroup.property(a);
                var props = safeProp(anim, "ADBE Text Animator Properties");
                var sels = safeProp(anim, "ADBE Text Selectors");
                var animProps = {};
                if (props) {
                    var pPos = safeProp(props, "ADBE Text Position 3D");
                    var pScale = safeProp(props, "ADBE Text Scale 3D");
                    var pRot = safeProp(props, "ADBE Text Rotation");
                    var pTrack = safeProp(props, "ADBE Text Tracking Amount");
                    var pOpacity = safeProp(props, "ADBE Text Opacity");
                    var pFill = safeProp(props, "ADBE Text Fill Color");
                    if (pPos) animProps.position = exportProperty(pPos);
                    if (pScale) animProps.scale = exportProperty(pScale);
                    if (pRot) animProps.rotation = exportProperty(pRot);
                    if (pTrack) animProps.tracking = exportProperty(pTrack);
                    if (pOpacity) animProps.opacity = exportProperty(pOpacity);
                    if (pFill) animProps.fillColor = exportProperty(pFill);
                }
                var exportedSelectors = [];
                if (sels) {
                    for (var s = 1; s <= sels.numProperties; s++) {
                        var sel = sels.property(s);
                        if (sel.matchName === "ADBE Text Selector") {
                            var adv = safeProp(sel, "ADBE Text Range Advanced");
                            var unitsVal = adv ? safeProp(adv, "ADBE Text Range Units") : null;
                            var basedOnVal = adv ? safeProp(adv, "ADBE Text Range Type2") : null;
                            var shapeVal = adv ? safeProp(adv, "ADBE Text Range Shape") : null;
                            var smoothVal = adv ? safeProp(adv, "ADBE Text Smoothness") : null;
                            var easeHi = adv ? safeProp(adv, "ADBE Text Levels Max Ease") : null;
                            var easeLo = adv ? safeProp(adv, "ADBE Text Levels Min Ease") : null;
                            exportedSelectors.push({
                                name: String(sel.name),
                                start: exportProperty(safeProp(sel, "ADBE Text Percent Start")),
                                end: exportProperty(safeProp(sel, "ADBE Text Percent End")),
                                offset: exportProperty(safeProp(sel, "ADBE Text Percent Offset")),
                                units: unitsVal && unitsVal.value === 2 ? "index" : "percent",
                                basedOn: basedOnVal ? selectorBasisToString(basedOnVal.value) : "characters",
                                shape: shapeVal ? rangeShapeToString(shapeVal.value) : "square",
                                smoothness: smoothVal ? Number(smoothVal.value) : 100,
                                easeHigh: easeHi ? Number(easeHi.value) : 0,
                                easeLow: easeLo ? Number(easeLo.value) : 0
                            });
                        }
                    }
                }
                animators.push({
                    name: String(anim.name),
                    enabled: Boolean(anim.enabled),
                    properties: animProps,
                    selectors: exportedSelectors
                });
            }
        }

        return {
            sourceText: sourceText,
            animators: animators
        };
    }

    function exportShapeLayer(layer) {
        var root = safeProp(layer, "ADBE Root Vectors Group");
        if (!root) return null;
        var out = {
            shapeKind: "rectangle",
            fillColor: null,
            strokeColor: null,
            strokeWidth: 0,
            cornerRadius: 0,
            size: null,
            path: null
        };

        function walkVectors(group) {
            for (var i = 1; i <= group.numProperties; i++) {
                var item = group.property(i);
                var mn = item.matchName;
                if (mn === "ADBE Vector Group") {
                    var contents = safeProp(item, "ADBE Vectors Group");
                    if (contents) walkVectors(contents);
                } else if (mn === "ADBE Vector Shape - Rect") {
                    out.shapeKind = "rectangle";
                    var sz = safeProp(item, "ADBE Vector Rect Size");
                    var rd = safeProp(item, "ADBE Vector Rect Roundness");
                    if (sz) out.size = normalizeValue(sz.value);
                    if (rd) out.cornerRadius = Number(rd.value);
                } else if (mn === "ADBE Vector Shape - Ellipse") {
                    out.shapeKind = "ellipse";
                    var esz = safeProp(item, "ADBE Vector Ellipse Size");
                    if (esz) out.size = normalizeValue(esz.value);
                } else if (mn === "ADBE Vector Shape - Group") {
                    out.shapeKind = "path";
                    var vp = safeProp(item, "ADBE Vector Shape");
                    if (vp) out.path = normalizeValue(vp.value);
                } else if (mn === "ADBE Vector Graphic - Fill") {
                    var fc = safeProp(item, "ADBE Vector Fill Color");
                    if (fc) out.fillColor = normalizeValue(fc.value);
                } else if (mn === "ADBE Vector Graphic - Stroke") {
                    var sc = safeProp(item, "ADBE Vector Stroke Color");
                    var sw = safeProp(item, "ADBE Vector Stroke Width");
                    if (sc) out.strokeColor = normalizeValue(sc.value);
                    if (sw) out.strokeWidth = Number(sw.value);
                }
            }
        }
        walkVectors(root);
        return out;
    }

    var EXPRESSION_CONTROL_MAP = {
        "ADBE Slider Control": { kind: "slider", paramMatch: "ADBE Slider Control-0001" },
        "ADBE Point Control": { kind: "point", paramMatch: "ADBE Point Control-0001" },
        "ADBE Point3D Control": { kind: "point3d", paramMatch: "ADBE Point3D Control-0001" },
        "ADBE Angle Control": { kind: "angle", paramMatch: "ADBE Angle Control-0001" },
        "ADBE Checkbox Control": { kind: "checkbox", paramMatch: "ADBE Checkbox Control-0001" },
        "ADBE Color Control": { kind: "color", paramMatch: "ADBE Color Control-0001" },
        "ADBE Layer Control": { kind: "layer", paramMatch: "ADBE Layer Control-0001" }
    };

    function exportEffects(layer, compName, unsupportedAccumulator) {
        var effects = [];
        var controls = [];
        var fxParade = safeProp(layer, "ADBE Effect Parade");
        if (!fxParade) {
            return { effects: effects, expressionControls: controls };
        }
        for (var i = 1; i <= fxParade.numProperties; i++) {
            var fx = fxParade.property(i);
            var mn = String(fx.matchName || "");
            var ctrlSpec = EXPRESSION_CONTROL_MAP[mn];
            if (ctrlSpec) {
                var param = safeProp(fx, ctrlSpec.paramMatch) || (fx.numProperties >= 1 ? fx.property(1) : null);
                var exportedParam = exportProperty(param);
                controls.push({
                    name: String(fx.name),
                    matchName: mn,
                    kind: ctrlSpec.kind,
                    enabled: Boolean(fx.enabled),
                    property: exportedParam
                });
            } else {
                var fxRecord = {
                    name: String(fx.name),
                    matchName: mn,
                    enabled: Boolean(fx.enabled),
                    isExpressionControl: false
                };
                effects.push(fxRecord);
                unsupportedAccumulator.push({
                    compName: compName,
                    layerIndex: layer.index,
                    layerName: String(layer.name),
                    effectName: String(fx.name),
                    matchName: mn
                });
            }
        }
        return { effects: effects, expressionControls: controls };
    }

    // -------------------------------------------------------------------------
    // Composition & Layer Exporter
    // -------------------------------------------------------------------------
    function exportComposition(comp, visitedIds, allComps, unsupportedAccumulator) {
        var compId = "comp-" + String(comp.id);
        if (visitedIds[compId]) {
            return compId;
        }
        visitedIds[compId] = true;

        var fps = comp.frameRate > 0 ? Number(comp.frameRate) : 30;
        var markers = [];
        var markerProp = safeProp(comp, "marker");
        if (markerProp && markerProp.numKeys) {
            for (var m = 1; m <= markerProp.numKeys; m++) {
                var mv = markerProp.keyValue(m);
                markers.push({
                    time: Number(markerProp.keyTime(m)),
                    duration: mv && mv.duration ? Number(mv.duration) : 0,
                    comment: mv && mv.comment ? String(mv.comment) : ""
                });
            }
        }

        var layers = [];
        for (var i = 1; i <= comp.numLayers; i++) {
            var layer = comp.layer(i);
            var layerId = compId + "-layer-" + String(layer.index);
            var kind = "av";
            var sourceInfo = {};

            if (layer instanceof CameraLayer) {
                kind = "camera";
            } else if (layer instanceof LightLayer) {
                kind = "light";
            } else if (layer instanceof TextLayer) {
                kind = "text";
            } else if (layer instanceof ShapeLayer) {
                kind = "shape";
            } else if (layer.nullLayer) {
                kind = "null";
            } else if (layer.adjustmentLayer) {
                kind = "adjustment";
            } else if (layer.source && layer.source instanceof CompItem) {
                kind = "precomp";
                sourceInfo.precompId = exportComposition(
                    layer.source,
                    visitedIds,
                    allComps,
                    unsupportedAccumulator
                );
                sourceInfo.width = Number(layer.source.width);
                sourceInfo.height = Number(layer.source.height);
            } else if (layer.source && layer.source.mainSource && layer.source.mainSource instanceof SolidSource) {
                kind = "solid";
                sourceInfo.solidColor = normalizeValue(layer.source.mainSource.color);
                sourceInfo.width = Number(layer.source.width);
                sourceInfo.height = Number(layer.source.height);
            } else if (layer.source && layer.source.mainSource && layer.source.mainSource instanceof FileSource) {
                kind = "av";
                sourceInfo.footagePath = layer.source.file ? String(layer.source.file.fsName) : "";
                sourceInfo.isStill = Boolean(layer.source.mainSource.isStill);
                sourceInfo.width = Number(layer.source.width);
                sourceInfo.height = Number(layer.source.height);
            }

            var xformGroup = safeProp(layer, "ADBE Transform Group");
            var transform = {
                anchorPoint: exportProperty(safeProp(xformGroup, "ADBE Anchor Point")),
                position: exportProperty(safeProp(xformGroup, "ADBE Position")),
                scale: exportProperty(safeProp(xformGroup, "ADBE Scale")),
                rotation: exportProperty(safeProp(xformGroup, "ADBE Rotate Z")),
                xRotation: exportProperty(safeProp(xformGroup, "ADBE Rotate X")),
                yRotation: exportProperty(safeProp(xformGroup, "ADBE Rotate Y")),
                zRotation: exportProperty(safeProp(xformGroup, "ADBE Rotate Z")),
                orientation: exportProperty(safeProp(xformGroup, "ADBE Orientation")),
                opacity: exportProperty(safeProp(xformGroup, "ADBE Opacity"))
            };

            var fxBundle = exportEffects(layer, String(comp.name), unsupportedAccumulator);

            var layerObj = {
                id: layerId,
                index: Number(layer.index),
                name: String(layer.name),
                kind: kind,
                enabled: Boolean(layer.enabled),
                threeDLayer: Boolean(layer.threeDLayer || kind === "camera" || kind === "light"),
                guideLayer: Boolean(layer.guideLayer),
                collapseTransformations: Boolean(layer.collapseTransformation),
                blendingMode: kind === "camera" || kind === "light" ? "normal" : blendModeToString(layer.blendingMode),
                inPoint: Number(layer.inPoint),
                outPoint: Number(layer.outPoint),
                startTime: Number(layer.startTime),
                stretch: Number(layer.stretch),
                parentIndex: layer.parent ? Number(layer.parent.index) : null,
                trackMatteType: kind === "camera" || kind === "light" ? "none" : trackMatteToString(layer.trackMatteType),
                autoOrient: autoOrientToString(layer.autoOrient),
                source: sourceInfo,
                transform: transform,
                masks: exportMasks(layer),
                effects: fxBundle.effects,
                expressionControls: fxBundle.expressionControls
            };

            if (kind === "text") {
                layerObj.text = exportTextLayer(layer);
            } else if (kind === "shape") {
                layerObj.shape = exportShapeLayer(layer);
            } else if (kind === "camera") {
                var camOpts = safeProp(layer, "ADBE Camera Options Group");
                var poi = safeProp(xformGroup, "ADBE Point of Interest");
                var hasPoi = false;
                try {
                    hasPoi = poi !== null && poi.canSetExpression;
                } catch (_ePoi) {}
                layerObj.camera = {
                    mode: hasPoi ? "twoNode" : "oneNode",
                    pointOfInterest: exportProperty(poi),
                    zoom: exportProperty(safeProp(camOpts, "ADBE Camera Zoom")),
                    depthOfField: exportProperty(safeProp(camOpts, "ADBE Camera Depth of Field")),
                    focusDistance: exportProperty(safeProp(camOpts, "ADBE Camera Focus Distance")),
                    aperture: exportProperty(safeProp(camOpts, "ADBE Camera Aperture")),
                    blurLevel: exportProperty(safeProp(camOpts, "ADBE Camera Blur Level")),
                    filmSizeMm: 36.0
                };
            } else if (kind === "light") {
                var lightOpts = safeProp(layer, "ADBE Light Options Group");
                layerObj.light = {
                    lightType: lightTypeToString(layer.lightType),
                    pointOfInterest: exportProperty(safeProp(xformGroup, "ADBE Point of Interest")),
                    intensity: exportProperty(safeProp(lightOpts, "ADBE Light Intensity")),
                    color: exportProperty(safeProp(lightOpts, "ADBE Light Color")),
                    coneAngle: exportProperty(safeProp(lightOpts, "ADBE Light Cone Angle")),
                    coneFeather: exportProperty(safeProp(lightOpts, "ADBE Light Cone Feather")),
                    falloff: exportProperty(safeProp(lightOpts, "ADBE Light Falloff Type")),
                    radius: exportProperty(safeProp(lightOpts, "ADBE Light Falloff Start")),
                    falloffDistance: exportProperty(safeProp(lightOpts, "ADBE Light Falloff Distance")),
                    castsShadows: exportProperty(safeProp(lightOpts, "ADBE Casts Shadows")),
                    shadowDarkness: exportProperty(safeProp(lightOpts, "ADBE Light Shadow Darkness")),
                    shadowDiffusion: exportProperty(safeProp(lightOpts, "ADBE Light Shadow Diffusion"))
                };
            }

            layers.push(layerObj);
        }

        allComps.push({
            id: compId,
            name: String(comp.name),
            width: Number(comp.width),
            height: Number(comp.height),
            fps: fps,
            duration: Number(comp.duration),
            workAreaStart: Number(comp.workAreaStart),
            workAreaDuration: Number(comp.workAreaDuration),
            backgroundColor: normalizeValue(comp.bgColor),
            markers: markers,
            layers: layers
        });

        return compId;
    }

    function main() {
        if (typeof app === "undefined" || !app.project) {
            alert("No open After Effects project found.");
            return;
        }
        var activeComp = app.project.activeItem;
        if (!activeComp || !(activeComp instanceof CompItem)) {
            alert("Select or open a composition before running Video Editor Bridge Export.");
            return;
        }

        var outFile = File.saveDialog(
            "Export After Effects Composition for Video Editor 2.1",
            "AE Bridge JSON:*.aebridge.json;*.json"
        );
        if (!outFile) {
            return;
        }

        var visited = {};
        var compositions = [];
        var unsupportedEffects = [];
        var activeCompId = exportComposition(activeComp, visited, compositions, unsupportedEffects);

        var payload = {
            aeBridgeVersion: AE_BRIDGE_VERSION,
            afterEffectsVersion: String(app.version || ""),
            projectName: app.project.file ? String(app.project.file.name) : String(activeComp.name),
            activeCompId: activeCompId,
            compositions: compositions,
            unsupportedEffects: unsupportedEffects
        };

        outFile.encoding = "UTF-8";
        if (!outFile.open("w")) {
            alert("Could not open output file for writing: " + outFile.fsName);
            return;
        }
        outFile.write(jsonStringify(payload));
        outFile.close();

        var msg =
            "Exported " +
            compositions.length +
            " composition(s) to:\n" +
            outFile.fsName +
            "\nUnsupported third-party effects flagged: " +
            unsupportedEffects.length;
        alert(msg);
    }

    main();
})();
