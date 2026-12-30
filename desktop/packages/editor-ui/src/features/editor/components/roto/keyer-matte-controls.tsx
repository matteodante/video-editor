import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Slider } from '@/components/ui/slider'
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

export interface KeyerMatteControlsProps {
  readonly settings: Partial<ChromaKeySettings>
  readonly onChange: (next: ChromaKeySettings) => void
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

  const patch = (next: Partial<ChromaKeySettings>) =>
    onChange(normalizeChromaKeySettings({ ...value, ...next }))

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
        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.screenSoftness')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.screenSoftness * 100)}%
            </span>
          </div>
          <Slider
            value={[value.screenSoftness]}
            min={0}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="chroma-screen-softness-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ screenSoftness: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.clipBlack')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.clipBlack * 100)}%
            </span>
          </div>
          <Slider
            value={[value.clipBlack]}
            min={0}
            max={0.95}
            step={0.01}
            disabled={disabled}
            data-testid="chroma-clip-black-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ clipBlack: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.clipWhite')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.clipWhite * 100)}%
            </span>
          </div>
          <Slider
            value={[value.clipWhite]}
            min={0.05}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="chroma-clip-white-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ clipWhite: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.edgeChoke')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.edgeChoke * 100)}%
            </span>
          </div>
          <Slider
            value={[value.edgeChoke]}
            min={-1}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="chroma-edge-choke-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ edgeChoke: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.spillSuppression')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.spillSuppression * 100)}%
            </span>
          </div>
          <Slider
            value={[value.spillSuppression]}
            min={0}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="chroma-spill-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ spillSuppression: v })
            }}
          />
        </div>
      </div>
    </section>
  )
}

export interface LumaKeyPanelProps {
  readonly settings: Partial<LumaKeySettings>
  readonly onChange: (next: LumaKeySettings) => void
  readonly disabled?: boolean
}

/** HDR-safe Luma Keyer panel with low/high luminance thresholds, softness, invert matte,
 *  core matte clipping, edge choke, and Final/Screen Matte/Status views. */
export function LumaKeyPanel({ settings, onChange, disabled = false }: LumaKeyPanelProps) {
  const { t } = useTranslation()
  const value = normalizeLumaKeySettings(settings)

  const patch = (next: Partial<LumaKeySettings>) =>
    onChange(normalizeLumaKeySettings({ ...value, ...next }))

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
        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.thresholdLow')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.thresholdLow * 100)}%
            </span>
          </div>
          <Slider
            value={[value.thresholdLow]}
            min={0}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="luma-threshold-low-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ thresholdLow: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.thresholdHigh')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.thresholdHigh * 100)}%
            </span>
          </div>
          <Slider
            value={[value.thresholdHigh]}
            min={0}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="luma-threshold-high-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ thresholdHigh: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.keyer.softness')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(value.softness * 100)}%
            </span>
          </div>
          <Slider
            value={[value.softness]}
            min={0}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="luma-softness-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') patch({ softness: v })
            }}
          />
        </div>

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
