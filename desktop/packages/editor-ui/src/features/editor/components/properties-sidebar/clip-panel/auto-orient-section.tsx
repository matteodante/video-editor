import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Compass } from 'lucide-react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import type { TimelineItem } from '@/types/timeline'
import { PropertyRow, PropertySection } from '../components'
import { isLayer3d } from './composition-3d'
import { dispatchItemFieldPatch, resolveLatestItemRecord } from './item-patch'

const MODES = ['off', 'alongPath', 'towardsCamera', 'towardsPointOfInterest'] as const
type AutoOrientMode = (typeof MODES)[number]

/** The engine turns only a 3D layer to the camera or to what the camera looks at. */
const FLAT_MODES: readonly AutoOrientMode[] = ['off', 'alongPath']

export function parseAutoOrientMode(raw: unknown): AutoOrientMode {
  return MODES.find((mode) => mode === raw) ?? 'off'
}

export const AutoOrientSection = memo(function AutoOrientSection({
  item,
}: {
  item: TimelineItem
}) {
  const { t } = useTranslation()
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const revision = useSessionStore((s) => s.revision)

  const { hydratedMode, is3d } = useMemo(() => {
    const { item: stored } = resolveLatestItemRecord(item.id, item, activeCompositionId)
    return { hydratedMode: parseAutoOrientMode(stored?.autoOrient), is3d: isLayer3d(stored) }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, item, lastCommittedDoc, revision])

  const [optimistic, setOptimistic] = useState<{ revision: number; mode: AutoOrientMode } | null>(
    null,
  )
  useEffect(() => {
    setOptimistic(null)
  }, [activeCompositionId, item.id, lastCommittedDoc, revision])

  const mode = optimistic && optimistic.revision === revision ? optimistic.mode : hydratedMode

  const offered = is3d
    ? MODES
    : MODES.filter((offer) => offer === mode || FLAT_MODES.includes(offer))

  const handleChange = useCallback(
    (next: string) => {
      const chosen = parseAutoOrientMode(next)
      setOptimistic({ revision, mode: chosen })
      void dispatchItemFieldPatch(
        item.id,
        { autoOrient: chosen },
        { type: 'SET_AUTO_ORIENT', payload: { id: item.id, mode: chosen } },
        item,
      )
    },
    [item, revision],
  )

  return (
    <PropertySection
      title={t('shapes.autoOrient.title')}
      icon={Compass}
      defaultOpen={mode !== 'off'}
    >
      <PropertyRow label={t('shapes.autoOrient.title')}>
        <Select value={mode} onValueChange={handleChange}>
          <SelectTrigger
            className="h-7 text-xs"
            data-testid="clip-auto-orient-select"
            aria-label={t('shapes.autoOrient.title')}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {offered.map((offer) => (
              <SelectItem key={offer} value={offer}>
                {t(`shapes.autoOrient.${offer}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </PropertyRow>
    </PropertySection>
  )
})
