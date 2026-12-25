import {
  LAYER_STYLE_KIND_LABELS,
  LAYER_STYLE_NUMBER_LABELS,
  parseLayerStyleAnimatableProperty,
} from './layer-style'

export type BuiltInAnimatableProperty =
  | 'x'
  | 'y'
  | 'width'
  | 'height'
  | 'anchorX'
  | 'anchorY'
  | 'rotation'
  | 'opacity'
  | 'cornerRadius'
  | 'cropLeft'
  | 'cropRight'
  | 'cropTop'
  | 'cropBottom'
  | 'cropSoftness'
  | 'volume'
  | 'textStyleScale'
  | 'fontSize'
  | 'lineHeight'
  | 'textPadding'
  | 'backgroundRadius'
  | 'textShadowOffsetX'
  | 'textShadowOffsetY'
  | 'textShadowBlur'
  | 'textPathFirstMargin'
  | 'textPathLastMargin'
  | 'strokeWidth'
  | 'trimPathStart'
  | 'trimPathEnd'
  | 'trimPathOffset'
  | 'taperStartWidth'
  | 'taperEndWidth'
  | 'taperStartLength'
  | 'taperEndLength'
  | 'maskExpansion'
  | 'framingX'
  | 'framingY'
  | 'z'
  | 'scaleX'
  | 'scaleY'
  | 'scaleZ'
  | 'anchorZ'
  | 'rotationX'
  | 'rotationY'
  | 'rotationZ'
  | 'pointOfInterestX'
  | 'pointOfInterestY'
  | 'pointOfInterestZ'
  | 'cameraZoom'
  | 'cameraFocusDistance'
  | 'cameraAperture'
  | 'cameraBlurLevel'
  | 'lightIntensity'
  | 'lightConeAngle'
  | 'lightConeFeather'
  | 'lightTargetX'
  | 'lightTargetY'
  | 'lightTargetZ'
  | 'lightDirectionX'
  | 'lightDirectionY'
  | 'lightDirectionZ'
  | 'particleBirthRate'
  | 'particleLongevity'
  | 'particleVelocity'
  | 'particleGravity'
  | 'particleSize'
  | 'particleSeed'

export type EffectAnimatableProperty = `effect:${string}:${string}:${string}`

/** `layerStyle:<kind>:<styleId>:<param>` (Rust `PropertyId::LayerStyle`). */
export type LayerStyleAnimatableProperty = `layerStyle:${string}:${string}:${string}`

/** `textAnimator:<animatorId>:<prop>` (Rust `PropertyId::TextAnimator`). */
export type TextAnimatorAnimatableProperty = `textAnimator:${string}:${string}`

/** `textSelector:<animatorId>:<selectorId>:<param>` (Rust `PropertyId::TextSelector`). */
export type TextSelectorAnimatableProperty = `textSelector:${string}:${string}:${string}`

/** Seconds of a nested composition's own time, on composition items (Rust `PropertyId::TimeRemap`). */
type TimeRemapAnimatableProperty = 'timeRemap'

export type PathVertexAnimatableComponent =
  | 'positionX'
  | 'positionY'
  | 'inX'
  | 'inY'
  | 'outX'
  | 'outY'

export type PathVertexAnimatableProperty =
  `pathVertex:${number}:${PathVertexAnimatableComponent}`

export type AnimatableProperty =
  | BuiltInAnimatableProperty
  | PathVertexAnimatableProperty
  | EffectAnimatableProperty
  | LayerStyleAnimatableProperty
  | TextAnimatorAnimatableProperty
  | TextSelectorAnimatableProperty
  | TimeRemapAnimatableProperty

export const ANIMATION_CORE_VERSION = 2 as const

export type VectorAnimatableProperty = 'position' | 'scale' | 'anchor'

const VECTOR_ANIMATABLE_PROPERTIES = new Set<VectorAnimatableProperty>([
  'position',
  'scale',
  'anchor',
])

export function isVectorAnimatableProperty(property: string): property is VectorAnimatableProperty {
  return VECTOR_ANIMATABLE_PROPERTIES.has(property as VectorAnimatableProperty)
}

export interface Vector2 {
  x: number
  y: number
}

export type TransformAnimatableProperty =
  | 'x'
  | 'y'
  | 'width'
  | 'height'
  | 'anchorX'
  | 'anchorY'
  | 'rotation'
  | 'opacity'
  | 'cornerRadius'

const TRANSFORM_ANIMATABLE_PROPERTIES = new Set<TransformAnimatableProperty>([
  'x',
  'y',
  'width',
  'height',
  'anchorX',
  'anchorY',
  'rotation',
  'opacity',
  'cornerRadius',
])

export function isTransformAnimatableProperty(
  property: AnimatableProperty | string,
): property is TransformAnimatableProperty {
  return TRANSFORM_ANIMATABLE_PROPERTIES.has(property as TransformAnimatableProperty)
}

export type ShapeAnimatableProperty =
  | 'trimPathStart'
  | 'trimPathEnd'
  | 'trimPathOffset'
  | 'taperStartWidth'
  | 'taperEndWidth'
  | 'taperStartLength'
  | 'taperEndLength'
  | 'maskExpansion'

const SHAPE_ANIMATABLE_PROPERTIES = new Set<ShapeAnimatableProperty>([
  'trimPathStart',
  'trimPathEnd',
  'trimPathOffset',
  'taperStartWidth',
  'taperEndWidth',
  'taperStartLength',
  'taperEndLength',
  'maskExpansion',
])

export function isShapeAnimatableProperty(
  property: AnimatableProperty | string,
): property is ShapeAnimatableProperty {
  return SHAPE_ANIMATABLE_PROPERTIES.has(property as ShapeAnimatableProperty)
}

export type LinkableAnimatableProperty = TransformAnimatableProperty | ShapeAnimatableProperty

export function isLinkableAnimatableProperty(
  property: AnimatableProperty | string,
): property is LinkableAnimatableProperty {
  return isTransformAnimatableProperty(property) || isShapeAnimatableProperty(property)
}

export type DirectLinkableProperty = LinkableAnimatableProperty | VectorAnimatableProperty

export function isDirectLinkableProperty(property: string): property is DirectLinkableProperty {
  return isLinkableAnimatableProperty(property) || isVectorAnimatableProperty(property)
}

export function areDirectLinkPropertiesCompatible(
  target: DirectLinkableProperty,
  source: DirectLinkableProperty,
): boolean {
  return isVectorAnimatableProperty(target) === isVectorAnimatableProperty(source)
}

const VECTOR_LINK_COMPONENTS: Record<
  VectorAnimatableProperty,
  readonly [TransformAnimatableProperty, TransformAnimatableProperty]
> = {
  position: ['x', 'y'],
  scale: ['width', 'height'],
  anchor: ['anchorX', 'anchorY'],
}

export function getVectorAnimatablePropertyComponents(
  property: VectorAnimatableProperty,
): readonly [TransformAnimatableProperty, TransformAnimatableProperty] {
  return VECTOR_LINK_COMPONENTS[property]
}

export function doDirectLinkTargetsConflict(
  left: DirectLinkableProperty,
  right: DirectLinkableProperty,
): boolean {
  if (left === right) return true
  if (isVectorAnimatableProperty(left)) {
    return VECTOR_LINK_COMPONENTS[left].includes(right as TransformAnimatableProperty)
  }
  if (isVectorAnimatableProperty(right)) {
    return VECTOR_LINK_COMPONENTS[right].includes(left as TransformAnimatableProperty)
  }
  return false
}

export type CropAnimatableProperty =
  | 'cropLeft'
  | 'cropRight'
  | 'cropTop'
  | 'cropBottom'
  | 'cropSoftness'

export interface DirectPropertyLink {
  type: 'link'
  targetProperty: DirectLinkableProperty
  sourceItemId: string
  sourceProperty: DirectLinkableProperty
  enabled: boolean
  timeOffsetFrames: number
}

/**
 * An expression on a property, compiled and evaluated only by the Rust session. `language: 'ae'`
 * marks After Effects syntax; without it the source is the 0.1.11 dialect older projects wrote.
 */
export interface PropertyExpression {
  type: 'expression'
  targetProperty: DirectLinkableProperty
  source: string
  enabled: boolean
  language?: 'ae'
}

export type StoredPropertyExpression = PropertyExpression | DirectPropertyLink

export const EXPRESSION_CONTROL_KINDS = [
  'slider',
  'angle',
  'point',
  'point3d',
  'checkbox',
  'color',
  'layer',
] as const

export type ExpressionControlKind = (typeof EXPRESSION_CONTROL_KINDS)[number]

export function isExpressionControlKind(value: string): value is ExpressionControlKind {
  return (EXPRESSION_CONTROL_KINDS as readonly string[]).includes(value)
}

/** An Expression Control's value as project JSON writes it, by kind. */
export interface ExpressionControlValueByKind {
  slider: number
  angle: number
  point: [number, number]
  point3d: [number, number, number]
  checkbox: boolean
  /** Straight RGBA, each channel 0..1. */
  color: [number, number, number, number]
  /** The id of a layer in the same composition, or `''` for none. */
  layer: string
}

/**
 * A named value on a layer that expressions read After Effects style (`effect("Accent")("Color")`).
 * Its property key is `control:<kind>:<id>`; sliders, angles and points can carry keyframe lanes
 * under that key. The session owns controls: only `setExpressionControl` and
 * `removeExpressionControl` change them, and document patches carry them unchanged.
 */
export type ExpressionControl = {
  [K in ExpressionControlKind]: {
    id: string
    name: string
    kind: K
    value: ExpressionControlValueByKind[K]
  }
}[ExpressionControlKind]

export function getDirectPropertyLinks(
  itemKeyframes: Pick<ItemKeyframes, 'propertyLinks' | 'expressions'> | undefined,
): readonly DirectPropertyLink[] {
  if (!itemKeyframes) return []
  const legacyLinks = (itemKeyframes.expressions ?? []).filter(
    (entry): entry is DirectPropertyLink => entry.type === 'link',
  )
  return [...(itemKeyframes.propertyLinks ?? []), ...legacyLinks]
}

export function getPropertyExpressions(
  itemKeyframes: Pick<ItemKeyframes, 'expressions'> | undefined,
): readonly PropertyExpression[] {
  return (itemKeyframes?.expressions ?? []).filter(
    (entry): entry is PropertyExpression => entry.type === 'expression',
  )
}

type BasicEasingType = 'linear' | 'ease-in' | 'ease-out' | 'ease-in-out' | 'hold'

type AdvancedEasingType = 'cubic-bezier' | 'spring'

export type EasingType = BasicEasingType | AdvancedEasingType

export interface BezierControlPoints {
  x1: number
  y1: number
  x2: number
  y2: number
}

export interface SpringParameters {
  tension: number
  friction: number
  mass: number
}

export interface AnimationKeyframeSource {
  applicationId: string
  kind: 'built-in-preset' | 'saved-preset'
  presetId: string
  presetName: string
}

export interface EasingConfig {
  type: EasingType
  bezier?: BezierControlPoints
  spring?: SpringParameters
}

export interface Keyframe {
  id: string
  frame: number
  value: number
  easing: EasingType
  easingConfig?: EasingConfig
  source?: AnimationKeyframeSource
}

export interface TemporalEaseHandle {
  speed: number
  influence: number
}

export interface TemporalEase {
  in?: TemporalEaseHandle
  out?: TemporalEaseHandle
}

export interface SpatialBezierTangents {
  inTangent: Vector2
  outTangent: Vector2
  continuous?: boolean
}

export interface VectorKeyframe {
  id: string
  frame: number
  value: Vector2
  easing: EasingType
  easingConfig?: EasingConfig
  temporalEase?: TemporalEase
  spatial?: SpatialBezierTangents
  source?: AnimationKeyframeSource
}

export function cloneVectorKeyframe(
  keyframe: VectorKeyframe,
  updates: Partial<Pick<VectorKeyframe, 'id' | 'frame'>> = {},
): VectorKeyframe {
  return {
    ...keyframe,
    ...updates,
    value: { ...keyframe.value },
    ...(keyframe.temporalEase && {
      temporalEase: {
        ...(keyframe.temporalEase.in && { in: { ...keyframe.temporalEase.in } }),
        ...(keyframe.temporalEase.out && { out: { ...keyframe.temporalEase.out } }),
      },
    }),
    ...(keyframe.spatial && {
      spatial: {
        ...keyframe.spatial,
        inTangent: { ...keyframe.spatial.inTangent },
        outTangent: { ...keyframe.spatial.outTangent },
      },
    }),
  }
}

export interface VectorPropertyKeyframes {
  property: VectorAnimatableProperty
  keyframes: VectorKeyframe[]
}

export interface KeyframeRef {
  itemId: string
  property: AnimatableProperty
  keyframeId: string
}

export interface KeyframeClipboard {
  keyframes: Array<{
    property: AnimatableProperty
    frame: number
    value: number
    easing: EasingType
    easingConfig?: EasingConfig
    vector?: Pick<VectorKeyframe, 'value' | 'spatial' | 'temporalEase'>
  }>
  sourceItemId?: string
  originFrame: number
  sourceRefs: KeyframeRef[]
}

export interface PropertyKeyframes {
  property: AnimatableProperty
  keyframes: Keyframe[]
}

export interface ItemKeyframes {
  itemId: string
  animationVersion?: typeof ANIMATION_CORE_VERSION
  properties: PropertyKeyframes[]
  vectorProperties?: VectorPropertyKeyframes[]
  separatedVectorProperties?: VectorAnimatableProperty[]
  propertyLinks?: DirectPropertyLink[]
  expressions?: StoredPropertyExpression[]
  controls?: ExpressionControl[]
}

const BUILT_IN_PROPERTY_LABELS: Record<BuiltInAnimatableProperty, string> = {
  x: 'X Position',
  y: 'Y Position',
  width: 'Width',
  height: 'Height',
  anchorX: 'Anchor X',
  anchorY: 'Anchor Y',
  rotation: 'Rotation',
  opacity: 'Opacity',
  cornerRadius: 'Layer Radius',
  cropLeft: 'Crop Left',
  cropRight: 'Crop Right',
  cropTop: 'Crop Top',
  cropBottom: 'Crop Bottom',
  cropSoftness: 'Crop Softness',
  volume: 'Volume (dB)',
  textStyleScale: 'Style Preset Scale',
  fontSize: 'Font Size',
  lineHeight: 'Line Height',
  textPadding: 'Text Padding',
  backgroundRadius: 'Background Radius',
  textShadowOffsetX: 'Shadow X',
  textShadowOffsetY: 'Shadow Y',
  textShadowBlur: 'Shadow Blur',
  textPathFirstMargin: 'Path First Margin',
  textPathLastMargin: 'Path Last Margin',
  strokeWidth: 'Stroke Width',
  trimPathStart: 'Trim Paths Start',
  trimPathEnd: 'Trim Paths End',
  trimPathOffset: 'Trim Paths Offset',
  taperStartWidth: 'Taper Start Width',
  taperEndWidth: 'Taper End Width',
  taperStartLength: 'Taper Start Length',
  taperEndLength: 'Taper End Length',
  maskExpansion: 'Mask Expansion',
  framingX: 'Stabilization Framing X',
  framingY: 'Stabilization Framing Y',
  z: 'Z Position',
  scaleX: 'Scale X',
  scaleY: 'Scale Y',
  scaleZ: 'Scale Z',
  anchorZ: 'Anchor Z',
  rotationX: 'Rotation X',
  rotationY: 'Rotation Y',
  rotationZ: 'Rotation Z',
  pointOfInterestX: 'Point of Interest X',
  pointOfInterestY: 'Point of Interest Y',
  pointOfInterestZ: 'Point of Interest Z',
  cameraZoom: 'Camera Zoom',
  cameraFocusDistance: 'Focus Distance',
  cameraAperture: 'Aperture',
  cameraBlurLevel: 'Blur Level',
  lightIntensity: 'Intensity',
  lightConeAngle: 'Cone Angle',
  lightConeFeather: 'Cone Feather',
  lightTargetX: 'Target X',
  lightTargetY: 'Target Y',
  lightTargetZ: 'Target Z',
  lightDirectionX: 'Direction X',
  lightDirectionY: 'Direction Y',
  lightDirectionZ: 'Direction Z',
  particleBirthRate: 'Birth Rate',
  particleLongevity: 'Lifetime',
  particleVelocity: 'Initial Speed',
  particleGravity: 'Gravity Y',
  particleSize: 'Particle Size',
  particleSeed: 'Random Seed',
}

const BUILT_IN_ANIMATABLE_PROPERTIES = new Set<BuiltInAnimatableProperty>(
  Object.keys(BUILT_IN_PROPERTY_LABELS) as BuiltInAnimatableProperty[],
)

export function isBuiltInAnimatableProperty(
  property: AnimatableProperty | string,
): property is BuiltInAnimatableProperty {
  return BUILT_IN_ANIMATABLE_PROPERTIES.has(property as BuiltInAnimatableProperty)
}

export function buildEffectAnimatableProperty(
  gpuEffectType: string,
  effectId: string,
  paramKey: string,
): EffectAnimatableProperty {
  return `effect:${gpuEffectType}:${effectId}:${paramKey}`
}

export function parseEffectAnimatableProperty(
  property: AnimatableProperty | string,
): { gpuEffectType: string; effectId: string; paramKey: string } | null {
  if (!property.startsWith('effect:')) {
    return null
  }

  const [, gpuEffectType = '', effectId = '', paramKey = ''] = property.split(':')
  if (!gpuEffectType || !effectId || !paramKey) {
    return null
  }

  return { gpuEffectType, effectId, paramKey }
}

export function isEffectAnimatableProperty(
  property: AnimatableProperty | string,
): property is EffectAnimatableProperty {
  return parseEffectAnimatableProperty(property) !== null
}

export function buildPathVertexAnimatableProperty(
  vertexIndex: number,
  component: PathVertexAnimatableComponent,
): PathVertexAnimatableProperty {
  return `pathVertex:${vertexIndex}:${component}`
}

export function parsePathVertexAnimatableProperty(
  property: AnimatableProperty | string,
): { vertexIndex: number; component: PathVertexAnimatableComponent } | null {
  const match = /^pathVertex:(\d+):(positionX|positionY|inX|inY|outX|outY)$/.exec(property)
  if (!match) return null
  return {
    vertexIndex: Number(match[1]),
    component: match[2] as PathVertexAnimatableComponent,
  }
}

export function isPathVertexAnimatableProperty(
  property: AnimatableProperty | string,
): property is PathVertexAnimatableProperty {
  return parsePathVertexAnimatableProperty(property) !== null
}

function getAnimatablePropertyLabel(property: AnimatableProperty): string {
  if (isBuiltInAnimatableProperty(property)) {
    return BUILT_IN_PROPERTY_LABELS[property]
  }

  const pathVertex = parsePathVertexAnimatableProperty(property)
  if (pathVertex) {
    const componentLabels: Record<PathVertexAnimatableComponent, string> = {
      positionX: 'X',
      positionY: 'Y',
      inX: 'In X',
      inY: 'In Y',
      outX: 'Out X',
      outY: 'Out Y',
    }
    return `Vertex ${pathVertex.vertexIndex + 1} ${componentLabels[pathVertex.component]}`
  }

  if (property === 'timeRemap') return 'Time Remap'
  const layerStyle = parseLayerStyleAnimatableProperty(property)
  if (layerStyle) {
    return `${LAYER_STYLE_KIND_LABELS[layerStyle.kind]} ${LAYER_STYLE_NUMBER_LABELS[layerStyle.param]}`
  }

  const parsed = parseEffectAnimatableProperty(property)
  if (!parsed) {
    return property
  }

  return parsed.paramKey
}

export const PROPERTY_LABELS = new Proxy<Record<string, string>>(
  { ...BUILT_IN_PROPERTY_LABELS },
  {
    get(target, prop) {
      if (typeof prop !== 'string') {
        return undefined
      }

      return target[prop] ?? getAnimatablePropertyLabel(prop as AnimatableProperty)
    },
  },
) as Record<AnimatableProperty, string>

export const DEFAULT_SPRING_PARAMS: SpringParameters = {
  tension: 170,
  friction: 26,
  mass: 1,
}

export const DEFAULT_BEZIER_POINTS: BezierControlPoints = {
  x1: 0.42,
  y1: 0,
  x2: 0.58,
  y2: 1,
}
