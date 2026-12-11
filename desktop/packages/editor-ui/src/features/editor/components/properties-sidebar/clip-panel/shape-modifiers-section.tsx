import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Compass } from 'lucide-react'
import type { TimelineItem } from '@/types/timeline'
import {
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { PropertySection } from '../components'
import {
  ShapeModifierInspector,
  type AutoOrientMode,
  type ShapeModifierEntry,
} from '../../shapes'
import {
  dispatchItemFieldPatch,
  dispatchItemMetadataPatch,
  readItemFieldFromDoc,
  readItemMetadataRecord,
} from './item-patch'

interface ShapeModifiersSectionProps {
  readonly items: readonly TimelineItem[]
}

function parseAutoOrientMode(raw: unknown): AutoOrientMode {
  if (raw === 'along-path' || raw === 'alongPath') return 'alongPath'
  return 'off'
}

function parseShapeModifiers(raw: unknown): ShapeModifierEntry[] {
  if (!Array.isArray(raw)) return []
  return raw.filter(
    (entry): entry is ShapeModifierEntry =>
      entry !== null && typeof entry === 'object' && typeof (entry as { kind?: unknown }).kind === 'string',
  )
}

export const ShapeModifiersSection = memo(function ShapeModifiersSection({
  items,
}: ShapeModifiersSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const isShape = primary?.type === 'shape'
  const itemId = primary?.id ?? ''

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const lastCommittedDoc = useSessionStore((s) => s.lastCommittedDoc)
  const revision = useSessionStore((s) => s.revision)

  const hydratedModifiers = useMemo(() => {
    if (!primary) return []
    const meta = readItemMetadataRecord(primary.id, primary, activeCompositionId)
    if (Array.isArray(meta.shapeModifiers)) {
      return parseShapeModifiers(meta.shapeModifiers)
    }
    const legacyTop = readItemFieldFromDoc(primary.id, 'shapeModifiers', primary, activeCompositionId)
    return parseShapeModifiers(legacyTop)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, lastCommittedDoc, primary, revision])

  const hydratedAutoOrient = useMemo(() => {
    if (!primary) return 'off' as AutoOrientMode
    const raw = readItemFieldFromDoc(primary.id, 'autoOrient', primary, activeCompositionId)
    return parseAutoOrientMode(raw)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCompositionId, lastCommittedDoc, primary, revision])

  const [optimisticModifiers, setOptimisticModifiers] = useState<{
    itemId: string
    revision: number
    value: ShapeModifierEntry[]
  } | null>(null)
  const [optimisticAutoOrient, setOptimisticAutoOrient] = useState<{
    itemId: string
    revision: number
    value: AutoOrientMode
  } | null>(null)

  useEffect(() => {
    setOptimisticModifiers(null)
    setOptimisticAutoOrient(null)
  }, [activeCompositionId, itemId, lastCommittedDoc, revision])

  const modifiers =
    optimisticModifiers &&
    optimisticModifiers.itemId === itemId &&
    optimisticModifiers.revision === revision
      ? optimisticModifiers.value
      : hydratedModifiers

  const autoOrient =
    optimisticAutoOrient &&
    optimisticAutoOrient.itemId === itemId &&
    optimisticAutoOrient.revision === revision
      ? optimisticAutoOrient.value
      : hydratedAutoOrient

  const handleModifiersChange = useCallback(
    (next: ShapeModifierEntry[]) => {
      if (!primary) return
      setOptimisticModifiers({ itemId: primary.id, revision, value: next })
      void dispatchItemMetadataPatch(
        primary.id,
        'shapeModifiers',
        next.length > 0 ? next : null,
        { type: 'UPDATE_SHAPE_MODIFIERS', payload: { id: primary.id } },
        primary,
      )
    },
    [primary, revision],
  )

  const handleAutoOrientChange = useCallback(
    (mode: AutoOrientMode) => {
      if (!primary) return
      setOptimisticAutoOrient({ itemId: primary.id, revision, value: mode })
      void dispatchItemFieldPatch(
        primary.id,
        { autoOrient: mode },
        { type: 'SET_AUTO_ORIENT', payload: { id: primary.id, mode } },
        primary,
      )
    },
    [primary, revision],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('shapes.modifiers.title')}
      icon={Compass}
      defaultOpen={isShape || modifiers.length > 0 || autoOrient !== 'off'}
    >
      <div className="px-1 py-1" data-testid="clip-shape-modifiers-section">
        <ShapeModifierInspector
          modifiers={modifiers}
          autoOrient={autoOrient}
          onModifiersChange={handleModifiersChange}
          onAutoOrientChange={handleAutoOrientChange}
        />
      </div>
    </PropertySection>
  )
})
