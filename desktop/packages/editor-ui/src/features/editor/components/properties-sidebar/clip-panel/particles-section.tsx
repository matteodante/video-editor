import { memo, useCallback, useEffect, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Sparkles } from 'lucide-react'
import { create } from 'zustand'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { Switch } from '@/components/ui/switch'
import { Label } from '@/components/ui/label'
import {
  KeyframeToggle,
  PARTICLE_ANIMATABLE_PROPERTIES,
  getAutoKeyframeOperation,
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
  useSessionEvaluatedItem,
  type AutoKeyframeOperation,
} from '@/features/editor/deps/keyframes'
import {
  applyKeyedAndStored,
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

function peakSizeOf(config: ParticleSystemConfig): number {
  const peak = config.visual.sizeOverLife.reduce((acc, [, size]) => Math.max(acc, size), 0)
  return peak > 0 ? peak : 8
}

function scaleSizeStops(
  stops: ParticleSystemConfig['visual']['sizeOverLife'],
  targetPeak: number,
): Array<[number, number]> {
  const currentPeak = stops.reduce((acc, [, size]) => Math.max(acc, size), 0)
  if (currentPeak <= 1e-6) return stops.map(([t]) => [t, Math.max(0, targetPeak)])
  const ratio = Math.max(0, targetPeak) / currentPeak
  return stops.map(([t, s]) => [t, Number((s * ratio).toFixed(2))])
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

function evaluateParticleConfigAtFrame(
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
  const hasSizeLane =
    typeof evaluated?.properties.particleSize === 'number' ||
    getPropertyKeyframes(keyframes, 'particleSize').length > 0
  const basePeak = peakSizeOf(base)
  const nextPeak = hasSizeLane ? evalProp('particleSize', basePeak) : basePeak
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
    visual: hasSizeLane
      ? {
          ...base.visual,
          sizeOverLife: scaleSizeStops(base.visual.sizeOverLife, nextPeak),
        }
      : base.visual,
  }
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
    PARTICLE_ANIMATABLE_PROPERTIES,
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
    (next: ParticleSystemConfig) => {
      if (!primary) return
      const frame = usePlaybackStore.getState().currentFrame
      const kfs = useKeyframesStore.getState().keyframesByItemId[primary.id]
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
      ) => {
        if (Math.abs(nextVal - prevVal) <= 1e-6) return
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
      routeScalar('particleSize', peakSizeOf(shownConfig), peakSizeOf(next), () => {
        storedNext.visual = { ...storedNext.visual, sizeOverLife: baseConfig.visual.sizeOverLife }
      })
      routeScalar('particleSeed', shownConfig.seed, next.seed, () => {
        storedNext.seed = baseConfig.seed
      })

      const storedChanged = JSON.stringify(storedNext) !== JSON.stringify(baseConfig)
      if (storedChanged) {
        useParticleEmitterUiStore.getState().setConfig(primary.id, storedNext)
      }
      applyKeyedAndStored(
        keyOps,
        storedChanged ? () => syncToSession(primary, storedNext) : null,
      )
    },
    [baseConfig, primary, shownConfig, syncToSession],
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
      <div className="space-y-2 px-1 py-1" data-testid="clip-particles-section">
        <div className="flex items-center justify-between gap-2">
          <Label htmlFor={`particles-enable-${itemId}`} className="text-[11px] text-muted-foreground">
            {t('particles.title')}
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
            config={shownConfig}
            onChange={handleChange}
            renderKeyframeToggle={renderKeyframeToggle}
          />
        )}
      </div>
    </PropertySection>
  )
})
