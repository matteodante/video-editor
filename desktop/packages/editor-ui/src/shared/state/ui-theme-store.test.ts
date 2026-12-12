import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  UI_THEME_PRESETS,
  applyUiTheme,
  clampDarkSurface,
  contrastInkFor,
  contrastRatio,
  deriveSurfaceVars,
  normalizeFullHexColor,
  normalizeHexColor,
  relativeLuminance,
  resolveUiThemeVars,
  setHostThemeVars,
  useUiThemeStore,
} from './ui-theme-store'

describe('ui-theme-store', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    useUiThemeStore.getState().reset()
    setHostThemeVars(undefined)
  })

  it('normalizes 3-digit and 6-digit hex colors and rejects invalid or non-string values', () => {
    expect(normalizeHexColor('#ABC')).toBe('#aabbcc')
    expect(normalizeHexColor('070F0D')).toBe('#070f0d')
    expect(normalizeHexColor('#5bb8ff')).toBe('#5bb8ff')
    expect(normalizeHexColor('rgb(0,0,0)')).toBeNull()
    expect(normalizeHexColor('#12345')).toBeNull()
    expect(normalizeHexColor(null)).toBeNull()
    expect(normalizeHexColor(123456)).toBeNull()
    expect(normalizeHexColor({})).toBeNull()

    expect(normalizeFullHexColor('#123')).toBeNull()
    expect(normalizeFullHexColor('#123456')).toBe('#123456')
  })

  it('ensures every built-in preset meets WCAG AA contrast on buttons and dark cards', () => {
    for (const preset of UI_THEME_PRESETS) {
      if (preset.id === 'default') continue
      const bg = preset.vars['--background']!
      const card = preset.vars['--card']!
      const fg = preset.vars['--foreground']!
      const mutedFg = preset.vars['--muted-foreground']!
      const primary = preset.vars['--primary']!
      const primaryFg = preset.vars['--primary-foreground']!

      expect(contrastRatio(primary, primaryFg), `${preset.id} primary/ink`).toBeGreaterThanOrEqual(4.5)
      expect(contrastRatio(primary, card), `${preset.id} primary/card`).toBeGreaterThanOrEqual(4.5)
      expect(contrastRatio(bg, fg), `${preset.id} bg/fg`).toBeGreaterThanOrEqual(10)
      expect(contrastRatio(card, mutedFg), `${preset.id} card/muted`).toBeGreaterThanOrEqual(4.5)
    }
  })

  it('picks high-contrast foreground ink for light and dark accent colors', () => {
    for (const hex of ['#ffdb67', '#6fd6b3', '#34c795', '#3b82f6', '#f06469', '#e8ecf2', '#1a202c']) {
      const ink = contrastInkFor(hex)
      expect(contrastRatio(hex, ink)).toBeGreaterThanOrEqual(4.5)
    }
  })

  it('preserves host typeface while overriding palette presets and custom colors', () => {
    const hostVars = {
      '--background': '#102028',
      '--primary': '#ffd166',
      '--interface-face': 'Custom Sans',
    }
    setHostThemeVars(hostVars)

    const pineVars = resolveUiThemeVars(
      { presetId: 'pine', customBackground: null, customAccent: null },
      hostVars,
    )
    expect(pineVars['--background']).toBe('#070f0d')
    expect(pineVars['--primary']).toBe('#6fd6b3')
    expect(pineVars['--interface-face']).toBe('Custom Sans')

    const customVars = resolveUiThemeVars(
      { presetId: 'pine', customBackground: '#091210', customAccent: '#3b82f6' },
      hostVars,
    )
    expect(customVars['--background']).toBe('#091210')
    expect(customVars['--primary']).toBe('#3b82f6')
    expect(customVars['--ring']).toBe('#3b82f6')
    expect(customVars['--interface-face']).toBe('Custom Sans')
  })

  it('clamps bright custom backgrounds into a dark grading-safe range with AA/AAA contrast', () => {
    for (const raw of ['#08100d', '#333333', '#7a8a85', '#ffffff']) {
      const clamped = clampDarkSurface(raw)
      expect(relativeLuminance(clamped)).toBeLessThanOrEqual(0.046)
      const tokens = deriveSurfaceVars(raw)
      expect(contrastRatio(tokens['--background']!, tokens['--foreground']!)).toBeGreaterThanOrEqual(9)
      expect(contrastRatio(tokens['--card']!, tokens['--muted-foreground']!)).toBeGreaterThanOrEqual(4.5)
      expect(tokens['--color-timeline-video']).toBeDefined()
      expect(tokens['--color-timeline-audio']).toBeDefined()
    }
  })

  it('applies and clears inline CSS variables including host typeface on documentElement cleanly', () => {
    const props = new Map<string, string>()
    const style = {
      setProperty: (k: string, v: string) => {
        props.set(k, v)
      },
      removeProperty: (k: string) => {
        props.delete(k)
      },
      getPropertyValue: (k: string) => props.get(k) ?? '',
    }
    vi.stubGlobal('document', { documentElement: { style } })

    setHostThemeVars({ '--background': '#102028', '--primary': '#ffd166', '--interface-face': 'Custom Sans' })
    expect(style.getPropertyValue('--background')).toBe('#102028')

    useUiThemeStore.getState().setPreset('obsidian')
    expect(style.getPropertyValue('--background')).toBe('#0a0c10')
    expect(style.getPropertyValue('--primary')).toBe('#5bb8ff')
    expect(style.getPropertyValue('--interface-face')).toBe('Custom Sans')

    useUiThemeStore.getState().setCustomAccent('#1d4ed8')
    expect(style.getPropertyValue('--primary')).toBe('#1d4ed8')
    expect(style.getPropertyValue('--primary-foreground')).toBe('#f7fafc')

    useUiThemeStore.getState().reset()
    expect(style.getPropertyValue('--background')).toBe('#102028')
    expect(style.getPropertyValue('--primary')).toBe('#ffd166')

    setHostThemeVars(undefined)
    applyUiTheme()
    expect(style.getPropertyValue('--background')).toBe('')
    expect(style.getPropertyValue('--primary')).toBe('')
    expect(style.getPropertyValue('--interface-face')).toBe('')
  })
})
