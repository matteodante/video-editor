import type { ColorConfigDescription } from '@editor/host-bridge'
import type { ColorManagement } from '@/types/project'

/** The display whose views a project's HDR view picks from: present when a config can show and export PQ. */
export const PQ_DISPLAY = 'Rec.2100-PQ - Display'

/** The Select value of the "Custom config file…" item; no config is named this. */
export const CUSTOM_CONFIG_VALUE = 'custom-config-file'

/** What turning colour management on asks for: the engine's `ColorManagement::aces()`. */
export const DEFAULT_COLOR_MANAGEMENT: ColorManagement = {
  config: 'ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5',
  workingSpace: 'ACEScg',
  display: 'sRGB - Display',
  view: 'ACES 2.0 - SDR 100 nits (Rec.709)',
  hdrView: 'ACES 2.0 - HDR 1000 nits (P3 D65)',
}

export type ConfigLabel =
  | {
      readonly key: 'colorManagement.config.studio' | 'colorManagement.config.cg'
      readonly aces: string
      readonly ocio: string
    }
  | { readonly text: string }

const BUILTIN_URI = /^ocio:\/\/(studio|cg)-config-v[\d.]+_aces-v([\d.]+)_ocio-v([\d.]+)$/

export function isBuiltinConfig(config: string): boolean {
  return config.startsWith('ocio://')
}

/** A built-in's friendly name, an unknown built-in's URI, or a config file's name. */
export function configLabel(config: string): ConfigLabel {
  const builtin = BUILTIN_URI.exec(config)
  if (builtin) {
    const [, kind, aces, ocio] = builtin
    return { key: `colorManagement.config.${kind as 'studio' | 'cg'}`, aces: aces!, ocio: ocio! }
  }
  if (isBuiltinConfig(config)) return { text: config }
  return { text: config.split(/[\\/]/).pop() || config }
}

/** The config Select's items: the built-ins, then the project's own config when it is not one of them. */
export function configChoices(builtins: readonly string[], current: string | undefined): readonly string[] {
  return current === undefined || builtins.includes(current) ? builtins : [...builtins, current]
}

export function viewsOf(description: ColorConfigDescription, display: string): readonly string[] {
  return description.displays.find((entry) => entry.name === display)?.views ?? []
}

/** The HDR view choices, or `null` when the config has no PQ display (no HDR viewing or export). */
export function hdrViewOptions(description: ColorConfigDescription): readonly string[] | null {
  if (!description.pq) return null
  const views = viewsOf(description, PQ_DISPLAY)
  return views.length > 0 ? views : null
}

function pick(options: readonly string[], ...preferred: string[]): string | undefined {
  return preferred.find((value) => options.includes(value)) ?? options[0]
}

/**
 * The settings the engine accepts for `description`'s config, closest to `preferred`: each field
 * keeps its value when the config offers it, else the default's, else the first choice. The view
 * keeps its value when the display has it, else takes the display's first. Without a PQ display the
 * HDR view repeats the view, since the field is required. `null` when the config offers no working
 * space or no display with a view.
 */
export function resolveColorManagement(
  preferred: ColorManagement,
  description: ColorConfigDescription,
): ColorManagement | null {
  const workingSpace = pick(
    description.workingSpaces,
    preferred.workingSpace,
    DEFAULT_COLOR_MANAGEMENT.workingSpace,
  )
  const displays = description.displays.filter((entry) => entry.views.length > 0)
  const display = pick(
    displays.map((entry) => entry.name),
    preferred.display,
    DEFAULT_COLOR_MANAGEMENT.display,
  )
  if (workingSpace === undefined || display === undefined) return null
  const view = pick(viewsOf(description, display), preferred.view)!
  const hdrViews = hdrViewOptions(description)
  const hdrView = hdrViews
    ? pick(hdrViews, preferred.hdrView, DEFAULT_COLOR_MANAGEMENT.hdrView)!
    : view
  return { config: description.config, workingSpace, display, view, hdrView }
}
