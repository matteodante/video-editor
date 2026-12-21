import { create } from 'zustand'
import { createJSONStorage, persist, type StateStorage } from 'zustand/middleware'

export type UiThemePresetId =
  | 'default'
  | 'polar'
  | 'amethyst'
  | 'copper'
  | 'pine'
  | 'emerald'
  | 'graphite'
  | 'obsidian'
  | 'carbon'
  | 'cinema'

export interface UiThemePreset {
  readonly id: UiThemePresetId
  readonly labelKey: string
  readonly preview: {
    readonly background: string
    readonly panel: string
    readonly primary: string
  }
  readonly vars: Readonly<Record<string, string>>
}

/**
 * Managed theme tokens that user palette customization can override.
 * `--interface-face` is intentionally excluded so each app keeps its typeface.
 */
const UI_THEME_VAR_KEYS = [
  '--background',
  '--foreground',
  '--card',
  '--card-foreground',
  '--popover',
  '--popover-foreground',
  '--primary',
  '--primary-foreground',
  '--secondary',
  '--secondary-foreground',
  '--muted',
  '--muted-foreground',
  '--accent',
  '--accent-foreground',
  '--border',
  '--input',
  '--ring',
  '--panel-bg',
  '--panel-header',
  '--timeline-bg',
  '--sidebar',
  '--sidebar-foreground',
  '--sidebar-primary',
  '--sidebar-primary-foreground',
  '--sidebar-accent',
  '--sidebar-accent-foreground',
  '--sidebar-border',
  '--sidebar-ring',
  '--color-timeline-video',
  '--color-timeline-audio',
  '--waveform',
  '--color-timeline-io-handle',
] as const

const MAX_DARK_SURFACE_LUMINANCE = 0.045

function studioPreset(
  id: 'polar' | 'amethyst' | 'copper',
  background: string, primary: string, video: string, audio: string, waveform: string,
): UiThemePreset {
  const surfaces = deriveSurfaceVars(background)
  return {
    id,
    labelKey: `settings.appearance.presets.${id}`,
    preview: { background, panel: surfaces['--card']!, primary },
    vars: {
      ...surfaces,
      ...deriveAccentVars(primary),
      '--muted-foreground': '#c2c5d0',
      '--color-timeline-video': video,
      '--color-timeline-audio': audio,
      '--waveform': waveform,
      '--color-timeline-io-handle': primary,
    },
  }
}

export const UI_THEME_PRESETS: readonly UiThemePreset[] = [
  {
    id: 'default',
    labelKey: 'settings.appearance.presets.default',
    preview: { background: '#191916', panel: '#22221f', primary: '#ffb28e' },
    vars: {},
  },
  studioPreset('polar', '#0b1524', '#91d9ff', '#224965', '#283465', '#acbfff'),
  studioPreset('amethyst', '#16131e', '#c4a4ff', '#483263', '#253f60', '#95d6ff'),
  studioPreset('copper', '#1b1514', '#ff995e', '#603627', '#263951', '#a8d7ff'),
  {
    id: 'graphite',
    labelKey: 'settings.appearance.presets.graphite',
    preview: { background: '#0d0e11', panel: '#15171c', primary: '#e8ecf2' },
    vars: {
      '--background': '#0d0e11',
      '--foreground': '#f3f5f8',
      '--card': '#15171c',
      '--card-foreground': '#f3f5f8',
      '--popover': '#191c22',
      '--popover-foreground': '#f3f5f8',
      '--primary': '#e8ecf2',
      '--primary-foreground': '#0b0c0e',
      '--secondary': '#21242c',
      '--secondary-foreground': '#e5e9f0',
      '--muted': '#1b1d24',
      '--muted-foreground': '#9ca3b0',
      '--accent': '#282c36',
      '--accent-foreground': '#f3f5f8',
      '--border': '#2d313c',
      '--input': '#21242c',
      '--ring': '#e8ecf2',
      '--panel-bg': '#15171c',
      '--panel-header': '#111317',
      '--timeline-bg': '#08090b',
      '--sidebar': '#111317',
      '--sidebar-foreground': '#f3f5f8',
      '--sidebar-primary': '#e8ecf2',
      '--sidebar-primary-foreground': '#0b0c0e',
      '--sidebar-accent': '#282c36',
      '--sidebar-accent-foreground': '#f3f5f8',
      '--sidebar-border': '#2d313c',
      '--sidebar-ring': '#e8ecf2',
      '--color-timeline-video': '#212936',
      '--color-timeline-audio': '#172529',
      '--waveform': '#7cb8d9',
      '--color-timeline-io-handle': '#7cb8d9',
    },
  },
  {
    id: 'obsidian',
    labelKey: 'settings.appearance.presets.obsidian',
    preview: { background: '#0a0c10', panel: '#12151d', primary: '#5bb8ff' },
    vars: {
      '--background': '#0a0c10',
      '--foreground': '#eef2f7',
      '--card': '#12151d',
      '--card-foreground': '#eef2f7',
      '--popover': '#161a24',
      '--popover-foreground': '#eef2f7',
      '--primary': '#5bb8ff',
      '--primary-foreground': '#06131f',
      '--secondary': '#1b202b',
      '--secondary-foreground': '#e2e8f2',
      '--muted': '#151923',
      '--muted-foreground': '#95a1b4',
      '--accent': '#212838',
      '--accent-foreground': '#eef2f7',
      '--border': '#252d3d',
      '--input': '#1b212e',
      '--ring': '#5bb8ff',
      '--panel-bg': '#12151d',
      '--panel-header': '#0e1117',
      '--timeline-bg': '#06080b',
      '--sidebar': '#0e1117',
      '--sidebar-foreground': '#eef2f7',
      '--sidebar-primary': '#5bb8ff',
      '--sidebar-primary-foreground': '#06131f',
      '--sidebar-accent': '#212838',
      '--sidebar-accent-foreground': '#eef2f7',
      '--sidebar-border': '#252d3d',
      '--sidebar-ring': '#5bb8ff',
      '--color-timeline-video': '#18283b',
      '--color-timeline-audio': '#11232b',
      '--waveform': '#60b5f8',
      '--color-timeline-io-handle': '#60b5f8',
    },
  },
  {
    id: 'carbon',
    labelKey: 'settings.appearance.presets.carbon',
    preview: { background: '#191916', panel: '#22221f', primary: '#ffb28e' },
    vars: {
      '--background': '#191916',
      '--foreground': '#f6f3e7',
      '--card': '#22221f',
      '--card-foreground': '#f6f3e7',
      '--popover': '#252520',
      '--popover-foreground': '#f6f3e7',
      '--primary': '#ffb28e',
      '--primary-foreground': '#191916',
      '--secondary': '#32322d',
      '--secondary-foreground': '#ece9df',
      '--muted': '#2b2b26',
      '--muted-foreground': '#b7b6aa',
      '--accent': '#3b3932',
      '--accent-foreground': '#fff9ea',
      '--border': '#41413a',
      '--input': '#383832',
      '--ring': '#ffb28e',
      '--panel-bg': '#22221f',
      '--panel-header': '#1d1d19',
      '--timeline-bg': '#121210',
      '--sidebar': '#1c1c19',
      '--sidebar-foreground': '#f6f3e7',
      '--sidebar-primary': '#ffb28e',
      '--sidebar-primary-foreground': '#191916',
      '--sidebar-accent': '#37362f',
      '--sidebar-accent-foreground': '#f6f3e7',
      '--sidebar-border': '#41413a',
      '--sidebar-ring': '#ffb28e',
      '--color-timeline-video': '#344453',
      '--color-timeline-audio': '#203d35',
      '--waveform': '#95d3bf',
      '--color-timeline-io-handle': '#bad6ff',
    },
  },
  {
    id: 'cinema',
    labelKey: 'settings.appearance.presets.cinema',
    preview: { background: '#0a0b0d', panel: '#141519', primary: '#f06469' },
    vars: {
      '--background': '#0a0b0d',
      '--foreground': '#f4f4f6',
      '--card': '#141519',
      '--card-foreground': '#f4f4f6',
      '--popover': '#181a1f',
      '--popover-foreground': '#f4f4f6',
      '--primary': '#f06469',
      '--primary-foreground': '#140506',
      '--secondary': '#212329',
      '--secondary-foreground': '#e6e7ec',
      '--muted': '#1a1c21',
      '--muted-foreground': '#9d9fa9',
      '--accent': '#282a31',
      '--accent-foreground': '#f4f4f6',
      '--border': '#2d3038',
      '--input': '#212329',
      '--ring': '#f06469',
      '--panel-bg': '#141519',
      '--panel-header': '#101114',
      '--timeline-bg': '#060708',
      '--sidebar': '#101114',
      '--sidebar-foreground': '#f4f4f6',
      '--sidebar-primary': '#f06469',
      '--sidebar-primary-foreground': '#140506',
      '--sidebar-accent': '#282a31',
      '--sidebar-accent-foreground': '#f4f4f6',
      '--sidebar-border': '#2d3038',
      '--sidebar-ring': '#f06469',
      '--color-timeline-video': '#282024',
      '--color-timeline-audio': '#182224',
      '--waveform': '#8aa6b5',
      '--color-timeline-io-handle': '#8aa6b5',
    },
  },
  {
    id: 'pine',
    labelKey: 'settings.appearance.presets.pine',
    preview: { background: '#070f0d', panel: '#0e1916', primary: '#6fd6b3' },
    vars: {
      '--background': '#070f0d',
      '--foreground': '#eff7f4',
      '--card': '#0e1916',
      '--card-foreground': '#eff7f4',
      '--popover': '#111f1b',
      '--popover-foreground': '#eff7f4',
      '--primary': '#6fd6b3',
      '--primary-foreground': '#051812',
      '--secondary': '#162520',
      '--secondary-foreground': '#e3f2ec',
      '--muted': '#121f1b',
      '--muted-foreground': '#9ab5ac',
      '--accent': '#1a2d27',
      '--accent-foreground': '#eff7f4',
      '--border': '#223630',
      '--input': '#172823',
      '--ring': '#6fd6b3',
      '--panel-bg': '#0e1916',
      '--panel-header': '#0a1412',
      '--timeline-bg': '#040a08',
      '--sidebar': '#0a1412',
      '--sidebar-foreground': '#eff7f4',
      '--sidebar-primary': '#6fd6b3',
      '--sidebar-primary-foreground': '#051812',
      '--sidebar-accent': '#1a2d27',
      '--sidebar-accent-foreground': '#eff7f4',
      '--sidebar-border': '#223630',
      '--sidebar-ring': '#6fd6b3',
      '--color-timeline-video': '#152e27',
      '--color-timeline-audio': '#0e241e',
      '--waveform': '#6fd6b3',
      '--color-timeline-io-handle': '#6fd6b3',
    },
  },
  {
    id: 'emerald',
    labelKey: 'settings.appearance.presets.emerald',
    preview: { background: '#060d0b', panel: '#0e1714', primary: '#34c795' },
    vars: {
      '--background': '#060d0b',
      '--foreground': '#f1f7f4',
      '--card': '#0e1714',
      '--card-foreground': '#f1f7f4',
      '--popover': '#121d19',
      '--popover-foreground': '#f1f7f4',
      '--primary': '#34c795',
      '--primary-foreground': '#051812',
      '--secondary': '#17241f',
      '--secondary-foreground': '#e6f3ee',
      '--muted': '#121e1a',
      '--muted-foreground': '#9ab3aa',
      '--accent': '#1b2e27',
      '--accent-foreground': '#f1f7f4',
      '--border': '#23352f',
      '--input': '#182722',
      '--ring': '#34c795',
      '--panel-bg': '#0e1714',
      '--panel-header': '#091210',
      '--timeline-bg': '#040807',
      '--sidebar': '#091210',
      '--sidebar-foreground': '#f1f7f4',
      '--sidebar-primary': '#34c795',
      '--sidebar-primary-foreground': '#051812',
      '--sidebar-accent': '#1b2e27',
      '--sidebar-accent-foreground': '#f1f7f4',
      '--sidebar-border': '#23352f',
      '--sidebar-ring': '#34c795',
      '--color-timeline-video': '#142a23',
      '--color-timeline-audio': '#0d201a',
      '--waveform': '#58c7a0',
      '--color-timeline-io-handle': '#58c7a0',
    },
  },
] as const

export const UI_ACCENT_SWATCHES = [
  '#ffce4d',
  '#c4a4ff',
  '#5bb8ff',
  '#4f8cff',
  '#ffb28e',
  '#6fd6b3',
  '#e8ecf2',
  '#f06469',
] as const

const PRESET_MAP = new Map<UiThemePresetId, UiThemePreset>(
  UI_THEME_PRESETS.map((preset) => [preset.id, preset]),
)

function isUiThemePresetId(value: unknown): value is UiThemePresetId {
  return typeof value === 'string' && PRESET_MAP.has(value as UiThemePresetId)
}

export function normalizeHexColor(raw: unknown): string | null {
  if (typeof raw !== 'string') return null
  const trimmed = raw.trim().replace(/^#/, '')
  if (/^[0-9a-fA-F]{3}$/.test(trimmed)) {
    const [r, g, b] = trimmed
    return `#${r}${r}${g}${g}${b}${b}`.toLowerCase()
  }
  if (/^[0-9a-fA-F]{6}$/.test(trimmed)) {
    return `#${trimmed.toLowerCase()}`
  }
  return null
}

export function normalizeFullHexColor(raw: unknown): string | null {
  if (typeof raw !== 'string') return null
  const trimmed = raw.trim().replace(/^#/, '')
  if (/^[0-9a-fA-F]{6}$/.test(trimmed)) {
    return `#${trimmed.toLowerCase()}`
  }
  return null
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.slice(1)
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ]
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (n: number) => Math.max(0, Math.min(255, Math.round(n)))
  return (
    '#' +
    [clamp(r), clamp(g), clamp(b)].map((n) => n.toString(16).padStart(2, '0')).join('')
  )
}

function mixHex(baseHex: string, targetHex: string, amount: number): string {
  const [r1, g1, b1] = hexToRgb(baseHex)
  const [r2, g2, b2] = hexToRgb(targetHex)
  return rgbToHex(
    r1 + (r2 - r1) * amount,
    g1 + (g2 - g1) * amount,
    b1 + (b2 - b1) * amount,
  )
}

export function relativeLuminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((channel) => {
    const s = channel / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
}

export function contrastRatio(hexA: string, hexB: string): number {
  const lumA = relativeLuminance(hexA)
  const lumB = relativeLuminance(hexB)
  const lighter = Math.max(lumA, lumB)
  const darker = Math.min(lumA, lumB)
  return (lighter + 0.05) / (darker + 0.05)
}

export function contrastInkFor(hex: string): string {
  const darkInk = '#090c0e'
  const lightInk = '#f7fafc'
  return contrastRatio(hex, darkInk) >= contrastRatio(hex, lightInk) ? darkInk : lightInk
}

/**
 * Keeps custom workspace backgrounds inside a dark NLE grading range while
 * preserving the user's chosen hue so ruler ticks, scopes, wordmarks, and
 * contrast ratios stay legible across every panel.
 */
export function clampDarkSurface(baseHex: string): string {
  if (relativeLuminance(baseHex) <= MAX_DARK_SURFACE_LUMINANCE) {
    return baseHex
  }
  let lo = 0
  let hi = 1
  for (let i = 0; i < 14; i++) {
    const mid = (lo + hi) / 2
    const candidate = mixHex(baseHex, '#06080a', mid)
    if (relativeLuminance(candidate) > MAX_DARK_SURFACE_LUMINANCE) {
      lo = mid
    } else {
      hi = mid
    }
  }
  return mixHex(baseHex, '#06080a', hi)
}

export function deriveSurfaceVars(rawBaseHex: string): Record<string, string> {
  const baseHex = clampDarkSurface(rawBaseHex)
  const timeline = mixHex(baseHex, '#000000', 0.34)
  const header = mixHex(baseHex, '#ffffff', 0.03)
  const panel = mixHex(baseHex, '#ffffff', 0.055)
  const popover = mixHex(baseHex, '#ffffff', 0.075)
  const muted = mixHex(baseHex, '#ffffff', 0.085)
  const input = mixHex(baseHex, '#ffffff', 0.105)
  const control = mixHex(baseHex, '#ffffff', 0.125)
  const accent = mixHex(baseHex, '#ffffff', 0.145)
  const border = mixHex(baseHex, '#ffffff', 0.19)
  const fg = '#f2f6f8'
  const fgSoft = '#e5ecef'
  const fgMuted = mixHex(baseHex, '#e2edf2', 0.72)

  return {
    '--background': baseHex,
    '--foreground': fg,
    '--card': panel,
    '--card-foreground': fg,
    '--popover': popover,
    '--popover-foreground': fg,
    '--secondary': control,
    '--secondary-foreground': fgSoft,
    '--muted': muted,
    '--muted-foreground': fgMuted,
    '--accent': accent,
    '--accent-foreground': fg,
    '--border': border,
    '--input': input,
    '--panel-bg': panel,
    '--panel-header': header,
    '--timeline-bg': timeline,
    '--sidebar': header,
    '--sidebar-foreground': fg,
    '--sidebar-accent': accent,
    '--sidebar-accent-foreground': fg,
    '--sidebar-border': border,
    '--color-timeline-video': mixHex(baseHex, '#487596', 0.24),
    '--color-timeline-audio': mixHex(baseHex, '#296e5b', 0.24),
  }
}

function deriveAccentVars(accentHex: string): Record<string, string> {
  const ink = contrastInkFor(accentHex)
  const ring = contrastRatio(accentHex, '#14161a') >= 3.5 ? accentHex : mixHex(accentHex, '#ffffff', 0.45)
  return {
    '--primary': accentHex,
    '--primary-foreground': ink,
    '--ring': ring,
    '--sidebar-primary': accentHex,
    '--sidebar-primary-foreground': ink,
    '--sidebar-ring': ring,
  }
}

let hostThemeVars: Readonly<Record<string, string>> | undefined
let appliedHostKeys: string[] = []

export function getHostThemePreview(): { background: string; panel: string; primary: string } {
  return {
    background: hostThemeVars?.['--background'] ?? '#191916',
    panel: hostThemeVars?.['--card'] ?? hostThemeVars?.['--panel-bg'] ?? '#22221f',
    primary: hostThemeVars?.['--primary'] ?? '#ffb28e',
  }
}

export function resolveUiThemeVars(
  state: Pick<UiThemeState, 'presetId' | 'customBackground' | 'customAccent'>,
  hostVars: Readonly<Record<string, string>> | undefined = hostThemeVars,
): Record<string, string> {
  const resolved: Record<string, string> = {}

  if (hostVars) {
    for (const [key, value] of Object.entries(hostVars)) {
      resolved[key] = value
    }
  }

  const preset = PRESET_MAP.get(state.presetId)
  if (preset && preset.id !== 'default') {
    for (const [key, value] of Object.entries(preset.vars)) {
      resolved[key] = value
    }
  }

  const bg = normalizeHexColor(state.customBackground)
  if (bg) {
    Object.assign(resolved, deriveSurfaceVars(bg))
  }

  const accent = normalizeHexColor(state.customAccent)
  if (accent) {
    Object.assign(resolved, deriveAccentVars(accent))
  }

  return resolved
}

export function applyUiTheme(
  state: Pick<UiThemeState, 'presetId' | 'customBackground' | 'customAccent'> = useUiThemeStore.getState(),
  hostVars: Readonly<Record<string, string>> | undefined = hostThemeVars,
): void {
  if (typeof document === 'undefined') return
  const root = document.documentElement

  for (const key of UI_THEME_VAR_KEYS) {
    root.style.removeProperty(key)
  }
  for (const key of appliedHostKeys) {
    root.style.removeProperty(key)
  }

  const resolved = resolveUiThemeVars(state, hostVars)
  appliedHostKeys = hostVars ? Object.keys(hostVars) : []
  for (const [key, value] of Object.entries(resolved)) {
    root.style.setProperty(key, value)
  }
}

export function setHostThemeVars(vars: Readonly<Record<string, string>> | undefined): void {
  hostThemeVars = vars
  applyUiTheme(useUiThemeStore.getState(), vars)
}

const safeLocalStorage: StateStorage = {
  getItem: (name) => {
    try {
      return typeof window !== 'undefined' && window.localStorage
        ? window.localStorage.getItem(name)
        : null
    } catch {
      return null
    }
  },
  setItem: (name, value) => {
    try {
      if (typeof window !== 'undefined' && window.localStorage) {
        window.localStorage.setItem(name, value)
      }
    } catch {
      // Ignore quota / read-only storage errors during live picker drags.
    }
  },
  removeItem: (name) => {
    try {
      if (typeof window !== 'undefined' && window.localStorage) {
        window.localStorage.removeItem(name)
      }
    } catch {
      // Ignore storage errors.
    }
  },
}

export interface UiThemeState {
  presetId: UiThemePresetId
  customBackground: string | null
  customAccent: string | null
  setPreset: (presetId: UiThemePresetId) => void
  setCustomBackground: (hex: string | null) => void
  setCustomAccent: (hex: string | null) => void
  reset: () => void
}

export const useUiThemeStore = create<UiThemeState>()(
  persist(
    (set) => ({
      presetId: 'default',
      customBackground: null,
      customAccent: null,
      setPreset: (presetId) => {
        const next: UiThemePresetId = isUiThemePresetId(presetId) ? presetId : 'default'
        set({ presetId: next, customBackground: null, customAccent: null })
      },
      setCustomBackground: (hex) => {
        const normalized = hex === null ? null : normalizeHexColor(hex)
        if (hex !== null && normalized === null) return
        set({ customBackground: normalized ? clampDarkSurface(normalized) : null })
      },
      setCustomAccent: (hex) => {
        const normalized = hex === null ? null : normalizeHexColor(hex)
        if (hex !== null && normalized === null) return
        set({ customAccent: normalized })
      },
      reset: () => set({ presetId: 'default', customBackground: null, customAccent: null }),
    }),
    {
      name: 'editor-ui-theme',
      storage: createJSONStorage(() => safeLocalStorage),
      partialize: (state) => ({
        presetId: state.presetId,
        customBackground: state.customBackground,
        customAccent: state.customAccent,
      }),
      merge: (persisted, current) => {
        const raw = persisted && typeof persisted === 'object' ? (persisted as Record<string, unknown>) : {}
        const presetId = isUiThemePresetId(raw.presetId) ? raw.presetId : current.presetId
        const rawBg = normalizeHexColor(raw.customBackground)
        const customBackground = rawBg ? clampDarkSurface(rawBg) : null
        const customAccent = normalizeHexColor(raw.customAccent)
        return {
          ...current,
          presetId,
          customBackground,
          customAccent,
        }
      },
      onRehydrateStorage: () => (state) => {
        if (state) {
          applyUiTheme(state)
        }
      },
    },
  ),
)

useUiThemeStore.subscribe((state) => {
  applyUiTheme(state)
})
