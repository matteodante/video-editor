import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Check, RotateCcw, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Separator } from '@/components/ui/separator'
import { useEditorExtensions } from '@/extensions'
import {
  UI_ACCENT_SWATCHES,
  UI_THEME_PRESETS,
  getHostThemePreview,
  normalizeFullHexColor,
  normalizeHexColor,
  resolveUiThemeVars,
  useUiThemeStore,
} from '@/shared/state/ui-theme-store'
import { cn } from '@/shared/ui/cn'

export function AppearancePanel() {
  const { t } = useTranslation()
  const presetId = useUiThemeStore((s) => s.presetId)
  const customBackground = useUiThemeStore((s) => s.customBackground)
  const customAccent = useUiThemeStore((s) => s.customAccent)
  const setPreset = useUiThemeStore((s) => s.setPreset)
  const setCustomBackground = useUiThemeStore((s) => s.setCustomBackground)
  const setCustomAccent = useUiThemeStore((s) => s.setCustomAccent)
  const reset = useUiThemeStore((s) => s.reset)

  useEditorExtensions()
  const hostPreview = getHostThemePreview()
  const hostMatchesCarbon =
    hostPreview.background.toLowerCase() === '#191916' &&
    hostPreview.primary.toLowerCase() === '#ffb28e'
  const visiblePresets = hostMatchesCarbon
    ? UI_THEME_PRESETS.filter((preset) => preset.id !== 'carbon')
    : UI_THEME_PRESETS

  const defaultVideo = resolveUiThemeVars({
    presetId: 'default', customBackground: null, customAccent: null,
  })['--color-timeline-video'] ?? '#344453'
  const activeVars = resolveUiThemeVars({ presetId, customBackground, customAccent })
  const effectiveBackground =
    normalizeHexColor(customBackground ?? activeVars['--background'] ?? hostPreview.background) ?? '#191916'
  const effectiveAccent =
    normalizeHexColor(customAccent ?? activeVars['--primary'] ?? hostPreview.primary) ?? '#ffb28e'

  const [bgDraft, setBgDraft] = useState(effectiveBackground)
  const [accentDraft, setAccentDraft] = useState(effectiveAccent)
  const [bgFocused, setBgFocused] = useState(false)
  const [accentFocused, setAccentFocused] = useState(false)

  useEffect(() => {
    if (!bgFocused) setBgDraft(effectiveBackground)
  }, [effectiveBackground, bgFocused])

  useEffect(() => {
    if (!accentFocused) setAccentDraft(effectiveAccent)
  }, [effectiveAccent, accentFocused])

  const commitBgDraft = () => {
    const normalized = normalizeHexColor(bgDraft)
    if (normalized) {
      setCustomBackground(normalized)
    } else {
      setBgDraft(effectiveBackground)
    }
  }

  const commitAccentDraft = () => {
    const normalized = normalizeHexColor(accentDraft)
    if (normalized) {
      setCustomAccent(normalized)
    } else {
      setAccentDraft(effectiveAccent)
    }
  }

  const isCustomized = presetId !== 'default' || customBackground !== null || customAccent !== null

  return (
    <div className="space-y-4">
      <div className="flex items-start justify-between gap-3">
        <div className="space-y-0.5">
          <Label className="text-sm">{t('settings.appearance.presetsTitle')}</Label>
          <p className="text-xs text-muted-foreground">{t('settings.appearance.presetsDescription')}</p>
        </div>
        {isCustomized && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={reset}
            data-testid="appearance-reset-btn"
            className="h-7 shrink-0 gap-1.5 text-xs"
          >
            <RotateCcw className="h-3 w-3" />
            {t('settings.appearance.resetPalette')}
          </Button>
        )}
      </div>

      <div className="grid grid-cols-2 gap-2" role="group" aria-label={t('settings.appearance.presetsTitle')}>
        {visiblePresets.map((preset) => {
          const preview = preset.id === 'default' ? hostPreview : preset.preview
          const video = preset.vars['--color-timeline-video'] ?? defaultVideo
          const selected =
            (presetId === preset.id || (hostMatchesCarbon && preset.id === 'default' && presetId === 'carbon')) &&
            customBackground === null &&
            customAccent === null
          return (
            <button
              key={preset.id}
              type="button"
              data-testid={`appearance-preset-${preset.id}`}
              aria-pressed={selected}
              onClick={() => setPreset(preset.id)}
              className={cn(
                'flex min-h-12 min-w-0 items-center justify-between gap-2 rounded-md border px-2.5 py-2 text-left text-xs transition-colors focus-visible:ring-2 focus-visible:ring-ring',
                selected
                  ? 'border-primary bg-primary/12 text-foreground'
                  : 'border-border bg-card/60 text-muted-foreground hover:border-foreground/25 hover:text-foreground',
              )}
            >
              <span className="flex min-w-0 items-center gap-2">
                <span
                  className="grid h-7 w-11 shrink-0 grid-cols-[1fr_2fr] grid-rows-[1fr_5px] gap-0.5 overflow-hidden rounded p-0.5 ring-1 ring-foreground/20"
                  aria-hidden="true"
                  style={{ backgroundColor: preview.background }}
                >
                  <span style={{ backgroundColor: preview.panel }} />
                  <span style={{ backgroundColor: preview.primary }} />
                  <span className="col-span-2" style={{ backgroundColor: video }} />
                </span>
                <span className="truncate font-medium">{t(preset.labelKey)}</span>
              </span>
              {selected && <Check className="h-3.5 w-3.5 shrink-0 text-primary" />}
            </button>
          )
        })}
      </div>

      <Separator />

      <div className="space-y-3">
        <div className="space-y-0.5">
          <Label className="text-sm">{t('settings.appearance.customTitle')}</Label>
          <p className="text-xs text-muted-foreground">{t('settings.appearance.customDescription')}</p>
        </div>

        {/* Custom surface background */}
        <div className="flex items-center justify-between gap-3">
          <Label htmlFor="appearance-bg-hex" className="text-xs text-muted-foreground">
            {t('settings.appearance.surfaceColor')}
          </Label>
          <div className="flex items-center gap-1.5">
            <label
              className="relative flex h-7 w-7 cursor-pointer items-center justify-center overflow-hidden rounded border border-border"
              style={{ backgroundColor: effectiveBackground }}
              title={t('settings.appearance.surfaceColor')}
            >
              <input
                type="color"
                aria-label={t('settings.appearance.surfaceColor')}
                value={effectiveBackground}
                onChange={(e) => setCustomBackground(e.target.value)}
                className="absolute inset-0 h-full w-full cursor-pointer opacity-0"
              />
            </label>
            <Input
              id="appearance-bg-hex"
              value={bgDraft}
              onFocus={() => setBgFocused(true)}
              onChange={(e) => {
                const raw = e.target.value
                setBgDraft(raw)
                const full = normalizeFullHexColor(raw)
                if (full) setCustomBackground(full)
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter') commitBgDraft()
              }}
              onBlur={() => {
                setBgFocused(false)
                commitBgDraft()
              }}
              className="h-7 w-24 font-mono text-xs"
              maxLength={7}
              spellCheck={false}
            />
            {customBackground !== null && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="h-7 w-7"
                onClick={() => setCustomBackground(null)}
                aria-label={t('settings.appearance.clearCustomColor')}
              >
                <X className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>
        </div>

        {/* Custom accent color */}
        <div className="space-y-2">
          <div className="flex items-center justify-between gap-3">
            <Label htmlFor="appearance-accent-hex" className="text-xs text-muted-foreground">
              {t('settings.appearance.accentColor')}
            </Label>
            <div className="flex items-center gap-1.5">
              <label
                className="relative flex h-7 w-7 cursor-pointer items-center justify-center overflow-hidden rounded border border-border"
                style={{ backgroundColor: effectiveAccent }}
                title={t('settings.appearance.accentColor')}
              >
                <input
                  type="color"
                  aria-label={t('settings.appearance.accentColor')}
                  value={effectiveAccent}
                  onChange={(e) => setCustomAccent(e.target.value)}
                  className="absolute inset-0 h-full w-full cursor-pointer opacity-0"
                />
              </label>
              <Input
                id="appearance-accent-hex"
                value={accentDraft}
                onFocus={() => setAccentFocused(true)}
                onChange={(e) => {
                  const raw = e.target.value
                  setAccentDraft(raw)
                  const full = normalizeFullHexColor(raw)
                  if (full) setCustomAccent(full)
                }}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') commitAccentDraft()
                }}
                onBlur={() => {
                  setAccentFocused(false)
                  commitAccentDraft()
                }}
                className="h-7 w-24 font-mono text-xs"
                maxLength={7}
                spellCheck={false}
              />
              {customAccent !== null && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="h-7 w-7"
                  onClick={() => setCustomAccent(null)}
                  aria-label={t('settings.appearance.clearCustomColor')}
                >
                  <X className="h-3.5 w-3.5" />
                </Button>
              )}
            </div>
          </div>

          <div
            className="flex flex-wrap items-center justify-end gap-1.5"
            role="group"
            aria-label={t('settings.appearance.accentSwatches')}
          >
            {UI_ACCENT_SWATCHES.map((swatch) => {
              const active = effectiveAccent.toLowerCase() === swatch.toLowerCase()
              return (
                <button
                  key={swatch}
                  type="button"
                  aria-label={swatch}
                  aria-pressed={active}
                  onClick={() => setCustomAccent(swatch)}
                  className={cn(
                    'h-5 w-5 rounded-full border transition-transform hover:scale-110',
                    active ? 'border-foreground ring-2 ring-ring ring-offset-1 ring-offset-background' : 'border-border',
                  )}
                  style={{ backgroundColor: swatch }}
                />
              )
            })}
          </div>
        </div>
      </div>
    </div>
  )
}
