import { useTranslation } from 'react-i18next'
import { NumberSlider } from '../number-slider'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  DEFAULT_CHROMA_KEY_SETTINGS,
  DEFAULT_LUMA_KEY_SETTINGS,
  KEYER_VIEW_MODES,
  normalizeChromaKeySettings,
  normalizeLumaKeySettings,
  type ChromaKeySettings,
  type KeyerViewMode,
  type LumaKeySettings,
} from './types'

// Only send the edited controls, including any coupled limit moved by normalization.
// Replacing every control with its base value would flatten animated siblings during a drag.
function changedSettings<T extends object>(before: T, after: T): Partial<T> {
  const changed: Partial<T> = {}
  for (const key in after) {
    if (before[key] !== after[key]) changed[key] = after[key]
  }
  return changed
}

interface KeyerViewSelectorProps {
  readonly viewMode: KeyerViewMode
  readonly onChange: (mode: KeyerViewMode) => void
  readonly disabled?: boolean
}

function KeyerViewSelector({
  viewMode,
  onChange,
  disabled = false,
}: KeyerViewSelectorProps) {
  const { t } = useTranslation()
  return (
    <div className="space-y-1.5" data-testid="keyer-view-selector">
      <Label className="text-[11px] font-medium text-muted-foreground">
        {t('roto.keyer.viewModeLabel')}
      </Label>
      <div className="grid grid-cols-[1fr_1.5fr_1fr] gap-1" role="radiogroup" aria-label={t('roto.keyer.viewModeLabel')}>
        {KEYER_VIEW_MODES.map((mode) => {
          const active = viewMode === mode
          return (
            <Button
              key={mode}
              type="button"
              size="sm"
              variant={active ? 'default' : 'outline'}
              disabled={disabled}
              role="radio"
              aria-checked={active}
              data-testid={`keyer-view-${mode}`}
              className="h-auto min-h-7 min-w-0 whitespace-normal [overflow-wrap:anywhere] px-1 py-1 text-[11px] leading-tight"
              onClick={() => onChange(mode)}
            >
              {t(`roto.keyer.views.${mode}`)}
            </Button>
          )
        })}
      </div>
    </div>
  )
}

function KeyerSlider({
  id, label, value, min = 0, max = 1, disabled, onChange,
}: {
  id: string
  label: string
  value: number
  min?: number
  max?: number
  disabled: boolean
  onChange: (value: number, preview?: boolean) => void
}) {
  return (
    <NumberSlider
      id={id}
      label={label}
      value={value * 100}
      min={min * 100}
      max={max * 100}
      step={1}
      unit="%"
      disabled={disabled}
      onChange={(percent, preview) => onChange(percent / 100, preview)}
    />
  )
}

export interface KeyerMatteControlsProps {
  readonly settings: Partial<ChromaKeySettings>
  readonly onChange: (next: Partial<ChromaKeySettings>, preview?: boolean) => void
  readonly disabled?: boolean
}

/** Upgraded Chroma Keyer controls: Final/Screen Matte/Status view, core matte clip black/white,
 *  screen softness, spill suppression, and edge choke. */
export function KeyerMatteControls({
  settings,
  onChange,
  disabled = false,
}: KeyerMatteControlsProps) {
  const { t } = useTranslation()
  const value = normalizeChromaKeySettings(settings)

  const patch = (next: Partial<ChromaKeySettings>, preview?: boolean) =>
    onChange(changedSettings(value, normalizeChromaKeySettings({ ...value, ...next })), preview)

  return (
    <section
      className="space-y-3 rounded-md border border-border/60 bg-secondary/20 p-3"
      data-testid="chroma-key-matte-controls"
    >
      <div className="flex items-center justify-between">
        <h3 className="text-xs font-semibold">{t('roto.keyer.chromaTitle')}</h3>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={disabled}
          className="h-6 px-2 text-[11px]"
          onClick={() => onChange(DEFAULT_CHROMA_KEY_SETTINGS)}
        >
          {t('roto.actions.reset')}
        </Button>
      </div>

      <KeyerViewSelector
        viewMode={value.viewMode}
        onChange={(viewMode) => patch({ viewMode })}
        disabled={disabled}
      />

      <div className="space-y-2">
        <KeyerSlider
          id="chroma-screen-softness"
          label={t('roto.keyer.screenSoftness')}
          value={value.screenSoftness}
          disabled={disabled}
          onChange={(screenSoftness, preview) => patch({ screenSoftness }, preview)}
        />

        <KeyerSlider
          id="chroma-clip-black"
          label={t('roto.keyer.clipBlack')}
          value={value.clipBlack}
          max={0.95}
          disabled={disabled}
          onChange={(clipBlack, preview) => patch({ clipBlack }, preview)}
        />

        <KeyerSlider
          id="chroma-clip-white"
          label={t('roto.keyer.clipWhite')}
          value={value.clipWhite}
          min={0.05}
          disabled={disabled}
          onChange={(clipWhite, preview) => patch({ clipWhite }, preview)}
        />

        <KeyerSlider
          id="chroma-edge-choke"
          label={t('roto.keyer.edgeChoke')}
          value={value.edgeChoke}
          min={-1}
          disabled={disabled}
          onChange={(edgeChoke, preview) => patch({ edgeChoke }, preview)}
        />

        <KeyerSlider
          id="chroma-spill"
          label={t('roto.keyer.spillSuppression')}
          value={value.spillSuppression}
          disabled={disabled}
          onChange={(spillSuppression, preview) => patch({ spillSuppression }, preview)}
        />
      </div>
    </section>
  )
}

export interface LumaKeyPanelProps {
  readonly settings: Partial<LumaKeySettings>
  readonly onChange: (next: Partial<LumaKeySettings>, preview?: boolean) => void
  readonly disabled?: boolean
}

/** HDR-safe Luma Keyer panel with low/high luminance thresholds, softness, invert matte,
 *  core matte clipping, edge choke, and Final/Screen Matte/Status views. */
export function LumaKeyPanel({ settings, onChange, disabled = false }: LumaKeyPanelProps) {
  const { t } = useTranslation()
  const value = normalizeLumaKeySettings(settings)

  const patch = (next: Partial<LumaKeySettings>, preview?: boolean) =>
    onChange(changedSettings(value, normalizeLumaKeySettings({ ...value, ...next })), preview)

  return (
    <section
      className="space-y-3 rounded-md border border-border/60 bg-secondary/20 p-3"
      data-testid="luma-key-panel"
    >
      <div className="flex items-center justify-between">
        <h3 className="text-xs font-semibold">{t('roto.keyer.lumaTitle')}</h3>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={disabled}
          className="h-6 px-2 text-[11px]"
          onClick={() => onChange(DEFAULT_LUMA_KEY_SETTINGS)}
        >
          {t('roto.actions.reset')}
        </Button>
      </div>

      <KeyerViewSelector
        viewMode={value.viewMode}
        onChange={(viewMode) => patch({ viewMode })}
        disabled={disabled}
      />

      <div className="space-y-2">
        <KeyerSlider
          id="luma-threshold-low"
          label={t('roto.keyer.thresholdLow')}
          value={value.thresholdLow}
          disabled={disabled}
          onChange={(thresholdLow, preview) => patch({ thresholdLow }, preview)}
        />

        <KeyerSlider
          id="luma-threshold-high"
          label={t('roto.keyer.thresholdHigh')}
          value={value.thresholdHigh}
          disabled={disabled}
          onChange={(thresholdHigh, preview) => patch({ thresholdHigh }, preview)}
        />

        <KeyerSlider
          id="luma-softness"
          label={t('roto.keyer.softness')}
          value={value.softness}
          disabled={disabled}
          onChange={(softness, preview) => patch({ softness }, preview)}
        />

        <div className="flex items-center justify-between pt-1">
          <Label htmlFor="luma-invert-switch" className="text-[11px]">
            {t('roto.keyer.invertMatte')}
          </Label>
          <Switch
            id="luma-invert-switch"
            checked={value.invert}
            disabled={disabled}
            data-testid="luma-invert-switch"
            onCheckedChange={(invert) => patch({ invert })}
          />
        </div>
      </div>
    </section>
  )
}
