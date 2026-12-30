import { useGizmoStore } from '@/features/editor/deps/preview'
import { memo, useCallback, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Compass } from 'lucide-react'
import type { TimelineItem } from '@/types/timeline'
import {
  useCompositionNavigationStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { useSentValue } from '../../../hooks/use-sent-value'
import { PropertySection } from '../components'
import {
  ShapeModifierInspector,
  type ShapeModifierEntry,
} from '../../shapes'
import {
  dispatchItemMetadataPatch,
  readItemFieldFromDoc,
  readItemMetadataRecord,
} from './item-patch'

interface ShapeModifiersSectionProps {
  readonly items: readonly TimelineItem[]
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
  const primary = items.find((item) => item.type === 'shape')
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

  const [modifiers, sendModifiers] = useSentValue(
    `${activeCompositionId ?? ''}/${itemId}`,
    hydratedModifiers,
  )

  const handleModifiersChange = useCallback(
    (next: ShapeModifierEntry[], preview = false) => {
      if (!primary) return
      const gizmo = useGizmoStore.getState()
      if (preview) {
        const metadata = { ...readItemMetadataRecord(primary.id, primary), shapeModifiers: next }
        gizmo.setPropertiesPreviewNew({ [primary.id]: { metadata } })
        return
      }
      gizmo.clearPreviewForItems([primary.id])
      sendModifiers(next, () =>
        dispatchItemMetadataPatch(
          primary.id,
          'shapeModifiers',
          next.length > 0 ? next : null,
          { type: 'UPDATE_SHAPE_MODIFIERS', payload: { id: primary.id } },
          primary,
        ),
      )
    },
    [primary, sendModifiers],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('shapes.modifiers.title')}
      icon={Compass}
      defaultOpen
    >
      <div className="px-1 py-1" data-testid="clip-shape-modifiers-section">
        <ShapeModifierInspector
          modifiers={modifiers}
          onModifiersChange={handleModifiersChange}
        />
      </div>
    </PropertySection>
  )
})
