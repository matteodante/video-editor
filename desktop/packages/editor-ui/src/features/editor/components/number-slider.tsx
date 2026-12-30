import { useState, type ReactNode } from 'react'
import { Slider } from '@/components/ui/slider'
import { NumberInput } from '@/shared/ui/property-controls/number-input'
import { usePropertyDrag } from '@/shared/ui/property-controls/use-property-drag'

interface Props {
  id: string
  railId?: string
  label: string
  value: number
  min: number
  max: number
  step: number
  unit?: string
  toggle?: ReactNode
  disabled?: boolean
  format?: (value: number) => string
  onChange: (value: number, preview?: boolean) => void
}

/** One draft for both the editable digits and the rail. Only the release persists it. */
export function NumberSlider({
  id, railId, label, value, min, max, step, unit, toggle, disabled, format, onChange,
}: Props) {
  const [draft, setDraft] = useState<number | null>(null)
  const cancel = () => setDraft(null)
  const preview = (next: number) => {
    setDraft(next === value ? null : next)
    onChange(next, true)
  }
  const commit = (next: number) => {
    setDraft(null)
    onChange(next)
  }
  const rail = usePropertyDrag({
    value, min, max, step, disabled, track: 'rail', onCommit: commit,
    onLiveChange: preview, onCancel: cancel, onClick: () => {},
  })
  const shown = rail.draft ?? draft ?? value
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex flex-wrap items-center justify-between gap-1">
        <span className="text-[11px] text-muted-foreground [overflow-wrap:anywhere]">{label}</span>
        <div className="ml-auto flex items-center gap-1">
          <NumberInput
            aria-label={label}
            data-testid={`${id}-value`}
            className="h-6 w-20"
            value={shown}
            min={min}
            max={max}
            step={step}
            unit={unit}
            unitWidth={unit ? 18 : 0}
            formatInputValue={format}
            disabled={disabled}
            onChange={commit}
            onLiveChange={preview}
            onCancel={cancel}
          />
          {toggle}
        </div>
      </div>
      <Slider
        data-testid={railId ?? `${id}-slider`}
        aria-label={label}
        value={[shown]}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        onKeyDown={event => {
          if (rail.pressed) event.preventDefault()
        }}
        onPointerDown={rail.onPointerDown}
        onPointerMove={event => event.preventDefault()}
        onPointerUp={event => event.preventDefault()}
        onValueChange={([next]) => { if (next !== undefined) commit(next) }}
      />
    </div>
  )
}
