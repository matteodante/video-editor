import { Compass, Move, Move3d, Palette, SlidersHorizontal, SquareCheck, Type } from 'lucide-react'
import type { TFunction } from 'i18next'
import type {
  CompositionControlKind,
  CompositionControlProperty,
} from '@/types/composition-controls'
import { parseCompositionControlProperty } from '@/shared/utils/composition-controls'

const KIND_ICONS = {
  text: Type,
  color: Palette,
  slider: SlidersHorizontal,
  angle: Compass,
  point: Move,
  point3d: Move3d,
  checkbox: SquareCheck,
} satisfies Record<CompositionControlKind, typeof Type>

const LAYER_PROPERTY_KEYS = {
  'text.text': 'templates.controls.properties.text',
  'text.color': 'templates.controls.properties.textColor',
  'shape.fillColor': 'templates.controls.properties.fillColor',
  'shape.strokeColor': 'templates.controls.properties.strokeColor',
} as const

export function CompositionControlKindIcon({ kind }: { kind: CompositionControlKind }) {
  const Icon = KIND_ICONS[kind]
  return <Icon className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
}

/** What a promoted property is: the layer property's name, or the Expression Control's kind. */
export function compositionControlPropertyLabel(
  property: CompositionControlProperty,
  t: TFunction,
): string {
  const parsed = parseCompositionControlProperty(property)
  if (!parsed) return property
  if (parsed.controlId === undefined) {
    return t(LAYER_PROPERTY_KEYS[parsed.property as keyof typeof LAYER_PROPERTY_KEYS])
  }
  return t(`templates.controls.kinds.${parsed.kind}`)
}
