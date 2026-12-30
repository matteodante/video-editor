import { useEffect, useRef, type RefObject } from 'react'
import { useTranslation } from 'react-i18next'
import { Type, Palette, WandSparkles } from 'lucide-react'
import type { TextItem, TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import { useGizmoStore } from '@/features/editor/deps/preview'
import { KeyframeToggle } from '@/features/editor/deps/keyframes'
import { KeyedField } from '@/features/editor/deps/timeline-ui'
import { TextMotionSlotRows } from '../../text-motion/text-motion-slot-rows'
import { TextAnimatorPanel } from '../../text-animator/text-animator-panel'
import { PropertySection, PropertyRow, SliderInput } from '../components'
import { getTextItemPlainText } from '@/shared/utils/text-item-spans'
import { useTextSectionSelection } from './use-text-section-selection'
import { useTextSectionHandlers } from './use-text-section-handlers'
import { TextTypographyControls } from './text-typography-controls'
import { AddTextLineButton, TextSpanLayoutToggle } from './text-line-controls'
import { TextLayoutControls, TextPlainEditor, TextSpanEditors } from './text-content-controls'
import { TextAlignControls } from './text-align-controls'
import { TextColorControls } from './text-color-controls'
import { TextBoxControls } from './text-box-controls'
import { TextEffectsControls } from './text-effects-controls'

interface TextSectionProps {
  items: TimelineItem[]
  canvas: CanvasSettings
  focusNewTitle?: RefObject<string | null>
}

type TextSectionSlot = 'content' | 'effects' | 'animation' | 'animators'

interface TextSectionComposerProps extends TextSectionProps {
  slots: TextSectionSlot[]
}

export function TextContentSection(props: TextSectionProps) {
  return <TextSectionComposer {...props} slots={['content']} />
}

export function TextStyleSection(props: TextSectionProps) {
  return <TextSectionComposer {...props} slots={['effects', 'animators']} />
}

export function TextEffectsSection(props: TextSectionProps) {
  return <TextSectionComposer {...props} slots={['effects', 'animation']} />
}

function TextSectionComposer({ items, canvas, slots, focusNewTitle }: TextSectionComposerProps) {
  const { t } = useTranslation()

  const setPropertiesPreviewNew = useGizmoStore((s) => s.setPropertiesPreviewNew)
  const clearPreview = useGizmoStore((s) => s.clearPreview)

  const {
    textItems,
    itemIds,
    sharedValues,
    activeEditorSpans,
    firstTextItem,
    shownItems,
    hasStructuredSpanEditor,
    supportedFontWeightOptions,
  } = useTextSectionSelection(items, canvas)

  const firstShownItem = shownItems[0]
  const previousFontFamilyRef = useRef<string | undefined>(sharedValues?.fontFamily)
  const sharedFontWeightRef = useRef<TextItem['fontWeight'] | undefined>(sharedValues?.fontWeight)
  sharedFontWeightRef.current = sharedValues?.fontWeight

  const {
    updateTextItems,
    handleTextChange,
    handleTextLiveChange,
    handleApplySpanLayout,
    previewLine,
    storeLine,
    handleLineItalicToggle,
    handleLineUnderlineToggle,
    handleFontSizeLiveChange,
    handleFontSizeChange,
    handleFontFamilyChange,
    handleFontWeightChange,
    handleBoldToggle,
    handleItalicToggle,
    handleUnderlineToggle,
    handleColorLiveChange,
    handleColorChange,
    handleBackgroundColorLiveChange,
    handleBackgroundColorChange,
    handleBackgroundColorClear,
    handleBackgroundRadiusLiveChange,
    handleBackgroundRadiusChange,
    handleTextAlignChange,
    handleVerticalAlignChange,
    handleLetterSpacingLiveChange,
    handleLetterSpacingChange,
    handleLineHeightLiveChange,
    handleLineHeightChange,
    handleTextPaddingLiveChange,
    handleTextPaddingChange,
    handleShadowColorLiveChange,
    handleShadowColorChange,
    handleShadowOffsetXLiveChange,
    handleShadowOffsetXChange,
    handleShadowOffsetYLiveChange,
    handleShadowOffsetYChange,
    handleShadowBlurLiveChange,
    handleShadowBlurChange,
    handleStrokeWidthLiveChange,
    handleStrokeWidthChange,
    handleStrokeColorLiveChange,
    handleStrokeColorChange,
    handleApplyTextEffectPreset,
    handleApplyTextStylePreset,
    handleTextStyleScaleChange,
  } = useTextSectionHandlers({
    textItems,
    itemIds,
    sharedValues,
    supportedFontWeightOptions,
    canvas,
    setPropertiesPreviewNew,
    clearPreview,
  })

  useEffect(() => {
    const currentFontFamily = sharedValues?.fontFamily
    if (previousFontFamilyRef.current === currentFontFamily) {
      return
    }

    previousFontFamilyRef.current = currentFontFamily

    const currentWeight = sharedFontWeightRef.current
    if (!currentWeight) {
      return
    }

    if (supportedFontWeightOptions.some((weight) => weight.value === currentWeight)) {
      return
    }

    const fallbackWeight = supportedFontWeightOptions[0]?.value
    if (!fallbackWeight) {
      return
    }

    updateTextItems({ fontWeight: fallbackWeight })
  }, [sharedValues?.fontFamily, supportedFontWeightOptions, updateTextItems])

  if (textItems.length === 0 || !sharedValues) {
    return null
  }

  const fontPreviewText =
    sharedValues.text ?? (firstTextItem ? getTextItemPlainText(firstTextItem) : '')
  const shadowOffsetX = sharedValues.shadowOffsetX
  const shadowOffsetY = sharedValues.shadowOffsetY
  const shadowBlur = sharedValues.shadowBlur
  const strokeWidth = sharedValues.strokeWidth
  const backgroundColorValue =
    sharedValues.backgroundColor || textItems[0]?.backgroundColor || '#000000'
  const hasAnyBackground = textItems.some((item) => item.backgroundColor !== undefined)
  const textPadding = sharedValues.textPadding
  const backgroundRadius = sharedValues.backgroundRadius
  const showContentSection = slots.includes('content')
  const showEffectSection = slots.includes('effects')
  const showAnimationSection = slots.includes('animation')
  const showAnimatorsOnly = slots.includes('animators') && !showAnimationSection

  return (
    <>
      {showContentSection && (
        <PropertySection
          title={t('editor.textSection.sectionTitle')}
          icon={Type}
          defaultOpen={true}
        >
          {/* Content editors run full-width (no gutter label) directly under
              the TEXT section header — no redundant "Content" sub-header. */}
          <div
            className="flex w-full min-w-0 flex-col gap-2"
            ref={(container) => {
              if (!container || !focusNewTitle?.current || focusNewTitle.current !== firstTextItem?.id) return
              const input = container.querySelector('textarea')
              if (!input) return
              focusNewTitle.current = null
              input.focus()
              input.select()
            }}
          >
            <TextLayoutControls
              hasStructuredSpans={Boolean(firstTextItem?.textSpans?.length)}
              activeSpanCount={activeEditorSpans.length}
              presetId={sharedValues.textStylePresetId}
              onApplyLayout={handleApplySpanLayout}
              onApplyStylePreset={handleApplyTextStylePreset}
            />
            <TextSpanLayoutToggle
              itemIds={itemIds}
              spanLayout={firstTextItem?.spanLayout}
              spanCount={activeEditorSpans.length}
            />
            {firstTextItem?.textSpans?.length ? (
              <TextSpanEditors
                key={itemIds.join()}
                items={shownItems}
                itemIds={itemIds}
                spans={activeEditorSpans}
                onChange={storeLine}
                onLiveChange={previewLine}
                onItalicToggle={handleLineItalicToggle}
                onUnderlineToggle={handleLineUnderlineToggle}
              />
            ) : (
              <TextPlainEditor
                key={itemIds.join()}
                value={sharedValues.text ?? ''}
                isMixed={sharedValues.text === undefined}
                onChange={handleTextChange}
                onLiveChange={handleTextLiveChange}
              />
            )}
            <AddTextLineButton
              itemIds={itemIds}
              isInline={firstTextItem?.spanLayout === 'inline'}
            />
          </div>
          {sharedValues.textStylePresetId && (
            <PropertyRow label={t('editor.textSection.scale')}>
              <KeyedField itemIds={itemIds} property="textStyleScale">
                <SliderInput
                  value={sharedValues.textStyleScale}
                  onChange={handleTextStyleScaleChange}
                  min={0.5}
                  max={6}
                  step={0.05}
                  unit="x"
                  formatValue={(value) => `${value.toFixed(2)}x`}
                  className="flex-1 min-w-0"
                />
                <KeyframeToggle
                  itemIds={itemIds}
                  property="textStyleScale"
                  currentValue={firstShownItem?.textStyleScale ?? 1}
                />
              </KeyedField>
            </PropertyRow>
          )}

          <TextTypographyControls
            enabled={!hasStructuredSpanEditor}
            fontFamily={sharedValues.fontFamily}
            fontSize={sharedValues.fontSize}
            fontWeight={sharedValues.fontWeight}
            fontStyle={sharedValues.fontStyle}
            underline={sharedValues.underline}
            fontPreviewText={fontPreviewText}
            supportedFontWeightOptions={supportedFontWeightOptions}
            itemIds={itemIds}
            fontSizeCurrentValue={firstShownItem?.fontSize ?? 60}
            onFontFamilyChange={handleFontFamilyChange}
            onFontSizeChange={handleFontSizeChange}
            onFontSizeLiveChange={handleFontSizeLiveChange}
            onFontWeightChange={handleFontWeightChange}
            onBoldToggle={handleBoldToggle}
            onItalicToggle={handleItalicToggle}
            onUnderlineToggle={handleUnderlineToggle}
          />

          <TextAlignControls
            textAlign={sharedValues.textAlign}
            verticalAlign={sharedValues.verticalAlign}
            onTextAlignChange={handleTextAlignChange}
            onVerticalAlignChange={handleVerticalAlignChange}
          />

          <TextColorControls
            enabled={!hasStructuredSpanEditor}
            color={sharedValues.color}
            backgroundColor={backgroundColorValue}
            hasAnyBackground={hasAnyBackground}
            letterSpacing={sharedValues.letterSpacing}
            onColorChange={handleColorChange}
            onColorLiveChange={handleColorLiveChange}
            onBackgroundColorChange={handleBackgroundColorChange}
            onBackgroundColorLiveChange={handleBackgroundColorLiveChange}
            onBackgroundColorClear={handleBackgroundColorClear}
            onLetterSpacingChange={handleLetterSpacingChange}
            onLetterSpacingLiveChange={handleLetterSpacingLiveChange}
          />

          <TextBoxControls
            lineHeight={sharedValues.lineHeight}
            textPadding={textPadding}
            backgroundRadius={backgroundRadius}
            itemIds={itemIds}
            lineHeightCurrentValue={firstShownItem?.lineHeight ?? 1.2}
            textPaddingCurrentValue={firstShownItem?.textPadding ?? 16}
            backgroundRadiusCurrentValue={firstShownItem?.backgroundRadius ?? 0}
            onLineHeightChange={handleLineHeightChange}
            onLineHeightLiveChange={handleLineHeightLiveChange}
            onTextPaddingChange={handleTextPaddingChange}
            onTextPaddingLiveChange={handleTextPaddingLiveChange}
            onBackgroundRadiusChange={handleBackgroundRadiusChange}
            onBackgroundRadiusLiveChange={handleBackgroundRadiusLiveChange}
          />
        </PropertySection>
      )}

      {showEffectSection && (
        <PropertySection title={t('editor.textSection.style')} icon={Palette} defaultOpen={true}>
          <TextEffectsControls
            itemIds={itemIds}
            shadowColor={sharedValues.shadowColor}
            shadowOffsetX={shadowOffsetX}
            shadowOffsetY={shadowOffsetY}
            shadowBlur={shadowBlur}
            strokeWidth={strokeWidth}
            strokeColor={sharedValues.strokeColor}
            shadowOffsetXCurrentValue={firstShownItem?.textShadow?.offsetX ?? 0}
            shadowOffsetYCurrentValue={firstShownItem?.textShadow?.offsetY ?? 0}
            shadowBlurCurrentValue={firstShownItem?.textShadow?.blur ?? 0}
            strokeWidthCurrentValue={firstShownItem?.stroke?.width ?? 0}
            onApplyPreset={handleApplyTextEffectPreset}
            onShadowColorChange={handleShadowColorChange}
            onShadowColorLiveChange={handleShadowColorLiveChange}
            onShadowOffsetXChange={handleShadowOffsetXChange}
            onShadowOffsetXLiveChange={handleShadowOffsetXLiveChange}
            onShadowOffsetYChange={handleShadowOffsetYChange}
            onShadowOffsetYLiveChange={handleShadowOffsetYLiveChange}
            onShadowBlurChange={handleShadowBlurChange}
            onShadowBlurLiveChange={handleShadowBlurLiveChange}
            onStrokeWidthChange={handleStrokeWidthChange}
            onStrokeWidthLiveChange={handleStrokeWidthLiveChange}
            onStrokeColorChange={handleStrokeColorChange}
            onStrokeColorLiveChange={handleStrokeColorLiveChange}
          />
        </PropertySection>
      )}

      {showAnimatorsOnly && (
        <div className="pt-2" data-testid="single-text-animator-section">
          <TextAnimatorPanel items={textItems} />
        </div>
      )}

      {showAnimationSection && (
        <PropertySection
          title={t('textMotion.sectionTitle')}
          icon={WandSparkles}
          defaultOpen={true}
        >
          <div className="flex flex-col gap-2 py-1">
            <p className="text-[10px] leading-snug text-muted-foreground/70">
              {t('textMotion.hint')}
            </p>
            <TextMotionSlotRows items={textItems} />
            <TextAnimatorPanel items={textItems} />
          </div>
        </PropertySection>
      )}
    </>
  )
}
