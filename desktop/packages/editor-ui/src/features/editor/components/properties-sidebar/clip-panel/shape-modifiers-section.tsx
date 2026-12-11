import { memo, useCallback, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Compass } from 'lucide-react'
import type { TimelineItem } from '@/types/timeline'
import { PropertySection } from '../components'
import {
  ShapeModifierInspector,
  type AutoOrientMode,
  type ShapeModifierEntry,
} from '../../shapes'
import { dispatchItemFieldPatch } from './item-patch'

interface ShapeModifiersSectionProps {
  readonly items: readonly TimelineItem[]
}

export const ShapeModifiersSection = memo(function ShapeModifiersSection({
  items,
}: ShapeModifiersSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const isShape = primary?.type === 'shape'

  const [modifiersByItem, setModifiersByItem] = useState<Record<string, ShapeModifierEntry[]>>({})
  const [autoOrientByItem, setAutoOrientByItem] = useState<Record<string, AutoOrientMode>>({})

  const itemId = primary?.id ?? ''
  const modifiers = modifiersByItem[itemId] ?? []
  const autoOrient = autoOrientByItem[itemId] ?? 'off'

  const handleModifiersChange = useCallback(
    (next: ShapeModifierEntry[]) => {
      if (!primary) return
      setModifiersByItem((prev) => ({ ...prev, [primary.id]: next }))
      void dispatchItemFieldPatch(
        primary.id,
        { shapeModifiers: next },
        { type: 'UPDATE_SHAPE_MODIFIERS', payload: { id: primary.id } },
        primary,
      )
    },
    [primary],
  )

  const handleAutoOrientChange = useCallback(
    (mode: AutoOrientMode) => {
      if (!primary) return
      setAutoOrientByItem((prev) => ({ ...prev, [primary.id]: mode }))
      void dispatchItemFieldPatch(
        primary.id,
        { autoOrient: mode },
        { type: 'SET_AUTO_ORIENT', payload: { id: primary.id, mode } },
        primary,
      )
    },
    [primary],
  )

  if (!primary) return null

  return (
    <PropertySection
      title={t('shapes.modifiers.title')}
      icon={Compass}
      defaultOpen={isShape}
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
