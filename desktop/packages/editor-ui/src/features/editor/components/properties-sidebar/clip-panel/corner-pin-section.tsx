import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Maximize2, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import type { TimelineItem, TimelineItemCornerPin } from '@/types/timeline'
import { usePropertyEdit } from '@/shared/ui/property-controls/use-property-drag'
import { useCornerPinGeometry } from '@/features/editor/deps/corner-pin'
import { updateItem } from '@/features/editor/deps/timeline-store'
import { useCornerPinStore } from '@/features/editor/deps/preview'
import { PropertySection, PropertyRow, NumberInput } from '../components'
import { useOpenCanvas } from './use-open-canvas'

const CORNER_LABELS = {
  topLeft: 'TL',
  topRight: 'TR',
  bottomRight: 'BR',
  bottomLeft: 'BL',
}
type CornerKey = keyof typeof CORNER_LABELS

function clearDraft(draft: TimelineItemCornerPin) {
  const state = useCornerPinStore.getState()
  if (state.previewCornerPin === draft) state.clearPreview()
}

function CornerPinControls({ item }: { item: TimelineItem }) {
  const { t } = useTranslation()
  const canvas = useOpenCanvas()
  const { pin } = useCornerPinGeometry(item, canvas)
  const draft = usePropertyEdit(clearDraft)
  const editing = useCornerPinStore(s => s.isEditing && s.editingItemId === item.id)
  const preview = useCornerPinStore(s => s.editingItemId === item.id ? s.previewCornerPin : null)
  const display = preview ?? pin
  const corners = Object.keys(CORNER_LABELS) as CornerKey[]

  function change(corner: CornerKey, axis: 0 | 1, value: number, live: boolean) {
    const pair: [number, number] = [...pin[corner]]
    pair[axis] = value
    const next = { ...pin, [corner]: pair }
    if (live) {
      draft.current = next
      useCornerPinStore.getState().setPreview(item.id, next)
    } else {
      if (value !== pin[corner][axis]) updateItem(item.id, { cornerPin: next })
      if (draft.current) clearDraft(draft.current)
      draft.current = null
    }
  }

  return (
    <>
      <div className="flex items-center gap-1 px-1 mb-2">
        <Button
          data-testid="corner-pin-edit"
          variant={editing ? 'default' : 'outline'}
          size="sm"
          className="h-7 text-xs flex-1 gap-1"
          onClick={() => editing
            ? useCornerPinStore.getState().stopEditing()
            : useCornerPinStore.getState().startEditing(item.id)}
          title={editing
            ? t('editor.cornerPinSection.exitEditor')
            : t('editor.cornerPinSection.editOnPreview')}
        >
          <Maximize2 className="w-3 h-3" />
          {editing ? t('editor.cornerPinSection.editing') : t('editor.cornerPinSection.edit')}
        </Button>
        {corners.some(key => pin[key].some(value => value !== 0)) && (
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7 flex-shrink-0"
            onClick={() => updateItem(item.id, { cornerPin: undefined })}
            title={t('editor.cornerPinSection.reset')}
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </Button>
        )}
      </div>
      {corners.map((corner) => (
        <PropertyRow key={corner} label={CORNER_LABELS[corner]} layout="stacked">
          <div className="flex items-center gap-1 w-full">
            {([0, 1] as const).map(axis => (
              <NumberInput
                key={axis}
                aria-label={CORNER_LABELS[corner] + (axis === 0 ? ' X' : ' Y')}
                value={display[corner][axis]}
                onChange={value => change(corner, axis, value, false)}
                onLiveChange={value => change(corner, axis, value, true)}
                min={-2000}
                max={2000}
                step={1}
                unit={axis === 0 ? 'x' : 'y'}
                className="flex-1 min-w-0!"
              />
            ))}
          </div>
        </PropertyRow>
      ))}
    </>
  )
}

export const CornerPinSection = memo(function CornerPinSection({ items }: { items: TimelineItem[] }) {
  const { t } = useTranslation()
  const item = items.length === 1 ? items[0] : null
  if (!item) return null

  return (
    <PropertySection title={t('editor.cornerPinSection.title')} icon={Maximize2} defaultOpen={false}>
      <CornerPinControls key={item.id} item={item} />
    </PropertySection>
  )
})
