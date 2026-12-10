import type { EditorCommand } from '@editor/host-bridge'
import type {
  ExpressionControl,
  ExpressionControlKind,
  ExpressionControlValueByKind,
} from '@/types/keyframe'

/** What "Add control" gives each kind, as After Effects does (a red Color Control, no layer picked). */
export const DEFAULT_CONTROL_VALUES: { [K in ExpressionControlKind]: ExpressionControlValueByKind[K] } = {
  slider: 0,
  angle: 0,
  point: [0, 0],
  point3d: [0, 0, 0],
  checkbox: false,
  color: [1, 0, 0, 1],
  layer: '',
}

/** A new control id for `kind` no other control on the layer has (never empty, never with `:`). */
export function nextControlId(
  existing: readonly Pick<ExpressionControl, 'id'>[],
  kind: ExpressionControlKind,
): string {
  const taken = new Set(existing.map((control) => control.id))
  let index = 1
  while (taken.has(`${kind}-${index}`)) index += 1
  return `${kind}-${index}`
}

/** `base`, or `base 2`, `base 3`… when a control already has the name (expressions find controls by name). */
export function nextControlName(
  existing: readonly Pick<ExpressionControl, 'name'>[],
  base: string,
): string {
  const taken = new Set(existing.map((control) => control.name))
  if (!taken.has(base)) return base
  let index = 2
  while (taken.has(`${base} ${index}`)) index += 1
  return `${base} ${index}`
}

/** A new control of `kind` named `baseName` (made unique), with the kind's default value. */
export function createExpressionControl(
  existing: readonly ExpressionControl[],
  kind: ExpressionControlKind,
  baseName: string,
): ExpressionControl {
  const id = nextControlId(existing, kind)
  const name = nextControlName(existing, baseName)
  const value = DEFAULT_CONTROL_VALUES[kind]
  return { id, name, kind, value: Array.isArray(value) ? [...value] : value } as ExpressionControl
}

export interface ExpressionControlTarget {
  compositionId: string | null
  itemId: string
}

/**
 * `setExpressionControl` replaces the whole control, so the command always carries its current
 * name (a missing name would fall back to the id).
 */
export function buildSetExpressionControlCommand(
  target: ExpressionControlTarget,
  control: ExpressionControl,
): EditorCommand {
  return {
    op: 'setExpressionControl',
    ...(target.compositionId ? { composition_id: target.compositionId } : {}),
    item_id: target.itemId,
    control_id: control.id,
    name: control.name,
    kind: control.kind,
    value: Array.isArray(control.value) ? [...control.value] : control.value,
  }
}

export function buildRemoveExpressionControlCommand(
  target: ExpressionControlTarget,
  controlId: string,
): EditorCommand {
  return {
    op: 'removeExpressionControl',
    ...(target.compositionId ? { composition_id: target.compositionId } : {}),
    item_id: target.itemId,
    control_id: controlId,
  }
}

const clampUnit = (channel: number) => Math.max(0, Math.min(1, Number.isFinite(channel) ? channel : 0))
const toHexByte = (channel: number) =>
  Math.round(clampUnit(channel) * 255)
    .toString(16)
    .padStart(2, '0')

/** A Color Control value (RGBA 0..1) as the `#rrggbbaa` the colour picker edits. */
export function controlColorToHex(color: ExpressionControlValueByKind['color']): string {
  return `#${color.map(toHexByte).join('')}`
}

/** The picker's `#rgb`, `#rrggbb` or `#rrggbbaa` as a Color Control value, or `null` when it is not a colour. */
export function hexToControlColor(hex: string): ExpressionControlValueByKind['color'] | null {
  const digits = hex.trim().replace(/^#/, '')
  if (!/^[0-9a-f]+$/i.test(digits)) return null
  const expanded =
    digits.length === 3 || digits.length === 4
      ? digits
          .split('')
          .map((digit) => digit + digit)
          .join('')
      : digits
  if (expanded.length !== 6 && expanded.length !== 8) return null
  const channel = (index: number) => parseInt(expanded.slice(index * 2, index * 2 + 2), 16) / 255
  return [channel(0), channel(1), channel(2), expanded.length === 8 ? channel(3) : 1]
}
