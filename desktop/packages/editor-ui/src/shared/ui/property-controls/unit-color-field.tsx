import { hexToRgbUnit, rgbUnitToHex } from '@/shared/utils/unit-color'
import { ColorPicker } from './color-picker'

interface UnitColorFieldProps {
  /** Channels from 0 to 1. A fourth one is left to the caller. */
  color: readonly [number, number, number, ...number[]]
  /** Called once per choice, so a choice is one undo step. */
  onChange: (color: [number, number, number]) => void
  disabled?: boolean
  'aria-label'?: string
  'data-testid'?: string
}

/** The shared colour picker, for colours stored as channels from 0 to 1. */
export function UnitColorField({
  color,
  onChange,
  disabled,
  'aria-label': label,
  'data-testid': testId,
}: UnitColorFieldProps) {
  return (
    <div role="group" aria-label={label} data-testid={testId} className="min-w-0 flex-1">
      <ColorPicker
        color={rgbUnitToHex(color)}
        disabled={disabled}
        onChange={(hex) => onChange(hexToRgbUnit(hex))}
      />
    </div>
  )
}
