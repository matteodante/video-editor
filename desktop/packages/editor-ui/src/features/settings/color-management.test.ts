import { describe, expect, it } from 'vitest'
import type { ColorConfigDescription } from '@editor/host-bridge'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  DEFAULT_COLOR_MANAGEMENT,
  configChoices,
  configLabel,
  hdrViewOptions,
  resolveColorManagement,
} from './color-management'

const STUDIO = 'ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5'
const CG = 'ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5'

const studioDescription: ColorConfigDescription = {
  config: STUDIO,
  workingSpaces: ['ACES2065-1', 'ACEScg', 'ACEScct', 'Linear Rec.709 (sRGB)'],
  displays: [
    { name: 'sRGB - Display', views: ['ACES 2.0 - SDR 100 nits (Rec.709)', 'Un-tone-mapped', 'Raw'] },
    { name: 'Display P3 - Display', views: ['ACES 2.0 - SDR 100 nits (P3 D65)', 'Un-tone-mapped', 'Raw'] },
    {
      name: 'Rec.2100-PQ - Display',
      views: ['ACES 2.0 - HDR 500 nits (P3 D65)', 'ACES 2.0 - HDR 1000 nits (P3 D65)', 'Raw'],
    },
  ],
  pq: true,
  hlg: true,
}

const sdrOnlyDescription: ColorConfigDescription = {
  config: '/Volumes/SSD/looks/sdr-only.ocio',
  workingSpaces: ['scene_linear', 'log'],
  displays: [
    { name: 'Empty', views: [] },
    { name: 'sRGB', views: ['Film', 'Raw'] },
  ],
  pq: false,
  hlg: false,
}

describe('resolveColorManagement', () => {
  it('keeps the default settings on the studio config they come from', () => {
    expect(resolveColorManagement(DEFAULT_COLOR_MANAGEMENT, studioDescription)).toEqual(
      DEFAULT_COLOR_MANAGEMENT,
    )
  })

  it('keeps the view when the new display has it, else takes the display first view', () => {
    const untoneMapped = { ...DEFAULT_COLOR_MANAGEMENT, view: 'Un-tone-mapped' }
    expect(
      resolveColorManagement({ ...untoneMapped, display: 'Display P3 - Display' }, studioDescription),
    ).toEqual({ ...untoneMapped, display: 'Display P3 - Display' })

    expect(
      resolveColorManagement(
        { ...DEFAULT_COLOR_MANAGEMENT, display: 'Display P3 - Display' },
        studioDescription,
      ),
    ).toEqual({
      ...DEFAULT_COLOR_MANAGEMENT,
      display: 'Display P3 - Display',
      view: 'ACES 2.0 - SDR 100 nits (P3 D65)',
    })
  })

  it('keeps an HDR view of the PQ display, else falls back to the default, else the first', () => {
    const hdr500 = { ...DEFAULT_COLOR_MANAGEMENT, hdrView: 'ACES 2.0 - HDR 500 nits (P3 D65)' }
    expect(resolveColorManagement(hdr500, studioDescription)?.hdrView).toBe(hdr500.hdrView)
    expect(
      resolveColorManagement({ ...DEFAULT_COLOR_MANAGEMENT, hdrView: 'Missing' }, studioDescription)
        ?.hdrView,
    ).toBe(DEFAULT_COLOR_MANAGEMENT.hdrView)
    const noDefaultHdr: ColorConfigDescription = {
      ...studioDescription,
      displays: studioDescription.displays.map((display) =>
        display.name === 'Rec.2100-PQ - Display' ? { ...display, views: ['PQ only'] } : display,
      ),
    }
    expect(resolveColorManagement(DEFAULT_COLOR_MANAGEMENT, noDefaultHdr)?.hdrView).toBe('PQ only')
  })

  it('moves to a config without the old choices and repeats the view as HDR view when it has no PQ display', () => {
    expect(
      resolveColorManagement(
        { ...DEFAULT_COLOR_MANAGEMENT, config: sdrOnlyDescription.config },
        sdrOnlyDescription,
      ),
    ).toEqual({
      config: sdrOnlyDescription.config,
      workingSpace: 'scene_linear',
      display: 'sRGB',
      view: 'Film',
      hdrView: 'Film',
    })
    const raw = resolveColorManagement(
      {
        config: sdrOnlyDescription.config,
        workingSpace: 'log',
        display: 'sRGB',
        view: 'Raw',
        hdrView: 'Film',
      },
      sdrOnlyDescription,
    )
    expect(raw).toMatchObject({ workingSpace: 'log', view: 'Raw', hdrView: 'Raw' })
  })

  it('is null for a config with no working space or no display that has a view', () => {
    expect(
      resolveColorManagement(DEFAULT_COLOR_MANAGEMENT, { ...studioDescription, workingSpaces: [] }),
    ).toBeNull()
    expect(
      resolveColorManagement(DEFAULT_COLOR_MANAGEMENT, {
        ...studioDescription,
        displays: [{ name: 'Empty', views: [] }],
      }),
    ).toBeNull()
  })
})

describe('config labels and choices', () => {
  it('names the built-ins by kind and versions, an unknown built-in by URI and a file by its name', () => {
    expect(configLabel(STUDIO)).toEqual({ key: 'colorManagement.config.studio', aces: '2.0', ocio: '2.5' })
    expect(configLabel(CG)).toEqual({ key: 'colorManagement.config.cg', aces: '2.0', ocio: '2.5' })
    expect(configLabel('ocio://default')).toEqual({ text: 'ocio://default' })
    expect(configLabel('/Volumes/SSD/looks/show.ocio')).toEqual({ text: 'show.ocio' })
    expect(configLabel('C:\\looks\\show.ocio')).toEqual({ text: 'show.ocio' })
  })

  it('lists the project config after the built-ins only when it is not one of them', () => {
    expect(configChoices([STUDIO, CG], STUDIO)).toEqual([STUDIO, CG])
    expect(configChoices([STUDIO, CG], '/Volumes/SSD/show.ocio')).toEqual([
      STUDIO,
      CG,
      '/Volumes/SSD/show.ocio',
    ])
    expect(configChoices([], STUDIO)).toEqual([STUDIO])
  })

  it('offers HDR views only for a config with a PQ display', () => {
    expect(hdrViewOptions(studioDescription)).toEqual(studioDescription.displays[2]!.views)
    expect(hdrViewOptions(sdrOnlyDescription)).toBeNull()
    expect(hdrViewOptions({ ...sdrOnlyDescription, pq: true })).toBeNull()
  })
})

const partials = import.meta.glob<{ default: Record<string, unknown> }>(
  '@/i18n/locales/partials/*/color-management.json',
  { eager: true },
)

function keyPaths(tree: unknown, prefix = ''): string[] {
  if (typeof tree !== 'object' || tree === null) return [prefix]
  return Object.entries(tree)
    .flatMap(([key, value]) => keyPaths(value, prefix ? `${prefix}.${key}` : key))
    .sort()
}

function partial(lang: string): Record<string, unknown> | undefined {
  return Object.entries(partials).find(([path]) =>
    path.endsWith(`/partials/${lang}/color-management.json`),
  )?.[1].default
}

/** Every key the settings panel, the viewer HDR toggle and the export dynamic range ask for. */
const KEYS = [
  'colorManagement.title',
  'colorManagement.description',
  'colorManagement.hdrHint',
  'colorManagement.config.label',
  'colorManagement.config.studio',
  'colorManagement.config.cg',
  'colorManagement.config.custom',
  'colorManagement.config.fileFilter',
  'colorManagement.config.file',
  'colorManagement.workingFormat.label',
  'colorManagement.workingFormat.float16',
  'colorManagement.workingFormat.float32',
  'colorManagement.workingFormat.lockedByColorManagement',
  'colorManagement.workingFormat.gpuFallback',
  'colorManagement.workingSpace',
  'colorManagement.display',
  'colorManagement.view',
  'colorManagement.hdrView',
  'colorManagement.noHdr',
  'colorManagement.loading',
  'colorManagement.errors.describe',
  'colorManagement.errors.unusable',
  'colorManagement.errors.apply',
  'colorManagement.errors.builtins',
  'colorManagement.viewer.hdr',
  'colorManagement.viewer.showHdr',
  'colorManagement.viewer.showSdr',
  'colorManagement.viewer.noHeadroom',
  'colorManagement.viewer.needsConfig',
  'colorManagement.export.dynamicRange',
  'colorManagement.export.sdr',
  'colorManagement.export.pq',
  'colorManagement.export.hlg',
  'colorManagement.export.needsConfig',
]

describe('color management locales', () => {
  it('every language has a color-management.json with the English key tree', () => {
    const english = keyPaths(partial('en'))
    expect(english).toEqual([...KEYS].sort())
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      expect(partial(lang), lang).toBeDefined()
      expect(keyPaths(partial(lang)), lang).toEqual(english)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s has its own text for every key and fills the built-in names', (lang) => {
    const t = localeTranslator(lang)
    const missing = KEYS.filter((key) => {
      const text = t(key, { defaultValue: '' })
      return typeof text !== 'string' || text.trim() === ''
    })
    expect(missing).toEqual([])
    expect(t('colorManagement.config.studio', { aces: '2.0', ocio: '2.5' })).toBe(
      'ACES 2.0 Studio (OCIO 2.5)',
    )
    expect(t('colorManagement.errors.apply', { message: 'unknown view' })).toContain('unknown view')
  })
})
