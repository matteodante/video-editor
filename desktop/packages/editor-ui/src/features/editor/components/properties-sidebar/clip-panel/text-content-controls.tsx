import { useTranslation } from 'react-i18next'
import { useGizmoStore } from '@/features/editor/deps/preview'
import { Italic, Underline } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { DraftTextarea } from './draft-textarea'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import type { TextItem, TextSpan } from '@/types/timeline'
import { ColorPicker, NumberInput, PropertyGroupHeader } from '../components'
import { FontPicker } from './font-picker'
import { FONT_WEIGHT_OPTIONS } from './text-section-constants'
import {
  getSpanEditorConfigs,
  getSharedTextLine,
} from './text-section-utils'
import { TEXT_STYLE_PRESETS, type TextStylePresetId } from './text-style-presets'

interface TextLayoutControlsProps {
  hasStructuredSpans: boolean
  activeSpanCount: number
  presetId: TextItem['textStylePresetId']
  onApplyLayout: (layout: 'single' | 'two' | 'three') => void
  onApplyStylePreset: (presetId: TextStylePresetId) => void
}

export function TextLayoutControls({
  hasStructuredSpans,
  activeSpanCount,
  presetId,
  onApplyLayout,
  onApplyStylePreset,
}: TextLayoutControlsProps) {
  const { t } = useTranslation()

  return (
    <>
      <div className="grid w-full grid-cols-3 gap-1.5">
        <Button
          variant={hasStructuredSpans ? 'outline' : 'secondary'}
          size="sm"
          className="h-7 text-[11px]"
          onClick={() => onApplyLayout('single')}
        >
          {t('editor.textSection.single')}
        </Button>
        <Button
          variant={activeSpanCount === 2 ? 'secondary' : 'outline'}
          size="sm"
          className="h-7 text-[11px]"
          onClick={() => onApplyLayout('two')}
        >
          {t('editor.textSection.twoSpans')}
        </Button>
        <Button
          variant={activeSpanCount >= 3 ? 'secondary' : 'outline'}
          size="sm"
          className="h-7 text-[11px]"
          onClick={() => onApplyLayout('three')}
        >
          {t('editor.textSection.threeSpans')}
        </Button>
      </div>
      <Select
        value={presetId}
        onValueChange={(value) => onApplyStylePreset(value as TextStylePresetId)}
      >
        <SelectTrigger className="h-7 text-xs w-full">
          <SelectValue
            placeholder={
              presetId === undefined
                ? t('editor.textSection.mixedNone')
                : t('editor.textSection.selectPreset')
            }
          />
        </SelectTrigger>
        <SelectContent>
          {TEXT_STYLE_PRESETS.map((preset) => (
            <SelectItem key={preset.id} value={preset.id} className="text-xs">
              {preset.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </>
  )
}

interface TextSpanEditorsProps {
  /** The selected titles. The lines shown are those of the first one. */
  items: readonly TextItem[]
  spans: TextSpan[]
  onChange: (index: number, patch: Partial<TextSpan>) => void
  onLiveChange: (index: number, patch: Partial<TextSpan>) => void
  onItalicToggle: (index: number) => void
  onUnderlineToggle: (index: number) => void
}

export function TextSpanEditors({
  items,
  spans,
  onChange,
  onLiveChange,
  onItalicToggle,
  onUnderlineToggle,
}: TextSpanEditorsProps) {
  const { t } = useTranslation()
  const clearPreview = useGizmoStore((s) => s.clearPreview)
  const spanEditorConfigs = getSpanEditorConfigs(spans.length, t)
  const mixed = t('editor.textSection.mixed')

  return (
    <div className="space-y-2">
      {spans.map((span, index) => {
        const config = spanEditorConfigs[index] ?? {
          label: t('editor.textSection.span', { count: index + 1 }),
          placeholder: t('editor.textSection.spanText', { count: index + 1 }),
          rows: 2,
          allowItalic: true,
        }
        const line = getSharedTextLine(items, index)

        return (
          <div key={index} className="rounded-md border border-border/70 p-2">
            <PropertyGroupHeader className="pb-2">{config.label}</PropertyGroupHeader>
            <DraftTextarea
              value={line.text ?? ''}
              onChange={(text) => {
                // Left empty where the titles differ: each keeps its text.
                onChange(index, text === (line.text ?? '') ? {} : { text })
              }}
              onLiveChange={(text) => onLiveChange(index, { text })}
              placeholder={line.text === undefined ? mixed : config.placeholder}
              className="min-h-[52px] text-xs"
              rows={config.rows}
            />
            <div className="mt-2">
              <FontPicker
                value={line.fontFamily}
                placeholder={line.fontFamily === undefined ? mixed : t('editor.textSection.selectFont')}
                previewText={span.text || config.label}
                onValueChange={(value) => onChange(index, { fontFamily: value })}
              />
            </div>
            <div className="mt-2 grid grid-cols-2 gap-2">
              <NumberInput
                label={t('editor.textSection.size')}
                value={line.fontSize ?? 'mixed'}
                onChange={(value) => onChange(index, { fontSize: value })}
                onLiveChange={(value) => onLiveChange(index, { fontSize: value })}
                min={8}
                max={500}
                step={1}
                unit="px"
                className="min-w-0"
              />
              <Select
                value={line.fontWeight ?? ''}
                onValueChange={(value) => onChange(index, { fontWeight: value as TextSpan['fontWeight'] })}
              >
                <SelectTrigger className="h-7 text-xs min-w-0">
                  <SelectValue placeholder={mixed} />
                </SelectTrigger>
                <SelectContent>
                  {FONT_WEIGHT_OPTIONS.map((weight) => (
                    <SelectItem key={weight.value} value={weight.value} className="text-xs">
                      {t(`editor.textSection.fontWeights.${weight.labelKey}`)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <div className="mt-2">
              <NumberInput
                label={t('editor.textSection.spacing')}
                value={line.letterSpacing ?? 'mixed'}
                onChange={(value) => onChange(index, { letterSpacing: value })}
                onLiveChange={(value) => onLiveChange(index, { letterSpacing: value })}
                min={-20}
                max={100}
                step={1}
                unit="px"
                className="min-w-0"
              />
            </div>
            <div className="mt-2 flex items-center gap-2">
              <div className="flex-1 min-w-0">
                <ColorPicker
                  color={line.color ?? '#ffffff'}
                  mixed={line.color === undefined}
                  onChange={(value) => onChange(index, { color: value })}
                  onLiveChange={(value) => onLiveChange(index, { color: value })}
                  onLiveCancel={clearPreview}
                  allowAlpha
                />
              </div>
              {config.allowItalic ? (
                <Button
                  variant={line.isItalic ? 'secondary' : 'ghost'}
                  size="icon"
                  className="h-7 w-7"
                  onClick={() => onItalicToggle(index)}
                  title={t('editor.textSection.italicSpan', {
                    label: config.label,
                  })}
                >
                  <Italic className="w-3.5 h-3.5" />
                </Button>
              ) : null}
              <Button
                variant={
                  line.isUnderline ? 'secondary' : 'ghost'
                }
                size="icon"
                className="h-7 w-7"
                onClick={() => onUnderlineToggle(index)}
                title={t('editor.textSection.underlineSpan', {
                  label: config.label,
                })}
              >
                <Underline className="w-3.5 h-3.5" />
              </Button>
            </div>
          </div>
        )
      })}
    </div>
  )
}

interface TextPlainEditorProps {
  value: string
  isMixed: boolean
  onChange: (text: string) => void
  onLiveChange: (text: string) => void
}

export function TextPlainEditor({ value, isMixed, onChange, onLiveChange }: TextPlainEditorProps) {
  const { t } = useTranslation()

  return (
    <DraftTextarea
      value={value}
      onChange={onChange}
      onLiveChange={onLiveChange}
      placeholder={isMixed ? t('editor.textSection.mixed') : t('editor.textSection.enterText')}
      className="min-h-[60px] text-xs flex-1 min-w-0"
      rows={3}
    />
  )
}
