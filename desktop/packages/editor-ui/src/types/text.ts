type TextFontWeight = 'normal' | 'medium' | 'semibold' | 'bold'
type TextFontStyle = 'normal' | 'italic'
type TextHorizontalAlign = 'left' | 'center' | 'right'
type TextVerticalAlign = 'top' | 'middle' | 'bottom'

type TextInlineStyleFields = {
  fontSize?: number
  fontFamily?: string
  fontWeight?: TextFontWeight
  fontStyle?: TextFontStyle
  underline?: boolean
  color?: string
  letterSpacing?: number
}

export type TextSpan = TextInlineStyleFields & {
  text: string
}

export type TextSingleLayoutDraft = TextSpan

export type TextLayoutDrafts = {
  single?: TextSingleLayoutDraft
  twoSpans?: TextSpan[]
  threeSpans?: TextSpan[]
}

type TextShadow = {
  offsetX: number
  offsetY: number
  blur: number
  color: string
}

type TextStroke = {
  width: number
  color: string
}

type TextVisualStyleFields = {
  backgroundColor?: string
  backgroundRadius?: number
  textAlign?: TextHorizontalAlign
  verticalAlign?: TextVerticalAlign
  lineHeight?: number
  textPadding?: number
  textShadow?: TextShadow
  stroke?: TextStroke
}

export type TextStyleFields = TextInlineStyleFields & TextVisualStyleFields
