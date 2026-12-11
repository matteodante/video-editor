import { memo, useCallback, useEffect, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Sparkles } from 'lucide-react'
import { create } from 'zustand'
import type { TimelineItem } from '@/types/timeline'
import { Switch } from '@/components/ui/switch'
import { Label } from '@/components/ui/label'
import {
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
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
  const config = storedConfig ?? persistedConfig ?? DEFAULT_PARTICLE_SYSTEM_CONFIG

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
      useParticleEmitterUiStore.getState().setConfig(primary.id, next)
      syncToSession(primary, next)
    },
    [primary, syncToSession],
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
          <ParticleEmitterInspector config={config} onChange={handleChange} />
        )}
      </div>
    </PropertySection>
  )
})
