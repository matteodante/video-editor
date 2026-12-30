import { useGizmoStore } from '@/features/editor/deps/preview'
import { memo, useCallback, useEffect, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Diamond, Sparkles } from 'lucide-react'
import { create } from 'zustand'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { Switch } from '@/components/ui/switch'
import { Label } from '@/components/ui/label'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { cn } from '@/shared/ui/cn'
import {
  KeyframeToggle,
  PARTICLE_EVALUATED_PROPERTIES,
  getAutoKeyframeOperation,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
  useSessionEvaluatedItem,
  type AutoKeyframeOperation,
} from '@/features/editor/deps/keyframes'
import {
  applyKeyedAndStored,
  removeKeyframe,
  useCompositionNavigationStore,
  useKeyframesStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { PropertySection } from '../components'
import {
  dispatchItemMetadataPatch,
  readItemFieldFromDoc,
  readItemMetadataRecord,
} from './item-patch'
import {
  DEFAULT_PARTICLE_SYSTEM_CONFIG,
  ParticleEmitterInspector,
  normalizeParticleConfig,
  type ParticleSystemConfig,
} from '../../particles'

interface ParticleUiState {
  configsByItemId: Record<string, ParticleSystemConfig>
  enabledByItemId: Record<string, boolean>
  setEnabled: (itemId: string, enabled: boolean) => void
  setConfig: (itemId: string, config: ParticleSystemConfig) => void
  hydrateFromSession: (itemId: string, persisted: ParticleSystemConfig | null) => void
}

function rawPeakSizeOf(stops: ParticleSystemConfig['visual']['sizeOverLife']): number {
  return stops.reduce((acc, [, size]) => Math.max(acc, size), 0)
}

function peakSizeOf(config: ParticleSystemConfig): number {
  const peak = rawPeakSizeOf(config.visual.sizeOverLife)
  return peak > 0 ? peak : 8
}

/** Index of the peak-alpha color stop (fallback 0) so fade-in presets pick their visible color. */
export function dominantColorStopIndex(config: ParticleSystemConfig): number {
  const stops = config.visual.colorOverLife
  if (stops.length === 0) return 0
  let bestIdx = 0
  let bestAlpha = stops[0]![1][3]
  for (let i = 1; i < stops.length; i += 1) {
    const a = stops[i]![1][3]
    if (a > bestAlpha) {
      bestAlpha = a
      bestIdx = i
    }
  }
  return bestIdx
}

/**
 * Base RGBA seed for `particleColor`: RGB from the peak-alpha stop and `alpha = 1.0` (identity
 * opacity multiplier so fade-in presets like Snow/Dust/Smoke stay visible when color is keyed).
 */
export function baseParticleColorOf(config: ParticleSystemConfig): [number, number, number, number] {
  const stops = config.visual.colorOverLife
  if (stops.length === 0) return [1, 1, 1, 1]
  const [, rgba] = stops[dominantColorStopIndex(config)]!
  return [rgba[0], rgba[1], rgba[2], 1]
}

function scaleSizeStops(
  stops: ParticleSystemConfig['visual']['sizeOverLife'],
  targetPeak: number,
): Array<[number, number]> {
  const currentPeak = rawPeakSizeOf(stops)
  if (currentPeak <= 1e-6) return stops.map(([t]) => [t, Math.max(0, targetPeak)])
  const ratio = Math.max(0, targetPeak) / currentPeak
  return stops.map(([t, s]) => [t, Number((s * ratio).toFixed(2))])
}

function hasAnimatedParticleLane(keyframes: ItemKeyframes | undefined, property: string): boolean {
  if (!keyframes) return false
  if (keyframes.properties.some((p) => (p.property as string) === property && p.keyframes.length > 0)) {
    return true
  }
  if (keyframes.propertyLinks?.some((l) => l.enabled && (l.targetProperty as string) === property)) {
    return true
  }
  if (keyframes.expressions?.some((e) => e.enabled && (e.targetProperty as string) === property)) {
    return true
  }
  return false
}

function asColorRgba(value: unknown): [number, number, number, number] | null {
  if (
    Array.isArray(value) &&
    value.length >= 3 &&
    typeof value[0] === 'number' &&
    typeof value[1] === 'number' &&
    typeof value[2] === 'number' &&
    Number.isFinite(value[0]) &&
    Number.isFinite(value[1]) &&
    Number.isFinite(value[2])
  ) {
    const a = typeof value[3] === 'number' && Number.isFinite(value[3]) ? value[3] : 1
    return [value[0], value[1], value[2], a]
  }
  return null
}

function rgbaToHex8(rgba: readonly [number, number, number, number]): string {
  const ch = (v: number) => Math.round(Math.max(0, Math.min(1, v)) * 255).toString(16).padStart(2, '0')
  return `#${ch(rgba[0])}${ch(rgba[1])}${ch(rgba[2])}${ch(rgba[3])}`
}

function rgbEqual(
  a: readonly [number, number, number, number] | undefined,
  b: readonly [number, number, number, number] | undefined,
): boolean {
  if (!a || !b) return a === b
  return (
    Math.abs(a[0] - b[0]) <= 1e-4 &&
    Math.abs(a[1] - b[1]) <= 1e-4 &&
    Math.abs(a[2] - b[2]) <= 1e-4
  )
}

function sizeStopsEqual(
  a: ParticleSystemConfig['visual']['sizeOverLife'],
  b: ParticleSystemConfig['visual']['sizeOverLife'],
): boolean {
  if (a.length !== b.length) return false
  return a.every(([t, s], i) => Math.abs(t - b[i]![0]) <= 1e-6 && Math.abs(s - b[i]![1]) <= 1e-6)
}

/**
 * Prevents scaled animated `particleSize` curves from clobbering the persisted base `sizeOverLife`
 * stops when the user edits stops or unrelated fields while `particleSize` is animated.
 */
export function reconcileParticleSizeStops(
  baseStops: ParticleSystemConfig['visual']['sizeOverLife'],
  shownStops: ParticleSystemConfig['visual']['sizeOverLife'],
  nextStops: ParticleSystemConfig['visual']['sizeOverLife'],
  hasSizeLane: boolean,
  evaluatedShownPeak?: number,
): ParticleSystemConfig['visual']['sizeOverLife'] {
  if (!hasSizeLane) return nextStops
  if (sizeStopsEqual(nextStops, shownStops)) return baseStops
  const basePeak = rawPeakSizeOf(baseStops)
  const shownPeak =
    evaluatedShownPeak !== undefined && Number.isFinite(evaluatedShownPeak)
      ? Math.max(0, evaluatedShownPeak)
      : rawPeakSizeOf(shownStops)
  if (shownPeak <= 1e-6 || basePeak <= 1e-6) return baseStops
  const invRatio = basePeak / shownPeak
  return nextStops.map(([t, s]) => [t, Number((Math.max(0, s) * invRatio).toFixed(2))])
}

function parseParticleSystemConfig(raw: unknown): ParticleSystemConfig | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const candidate = raw as Partial<ParticleSystemConfig>
  if (!candidate.emitterShape && typeof candidate.birthRate !== 'number') return null
  return normalizeParticleConfig({
    ...DEFAULT_PARTICLE_SYSTEM_CONFIG,
    ...candidate,
    physics: {
      ...DEFAULT_PARTICLE_SYSTEM_CONFIG.physics,
      ...(candidate.physics && typeof candidate.physics === 'object' ? candidate.physics : {}),
    },
    visual: {
      ...DEFAULT_PARTICLE_SYSTEM_CONFIG.visual,
      ...(candidate.visual && typeof candidate.visual === 'object' ? candidate.visual : {}),
    },
  })
}

export function evaluateParticleConfigAtFrame(
  base: ParticleSystemConfig,
  from: number,
  frame: number,
  evaluated: ReturnType<typeof useSessionEvaluatedItem>,
  keyframes: ItemKeyframes | undefined,
): ParticleSystemConfig {
  const evalProp = (property: AnimatableProperty, fallback: number): number => {
    const fromRust = evaluated?.properties[property]
    if (typeof fromRust === 'number' && Number.isFinite(fromRust)) return fromRust
    const lane = getPropertyKeyframes(keyframes, property)
    return lane.length > 0 ? resolveKeyframedScalarValue(lane, frame - from, fallback) : fallback
  }
  const hasSizeLane = hasAnimatedParticleLane(keyframes, 'particleSize')
  const basePeak = peakSizeOf(base)
  const nextPeak = hasSizeLane ? evalProp('particleSize', basePeak) : basePeak
  const hasColorLane = hasAnimatedParticleLane(keyframes, 'particleColor')
  const evaluatedColor = hasColorLane ? asColorRgba(evaluated?.properties.particleColor) : null
  const dominantIdx = dominantColorStopIndex(base)
  const nextColorStops =
    evaluatedColor && base.visual.colorOverLife.length > 0
      ? base.visual.colorOverLife.map((stop, idx): readonly [number, readonly [number, number, number, number]] =>
          idx === dominantIdx
            ? [stop[0], [evaluatedColor[0], evaluatedColor[1], evaluatedColor[2], stop[1][3]]]
            : stop,
        )
      : base.visual.colorOverLife
  return {
    ...base,
    birthRate: Math.max(0, evalProp('particleBirthRate', base.birthRate)),
    lifetimeSec: Math.max(0.05, evalProp('particleLongevity', base.lifetimeSec)),
    initialSpeed: Math.max(0, evalProp('particleVelocity', base.initialSpeed)),
    seed: Math.max(0, Math.round(evalProp('particleSeed', base.seed))),
    physics: {
      ...base.physics,
      gravity: [
        base.physics.gravity[0],
        evalProp('particleGravity', base.physics.gravity[1]),
        base.physics.gravity[2],
      ],
    },
    visual:
      hasSizeLane || evaluatedColor
        ? {
            ...base.visual,
            ...(hasSizeLane ? { sizeOverLife: scaleSizeStops(base.visual.sizeOverLife, nextPeak) } : {}),
            ...(evaluatedColor ? { colorOverLife: nextColorStops } : {}),
          }
        : base.visual,
  }
}

/** Commits scalar key ops, an optional `particleColor` keyframe, and base metadata as ONE undo step. */
export function commitParticleEditBundle(
  itemId: string,
  keyOps: AutoKeyframeOperation[],
  colorKeyCmd: Parameters<ReturnType<typeof useSessionStore.getState>['submitTypedCommand']>[0] | null,
  writeStored: (() => void) | null,
): void {
  const submitColor = colorKeyCmd
    ? () => useSessionStore.getState().submitTypedCommand(colorKeyCmd, { type: 'ADD_KEYFRAME' })
    : null
  const writeRest =
    submitColor && writeStored
      ? () => {
          submitColor()
          writeStored()
        }
      : (submitColor ?? writeStored)
  if (keyOps.length === 0 && submitColor && writeStored) {
    useSessionStore
      .getState()
      .runInTransaction(
        'particle-color-and-stored',
        { type: 'UPDATE_PARTICLE_SYSTEM', payload: { id: itemId } },
        writeRest!,
      )
    return
  }
  applyKeyedAndStored(keyOps, writeRest)
}

/** Keyframe diamond for `particleColor` (ColorRgba lane, matching `LightColorKeyToggle`). */
export function ParticleColorKeyToggle({
  item,
  color,
  compositionId,
}: {
  item: TimelineItem
  color: readonly [number, number, number, number]
  compositionId: string | null
}) {
  const { t } = useTranslation()
  const frame = usePlaybackStore((s) => s.currentFrame)
  const lane = useKeyframesStore((s) =>
    s.keyframesByItemId[item.id]?.properties.find((p) => (p.property as string) === 'particleColor'),
  )
  const relativeFrame = frame - item.from
  const isOutsideBounds = relativeFrame < 0 || relativeFrame >= item.durationInFrames
  const keyAtFrame = lane?.keyframes.find((k) => k.frame === relativeFrame)
  const hasKeyframe = keyAtFrame !== undefined
  const hasAnyKeyframes = (lane?.keyframes.length ?? 0) > 0

  const handleToggle = useCallback(() => {
    if (isOutsideBounds) return
    if (keyAtFrame) {
      removeKeyframe(item.id, 'particleColor' as AnimatableProperty, keyAtFrame.id)
      return
    }
    const scope = compositionId ? { composition_id: compositionId } : {}
    useSessionStore.getState().submitTypedCommand(
      {
        op: 'setKeyframe',
        ...scope,
        item_id: item.id,
        property: 'particleColor',
        frame: relativeFrame,
        value: rgbaToHex8(color),
        easing: 'linear',
      },
      { type: 'ADD_KEYFRAME' },
    )
  }, [color, compositionId, isOutsideBounds, item.id, keyAtFrame, relativeFrame])

  const label = isOutsideBounds
    ? t('timeline.keyframeEditor.playheadOutsideClipBounds', {
        defaultValue: 'Playhead outside clip bounds',
      })
    : hasKeyframe
      ? t('timeline.keyframeEditor.removeKeyframe', { defaultValue: 'Remove keyframe' })
      : t('timeline.keyframeEditor.addKeyframe', { defaultValue: 'Add keyframe' })

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          type="button"
          onClick={handleToggle}
          disabled={isOutsideBounds}
          data-testid="keyframe-toggle"
          data-keyframe-property="particleColor"
          data-keyframe-state={isOutsideBounds ? 'outside-bounds' : hasKeyframe ? 'active' : 'ready'}
          aria-label={label}
          className={cn(
            'inline-flex h-4 w-4 shrink-0 items-center justify-center rounded transition-colors',
            isOutsideBounds && 'cursor-not-allowed opacity-30',
            !isOutsideBounds && 'cursor-pointer hover:bg-muted',
            hasKeyframe
              ? 'text-amber-500'
              : hasAnyKeyframes
                ? 'text-amber-500/50 hover:text-amber-500'
                : 'text-muted-foreground hover:text-foreground',
          )}
        >
          <Diamond className={cn('h-3 w-3 transition-transform', hasKeyframe && 'fill-current')} />
        </button>
      </TooltipTrigger>
      <TooltipContent side="top" className="max-w-[200px] text-xs">
        {isOutsideBounds
          ? t('timeline.keyframeEditor.playheadIsOutsideClipBounds', {
              defaultValue: 'Playhead is outside clip bounds',
            })
          : hasKeyframe
            ? t('timeline.keyframeEditor.removeKeyframeAtFrame', {
                frame: relativeFrame,
                defaultValue: 'Remove keyframe at frame {{frame}}',
              })
            : t('timeline.keyframeEditor.addKeyframeAtFrame', {
                frame: relativeFrame,
                defaultValue: 'Add keyframe at frame {{frame}}',
              })}
      </TooltipContent>
    </Tooltip>
  )
}

export const useParticleEmitterUiStore = create<ParticleUiState>((set) => ({
  configsByItemId: {},
  enabledByItemId: {},
  setEnabled: (itemId, enabled) =>
    set((state) => ({
      enabledByItemId: { ...state.enabledByItemId, [itemId]: enabled },
      configsByItemId:
        enabled && !state.configsByItemId[itemId]
          ? { ...state.configsByItemId, [itemId]: DEFAULT_PARTICLE_SYSTEM_CONFIG }
          : state.configsByItemId,
    })),
  setConfig: (itemId, config) =>
    set((state) => ({
      configsByItemId: { ...state.configsByItemId, [itemId]: config },
    })),
  hydrateFromSession: (itemId, persisted) =>
    set((state) => {
      if (persisted) {
        return {
          enabledByItemId: { ...state.enabledByItemId, [itemId]: true },
          configsByItemId: { ...state.configsByItemId, [itemId]: persisted },
        }
      }
      if (!state.enabledByItemId[itemId]) return state
      return {
        enabledByItemId: { ...state.enabledByItemId, [itemId]: false },
      }
    }),
}))

/**
 * Reconciles a particle config edit against animated scalar lanes: changed animated fields become
 * auto-keyframe operations while unchanged animated fields restore their stored base value so
 * editing an unrelated property (such as color) never overwrites animated base values with the
 * frame-evaluated value.
 */
export function reconcileAnimatedParticleConfigEdit(params: {
  primary: TimelineItem
  kfs: ItemKeyframes | undefined
  baseConfig: ParticleSystemConfig
  shownConfig: ParticleSystemConfig
  next: ParticleSystemConfig
  frame: number
  evaluatedSizeRaw?: number
}): {
  storedNext: { -readonly [K in keyof ParticleSystemConfig]: ParticleSystemConfig[K] }
  keyOps: AutoKeyframeOperation[]
} {
  const { primary, kfs, baseConfig, shownConfig, next, frame, evaluatedSizeRaw } = params
  const keyOps: AutoKeyframeOperation[] = []
  const storedNext: { -readonly [K in keyof ParticleSystemConfig]: ParticleSystemConfig[K] } = {
    ...next,
    physics: { ...next.physics, gravity: [...next.physics.gravity] },
    visual: { ...next.visual },
  }

  const routeScalar = (
    property: AnimatableProperty,
    prevVal: number,
    nextVal: number,
    restoreBase: () => void,
    preserveAnimatedOnUnchanged = true,
  ) => {
    if (Math.abs(nextVal - prevVal) <= 1e-6) {
      if (preserveAnimatedOnUnchanged && hasAnimatedParticleLane(kfs, property)) {
        restoreBase()
      }
      return
    }
    const op = getAutoKeyframeOperation(primary, kfs, property, nextVal, frame)
    if (op) {
      keyOps.push(op)
      restoreBase()
    }
  }

  routeScalar('particleBirthRate', shownConfig.birthRate, next.birthRate, () => {
    storedNext.birthRate = baseConfig.birthRate
  })
  routeScalar('particleLongevity', shownConfig.lifetimeSec, next.lifetimeSec, () => {
    storedNext.lifetimeSec = baseConfig.lifetimeSec
  })
  routeScalar('particleVelocity', shownConfig.initialSpeed, next.initialSpeed, () => {
    storedNext.initialSpeed = baseConfig.initialSpeed
  })
  routeScalar('particleGravity', shownConfig.physics.gravity[1], next.physics.gravity[1], () => {
    storedNext.physics = {
      ...storedNext.physics,
      gravity: [
        storedNext.physics.gravity[0],
        baseConfig.physics.gravity[1],
        storedNext.physics.gravity[2],
      ],
    }
  })
  const hasSizeLane = hasAnimatedParticleLane(kfs, 'particleSize')
  const shownPeakForKey = evaluatedSizeRaw ?? rawPeakSizeOf(shownConfig.visual.sizeOverLife)
  const nextPeakForKey = rawPeakSizeOf(next.visual.sizeOverLife)
  let sizeKeyed = false
  routeScalar(
    'particleSize',
    shownPeakForKey,
    nextPeakForKey,
    () => {
      sizeKeyed = true
      storedNext.visual = { ...storedNext.visual, sizeOverLife: baseConfig.visual.sizeOverLife }
    },
    false,
  )
  if (!sizeKeyed) {
    storedNext.visual = {
      ...storedNext.visual,
      sizeOverLife: reconcileParticleSizeStops(
        baseConfig.visual.sizeOverLife,
        shownConfig.visual.sizeOverLife,
        next.visual.sizeOverLife,
        hasSizeLane,
        evaluatedSizeRaw,
      ),
    }
  }
  routeScalar('particleSeed', shownConfig.seed, next.seed, () => {
    storedNext.seed = baseConfig.seed
  })
  return { storedNext, keyOps }
}

interface ParticlesSectionProps {
  readonly items: readonly TimelineItem[]
}

export const ParticlesSection = memo(function ParticlesSection({ items }: ParticlesSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const itemId = primary?.id ?? ''

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const revision = useSessionStore((s) => s.revision)
  const currentFrame = usePlaybackStore((s) => s.currentFrame)
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const itemKeyframes = useKeyframesStore((s) => s.keyframesByItemId[itemId])

  const persistedConfig = useMemo(() => {
    if (!primary) return null
    const meta = readItemMetadataRecord(primary.id, primary, activeCompositionId)
    const fromMeta = parseParticleSystemConfig(meta.particleSystem)
    if (fromMeta) return fromMeta
    const legacyTop = readItemFieldFromDoc(primary.id, 'particleSystem', primary, activeCompositionId)
    return parseParticleSystemConfig(legacyTop)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, lastCommittedDoc, primary, revision])

  useEffect(() => {
    if (!primary) return
    useParticleEmitterUiStore.getState().hydrateFromSession(primary.id, persistedConfig)
  }, [persistedConfig, primary])

  const storedEnabled = useParticleEmitterUiStore((s) => s.enabledByItemId[itemId])
  const storedConfig = useParticleEmitterUiStore((s) => s.configsByItemId[itemId])
  const enabled = storedEnabled !== undefined ? storedEnabled : persistedConfig !== null
  const baseConfig = storedConfig ?? persistedConfig ?? DEFAULT_PARTICLE_SYSTEM_CONFIG

  const evaluated = useSessionEvaluatedItem(
    enabled && !isPlaying ? itemId : null,
    currentFrame,
    PARTICLE_EVALUATED_PROPERTIES,
  )
  const shownConfig = useMemo(
    () =>
      primary && enabled
        ? evaluateParticleConfigAtFrame(
            baseConfig,
            primary.from,
            currentFrame,
            evaluated,
            itemKeyframes,
          )
        : baseConfig,
    [baseConfig, currentFrame, enabled, evaluated, itemKeyframes, primary],
  )

  const syncToSession = useCallback(
    (item: TimelineItem, nextConfig: ParticleSystemConfig | null) => {
      void dispatchItemMetadataPatch(
        item.id,
        'particleSystem',
        nextConfig,
        { type: 'UPDATE_PARTICLE_SYSTEM', payload: { id: item.id } },
        item,
      )
    },
    [],
  )

  const handleToggle = useCallback(
    (checked: boolean) => {
      if (!primary) return
      const store = useParticleEmitterUiStore.getState()
      store.setEnabled(primary.id, checked)
      const next = store.configsByItemId[primary.id] ?? DEFAULT_PARTICLE_SYSTEM_CONFIG
      syncToSession(primary, checked ? next : null)
    },
    [primary, syncToSession],
  )

  const handleChange = useCallback(
    (next: ParticleSystemConfig, preview = false) => {
      if (!primary) return
      const gizmo = useGizmoStore.getState()
      if (preview) {
        const metadata = { ...readItemMetadataRecord(primary.id, primary), particleSystem: next }
        gizmo.setPropertiesPreviewNew({ [primary.id]: { metadata } })
        return
      }
      gizmo.clearPreviewForItems([primary.id])
      const frame = usePlaybackStore.getState().currentFrame
      const kfs = useKeyframesStore.getState().keyframesByItemId[primary.id]
      const hasSizeLane = hasAnimatedParticleLane(kfs, 'particleSize')
      const evaluatedSizeRaw =
        hasSizeLane &&
        typeof evaluated?.properties.particleSize === 'number' &&
        Number.isFinite(evaluated.properties.particleSize)
          ? Math.max(0, evaluated.properties.particleSize)
          : undefined
      const { storedNext, keyOps } = reconcileAnimatedParticleConfigEdit({
        primary,
        kfs,
        baseConfig,
        shownConfig,
        next,
        frame,
        evaluatedSizeRaw,
      })

      const hasColorLane = hasAnimatedParticleLane(kfs, 'particleColor')
      const evalColor = hasColorLane ? asColorRgba(evaluated?.properties.particleColor) : null
      const prevDomIdx = dominantColorStopIndex(shownConfig)
      const nextDomIdx = dominantColorStopIndex(next)
      const prevDomColor = shownConfig.visual.colorOverLife[prevDomIdx]?.[1]
      const nextDomColor = next.visual.colorOverLife[nextDomIdx]?.[1]
      const colorChanged = Boolean(nextDomColor && !rgbEqual(prevDomColor, nextDomColor))
      const relFrame = frame - primary.from
      const inBounds = relFrame >= 0 && relFrame < primary.durationInFrames
      let colorKeyCmd:
        | Parameters<ReturnType<typeof useSessionStore.getState>['submitTypedCommand']>[0]
        | null = null
      if (hasColorLane) {
        if (colorChanged && nextDomColor && inBounds) {
          const scope = activeCompositionId ? { composition_id: activeCompositionId } : {}
          const keyAlpha = evalColor ? evalColor[3] : 1
          colorKeyCmd = {
            op: 'setKeyframe',
            ...scope,
            item_id: primary.id,
            property: 'particleColor',
            frame: relFrame,
            value: rgbaToHex8([nextDomColor[0], nextDomColor[1], nextDomColor[2], keyAlpha]),
            easing: 'linear',
          }
        }
        // Keep base dominant stop RGB intact when particleColor is driven by an animated lane
        // and the user did not replace the entire ramp (e.g. via a preset click).
        const baseDomIdx = dominantColorStopIndex(baseConfig)
        const baseDomColor = baseConfig.visual.colorOverLife[baseDomIdx]?.[1]
        if (
          baseDomColor &&
          storedNext.visual.colorOverLife.length === baseConfig.visual.colorOverLife.length &&
          storedNext.visual.colorOverLife[baseDomIdx]
        ) {
          storedNext.visual = {
            ...storedNext.visual,
            colorOverLife: storedNext.visual.colorOverLife.map((stop, idx) =>
              idx === baseDomIdx
                ? [stop[0], [baseDomColor[0], baseDomColor[1], baseDomColor[2], stop[1][3]]]
                : stop,
            ),
          }
        }
      }

      const storedChanged = JSON.stringify(storedNext) !== JSON.stringify(baseConfig)
      if (storedChanged) {
        useParticleEmitterUiStore.getState().setConfig(primary.id, storedNext)
      }
      commitParticleEditBundle(
        primary.id,
        keyOps,
        colorKeyCmd,
        storedChanged ? () => syncToSession(primary, storedNext) : null,
      )
    },
    [activeCompositionId, baseConfig, evaluated, primary, shownConfig, syncToSession],
  )

  const renderKeyframeToggle = useCallback(
    (property: AnimatableProperty, value: number) => (
      <KeyframeToggle
        itemIds={[itemId]}
        property={property}
        currentValue={value}
        className="h-4 w-4"
      />
    ),
    [itemId],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('particles.title')}
      icon={Sparkles}
      defaultOpen={enabled}
    >
      <div className="space-y-2" data-testid="clip-particles-section">
        <div className="flex items-center justify-between gap-2">
          <Label htmlFor={`particles-enable-${itemId}`} className="text-[11px] text-muted-foreground">
            {t('particles.enable')}
          </Label>
          <Switch
            id={`particles-enable-${itemId}`}
            checked={enabled}
            data-testid="particles-enable-switch"
            onCheckedChange={handleToggle}
          />
        </div>
        {enabled && (
          <ParticleEmitterInspector
            embedded
            config={shownConfig}
            onChange={handleChange}
            renderKeyframeToggle={renderKeyframeToggle}
            colorKeyframeToggle={
              <ParticleColorKeyToggle
                item={primary}
                color={
                  (hasAnimatedParticleLane(itemKeyframes, 'particleColor')
                    ? asColorRgba(evaluated?.properties.particleColor)
                    : null) ?? baseParticleColorOf(shownConfig)
                }
                compositionId={activeCompositionId}
              />
            }
          />
        )}
      </div>
    </PropertySection>
  )
})
