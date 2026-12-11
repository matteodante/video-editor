import { memo, useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { Sparkles } from 'lucide-react'
import { create } from 'zustand'
import type { TimelineItem } from '@/types/timeline'
import { Switch } from '@/components/ui/switch'
import { Label } from '@/components/ui/label'
import { PropertySection } from '../components'
import { dispatchItemFieldPatch } from './item-patch'
import {
  DEFAULT_PARTICLE_SYSTEM_CONFIG,
  ParticleEmitterInspector,
  type ParticleSystemConfig,
} from '../../particles'

interface ParticleUiState {
  configsByItemId: Record<string, ParticleSystemConfig>
  enabledByItemId: Record<string, boolean>
  setEnabled: (itemId: string, enabled: boolean) => void
  setConfig: (itemId: string, config: ParticleSystemConfig) => void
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
}))

interface ParticlesSectionProps {
  readonly items: readonly TimelineItem[]
}

export const ParticlesSection = memo(function ParticlesSection({ items }: ParticlesSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const itemId = primary?.id ?? ''

  const enabled = useParticleEmitterUiStore((s) => Boolean(s.enabledByItemId[itemId]))
  const config = useParticleEmitterUiStore(
    (s) => s.configsByItemId[itemId] ?? DEFAULT_PARTICLE_SYSTEM_CONFIG,
  )

  const syncToSession = useCallback(
    (item: TimelineItem, nextConfig: ParticleSystemConfig | null) => {
      void dispatchItemFieldPatch(
        item.id,
        { particleSystem: nextConfig },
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
