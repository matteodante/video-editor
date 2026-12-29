import { afterEach, describe, expect, it } from 'vitest'
import { applyI18nOverrides, i18n, i18nReady, loadLanguageResources } from './index'
import { SUPPORTED_LANGUAGE_CODES } from './languages'
import { localeTranslator, localeTree } from './test-locale-trees'
import { EXPRESSION_CONTROL_KINDS, type DirectLinkableProperty } from '@/types/keyframe'
import { PROMOTABLE_EXPRESSION_CONTROL_KINDS } from '@/types/composition-controls'
import { LAYER_STYLE_FIELDS, LAYER_STYLE_KINDS, LAYER_STYLE_POSITIONS } from '@/types/layer-style'
import { MASK_MODES, TRACK_MATTE_MODES } from '@/types/masks'
import {
  EXPRESSION_GUIDE_ITEMS,
  getExpressionPresets,
} from '@/features/keyframes/components/dopesheet-editor/dopesheet-expression-catalog'
import {
  MERGE_PATHS_MODES,
  OFFSET_LINE_JOINS,
  PATH_POINT_KINDS,
  REPEATER_COMPOSITE_ORDERS,
  SHAPE_MODIFIER_KINDS,
} from '@/features/editor/components/shapes/types'
import {
  EMITTER_SHAPE_KINDS,
  PARTICLE_BLEND_MODES,
  PARTICLE_PRESET_IDS,
  SPRITE_KINDS,
} from '@/features/editor/components/particles/types'
import { INPAINT_QUALITIES, KEYER_VIEW_MODES, ROTO_TOOL_MODES } from '@/features/editor/components/roto/types'
import {
  EXTRUSION_BEVEL_STYLES,
  EXTRUSION_DIRECTIONS,
  FOG3D_MODES,
  LIGHT3D_KINDS,
  LIGHT_FALLOFF_MODES,
  SKY3D_KINDS,
} from '@/features/editor/components/scene3d/types'

type LocaleTree = Record<string, unknown>

const baseRawLocales = import.meta.glob<string>('./locales/*.json', {
  eager: true,
  query: '?raw',
  import: 'default',
})
const partialRawLocales = import.meta.glob<string>('./locales/partials/*/*.json', {
  eager: true,
  query: '?raw',
  import: 'default',
})
const uiSourceFiles = import.meta.glob<string>(
  ['../**/*.ts', '../**/*.tsx', '!../**/*.test.*', '!../**/*.spec.*', '!../**/*.d.ts'],
  {
    eager: true,
    query: '?raw',
    import: 'default',
  },
)

function isPlainObject(value: unknown): value is LocaleTree {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function collectLeafKeys(tree: LocaleTree, prefix = ''): string[] {
  const keys: string[] = []
  for (const [k, v] of Object.entries(tree)) {
    const full = prefix ? `${prefix}.${k}` : k
    if (isPlainObject(v)) keys.push(...collectLeafKeys(v, full))
    else keys.push(full)
  }
  return keys
}

function readLeaf(tree: unknown, dotted: string): unknown {
  return dotted.split('.').reduce<unknown>(
    (node, part) => (isPlainObject(node) ? node[part] : undefined),
    tree,
  )
}

function extractPlaceholders(text: string): string[] {
  return [...text.matchAll(/\{\{(\w+)\}\}/g)].map((m) => m[1]!).sort()
}

function parsePartial(lang: string, file: string): LocaleTree | undefined {
  const raw = partialRawLocales[`./locales/partials/${lang}/${file}`]
  return raw !== undefined ? (JSON.parse(raw) as LocaleTree) : undefined
}

describe('i18n locale deduplication guard (ARCH2-05)', () => {
  it('has zero duplicate leaf keys across base and partial JSON files in every locale', () => {
    const collisions: string[] = []
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const seen = new Map<string, string>()
      const baseRel = `./locales/${lang}.json`
      const baseRaw = baseRawLocales[baseRel]
      expect(baseRaw).toBeDefined()
      const baseSlice = JSON.parse(baseRaw ?? '{}') as LocaleTree
      for (const key of collectLeafKeys(baseSlice)) {
        seen.set(key, baseRel)
      }
      const prefix = `./locales/partials/${lang}/`
      const partials = Object.entries(partialRawLocales)
        .filter(([p]) => p.startsWith(prefix))
        .sort(([a], [b]) => a.localeCompare(b))
      for (const [rel, rawText] of partials) {
        const raw = JSON.parse(rawText) as LocaleTree
        const normalized = rel.endsWith('/effects.json') && !isPlainObject(raw.effects) ? { effects: raw } : raw
        for (const key of collectLeafKeys(normalized)) {
          const prev = seen.get(key)
          if (prev !== undefined) {
            collisions.push(`[${lang}] ${key}: ${prev} vs ${rel}`)
          } else {
            seen.set(key, rel)
          }
        }
      }
    }
    expect(collisions).toEqual([])
  })

  it('keeps identical leaf key sets across all 10 locales', () => {
    const keysByLang = new Map<string, Set<string>>()
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const merged = new Set<string>()
      const baseSlice = JSON.parse(baseRawLocales[`./locales/${lang}.json`] ?? '{}') as LocaleTree
      for (const key of collectLeafKeys(baseSlice)) merged.add(key)
      const prefix = `./locales/partials/${lang}/`
      for (const [rel, rawText] of Object.entries(partialRawLocales)) {
        if (!rel.startsWith(prefix)) continue
        const raw = JSON.parse(rawText) as LocaleTree
        const normalized =
          rel.endsWith('/effects.json') && !isPlainObject(raw.effects) ? { effects: raw } : raw
        for (const key of collectLeafKeys(normalized)) merged.add(key)
      }
      keysByLang.set(lang, merged)
    }
    const enKeys = keysByLang.get('en') ?? new Set<string>()
    const mismatches: string[] = []
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      if (lang === 'en') continue
      const langKeys = keysByLang.get(lang) ?? new Set<string>()
      for (const key of enKeys) {
        if (!langKeys.has(key)) mismatches.push(`[${lang}] missing ${key}`)
      }
      for (const key of langKeys) {
        if (!enKeys.has(key)) mismatches.push(`[${lang}] extra ${key}`)
      }
    }
    expect(mismatches).toEqual([])
  })

  it('defines every static t() / i18n.t() key referenced in editor-ui inside en', () => {
    const enKeys = new Set<string>()
    const baseSlice = JSON.parse(baseRawLocales['./locales/en.json'] ?? '{}') as LocaleTree
    for (const key of collectLeafKeys(baseSlice)) enKeys.add(key)
    for (const [rel, rawText] of Object.entries(partialRawLocales)) {
      if (!rel.startsWith('./locales/partials/en/')) continue
      const raw = JSON.parse(rawText) as LocaleTree
      const normalized =
        rel.endsWith('/effects.json') && !isPlainObject(raw.effects) ? { effects: raw } : raw
      for (const key of collectLeafKeys(normalized)) enKeys.add(key)
    }

    const missing: string[] = []
    const staticKeyRe = /(?:\bi18n\.t|\bt)\(\s*(['"])([A-Za-z0-9_.-]+)\1/g
    for (const [rel, source] of Object.entries(uiSourceFiles)) {
      staticKeyRe.lastIndex = 0
      let match: RegExpExecArray | null
      while ((match = staticKeyRe.exec(source)) !== null) {
        const key = match[2]!
        if (!key.includes('.')) continue
        if (!enKeys.has(key) && !enKeys.has(`${key}_one`) && !enKeys.has(`${key}_other`)) {
          missing.push(`${rel}: ${key}`)
        }
      }
    }
    expect(missing).toEqual([])
  })

  it('keeps every partial file in key parity across all 10 locales with non-empty strings and placeholder parity', () => {
    expect(SUPPORTED_LANGUAGE_CODES).toHaveLength(10)
    const enPartials = Object.keys(partialRawLocales)
      .filter((rel) => rel.startsWith('./locales/partials/en/'))
      .map((rel) => rel.slice('./locales/partials/en/'.length))
      .sort()
    expect(enPartials.length).toBeGreaterThan(0)

    const placeholderCheckedPartials = new Set([
      'captions.json',
      'transcription.json',
      'interchange.json',
      'transcript-editing.json',
      'plugins.json',
      'wasm-ae.json',
      'audio-plugins.json',
    ])
    const minCounts: Record<string, number> = {
      'plugins.json': 35,
      'wasm-ae.json': 24,
      'audio-plugins.json': 35,
      'workspaces.json': 45,
      'camera-tracker.json': 20,
      'tracker.json': 22,
      'puppet.json': 26,
      'particles.json': 36,
      'roto.json': 26,
      'text-animator.json': 51,
    }

    for (const file of enPartials) {
      const enTree = parsePartial('en', file)!
      const enKeys = collectLeafKeys(enTree).sort()
      expect(enKeys.length, `en/${file} non-empty`).toBeGreaterThan(0)
      if (minCounts[file] !== undefined) {
        expect(enKeys.length, `en/${file} min key count`).toBeGreaterThanOrEqual(minCounts[file]!)
      }
      for (const lang of SUPPORTED_LANGUAGE_CODES) {
        const tree = parsePartial(lang, file)
        expect(tree, `missing ${lang}/${file}`).toBeDefined()
        expect(collectLeafKeys(tree!).sort(), `${lang}/${file} key parity`).toEqual(enKeys)
        for (const key of enKeys) {
          const val = readLeaf(tree, key)
          expect(typeof val === 'string' && val.trim().length > 0, `${lang}/${file} ${key}`).toBe(true)
          if (placeholderCheckedPartials.has(file)) {
            expect(extractPlaceholders(val as string), `${lang}/${file} ${key} placeholders`).toEqual(
              extractPlaceholders(readLeaf(enTree, key) as string),
            )
          }
        }
      }
    }

    const enFull = localeTree('en')
    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const own = localeTree(lang)
      const val = readLeaf(own, 'transcript.toastRemoved')
      expect(typeof val === 'string' && val.trim().length > 0, `${lang} transcript.toastRemoved`).toBe(true)
      expect(extractPlaceholders(val as string), `${lang} transcript.toastRemoved`).toEqual(
        extractPlaceholders(readLeaf(enFull, 'transcript.toastRemoved') as string),
      )
    }
  })
})

const PRESET_FAMILY_PROPERTIES: readonly DirectLinkableProperty[] = [
  'position',
  'anchor',
  'scale',
  'rotation',
  'opacity',
  'trimPathStart',
  'trimPathOffset',
  'maskExpansion',
]

describe('dynamic enum and feature locale contracts across all 10 locales', () => {
  it('covers all 8 dynamic enum key contracts and expression catalog entries', () => {
    const enTree = localeTree('en')
    const assertKeysExist = (label: string, keys: readonly string[]) => {
      const missing = keys.filter((k) => {
        const v = readLeaf(enTree, k)
        return typeof v !== 'string' || v.trim().length === 0
      })
      expect(missing, label).toEqual([])
    }

    // 1. Expressions: preset families, guide items, and Expression Control kinds (+ non-en translations)
    const exprKeys = new Set(collectLeafKeys(parsePartial('en', 'expressions.json')!))
    const presetKeys = PRESET_FAMILY_PROPERTIES.map((p) => getExpressionPresets(p).map((x) => x.key))
    for (const keys of presetKeys) expect(new Set(keys).size).toBe(keys.length)
    const exprCatalogKeys = [
      ...presetKeys.flat().flatMap((k) => [`${k}.label`, `${k}.description`]),
      ...Object.values(EXPRESSION_GUIDE_ITEMS)
        .flat()
        .flatMap((item) => [
          `expressions.reference.${item.id}.title`,
          `expressions.reference.${item.id}.description`,
          ...('syntaxKey' in item ? [item.syntaxKey] : []),
        ]),
      ...EXPRESSION_CONTROL_KINDS.map((kind) => `expressions.controls.kinds.${kind}`),
    ]
    expect(exprCatalogKeys.filter((k) => !exprKeys.has(k)), 'expressions catalog').toEqual([])
    const enT = localeTranslator('en')
    for (const lang of SUPPORTED_LANGUAGE_CODES.filter((l) => l !== 'en')) {
      const t = localeTranslator(lang)
      for (const kind of EXPRESSION_CONTROL_KINDS) {
        const key = `expressions.controls.kinds.${kind}`
        expect(t(key, { defaultValue: '' }), `${lang} ${key}`).not.toBe(enT(key, { defaultValue: '' }))
      }
    }

    // 2. Templates: exact key tree including PROMOTABLE_EXPRESSION_CONTROL_KINDS
    const templateKeys = [
      'templates.tabLabel',
      'templates.projectSection',
      'templates.packagesSection',
      'templates.projectEmpty',
      'templates.packagesEmpty',
      'templates.controlCount',
      'templates.addToTimeline',
      'templates.saveAsPackage',
      'templates.import',
      'templates.refresh',
      'templates.added',
      'templates.saved',
      'templates.imported',
      'templates.errors.commandFailed',
      'templates.errors.addFailed',
      'templates.errors.saveFailed',
      'templates.errors.importFailed',
      'templates.errors.listFailed',
      'templates.controls.authoringTitle',
      'templates.controls.authoringHint',
      'templates.controls.add',
      'templates.controls.addAnother',
      'templates.controls.allExposed',
      'templates.controls.noCandidates',
      'templates.controls.rename',
      'templates.controls.remove',
      'templates.controls.instanceTitle',
      'templates.controls.instanceHint',
      'templates.controls.overridden',
      'templates.controls.reset',
      'templates.controls.properties.text',
      'templates.controls.properties.textColor',
      'templates.controls.properties.fillColor',
      'templates.controls.properties.strokeColor',
      ...PROMOTABLE_EXPRESSION_CONTROL_KINDS.map((kind) => `templates.controls.kinds.${kind}`),
      'templates.controls.axes.x',
      'templates.controls.axes.y',
      'templates.controls.axes.z',
    ]
    expect(collectLeafKeys(parsePartial('en', 'templates.json')!).sort()).toEqual([...templateKeys].sort())

    // 3. Layer styles & Time Remap
    assertKeysExist('layerStyles', [
      'layerStyles.title',
      'layerStyles.add',
      'layerStyles.empty',
      'layerStyles.toggle',
      'layerStyles.remove',
      ...LAYER_STYLE_KINDS.map((kind) => `layerStyles.kinds.${kind}`),
      ...new Set(Object.values(LAYER_STYLE_FIELDS).flatMap((fields) => fields.map((f) => f.labelKey))),
      ...LAYER_STYLE_POSITIONS.map((pos) => `layerStyles.positions.${pos}`),
      'keyframes.groups.layerStyles',
      'timeRemap.title',
      'timeRemap.remap',
      'timeRemap.time',
      'keyframes.groups.timeRemap',
    ])

    // 4. Shapes modifiers, point kinds, repeater, offset joins, merge modes
    assertKeysExist('shapes', [
      'shapes.autoOrient.title',
      'shapes.autoOrient.off',
      'shapes.autoOrient.alongPath',
      'shapes.autoOrient.towardsCamera',
      'shapes.autoOrient.towardsPointOfInterest',
      ...SHAPE_MODIFIER_KINDS.map((k) => `shapes.modifiers.kinds.${k}`),
      ...PATH_POINT_KINDS.map((k) => `shapes.common.pointKinds.${k}`),
      ...REPEATER_COMPOSITE_ORDERS.map((k) => `shapes.repeater.composites.${k}`),
      ...OFFSET_LINE_JOINS.map((k) => `shapes.offsetPaths.joins.${k}`),
      ...MERGE_PATHS_MODES.map((k) => `shapes.mergePaths.modes.${k}`),
    ])

    // 5. Particles presets, emitter shapes, sprites, blend modes
    assertKeysExist('particles', [
      'particles.title',
      ...PARTICLE_PRESET_IDS.map((p) => `particles.presets.${p}`),
      ...EMITTER_SHAPE_KINDS.map((s) => `particles.emitter.shapes.${s}`),
      ...SPRITE_KINDS.map((k) => `particles.visual.sprites.${k}`),
      ...PARTICLE_BLEND_MODES.map((m) => `particles.visual.blendModes.${m}`),
    ])

    // 6. Roto & Keyer tool modes, inpaint qualities, keyer view modes
    assertKeysExist('roto', [
      'roto.title',
      ...ROTO_TOOL_MODES.map((m) => `roto.tools.${m}`),
      ...INPAINT_QUALITIES.map((q) => `roto.inpaint.qualities.${q}`),
      ...KEYER_VIEW_MODES.map((m) => `roto.keyer.views.${m}`),
    ])

    // 7. Scene3D lights, falloff, extrusion directions & bevels, sky kinds, fog modes
    assertKeysExist('scene3dLights', [
      'scene3dLights.light.title',
      ...LIGHT3D_KINDS.map((k) => `scene3dLights.light.kinds.${k}`),
      ...LIGHT_FALLOFF_MODES.map((m) => `scene3dLights.light.falloffModes.${m}`),
      ...EXTRUSION_DIRECTIONS.map((d) => `scene3dLights.extrusion.directions.${d}`),
      ...EXTRUSION_BEVEL_STYLES.map((s) => `scene3dLights.extrusion.bevelStyles.${s}`),
      ...SKY3D_KINDS.map((k) => `scene3dLights.scene.skyKinds.${k}`),
      ...FOG3D_MODES.map((m) => `scene3dLights.scene.fogModes.${m}`),
    ])

    // 8. Masks & Track Mattes
    assertKeysExist('masks', [
      'masks.mode',
      ...MASK_MODES.map((m) => `masks.modes.${m}`),
      'masks.expansion',
      'masks.trackMatte.title',
      ...TRACK_MATTE_MODES.map((m) => `masks.trackMatte.modes.${m}`),
      ...TRACK_MATTE_MODES.map((m) => `masks.trackMatte.hints.${m}`),
      'keyframes.properties.maskExpansion',
      'keyframes.groups.mask',
      'editor.shapeSection.mixed',
      'editor.shapeSection.resetToDefault',
    ])
  })

  it('keeps exact key trees and required feature/interpolation strings across all 10 locales', () => {
    expect(collectLeafKeys(parsePartial('en', 'color-management.json')!).sort()).toEqual([
      'colorManagement.config.cg',
      'colorManagement.config.custom',
      'colorManagement.config.file',
      'colorManagement.config.fileFilter',
      'colorManagement.config.label',
      'colorManagement.config.studio',
      'colorManagement.description',
      'colorManagement.display',
      'colorManagement.errors.apply',
      'colorManagement.errors.builtins',
      'colorManagement.errors.describe',
      'colorManagement.errors.unusable',
      'colorManagement.export.dynamicRange',
      'colorManagement.export.hlg',
      'colorManagement.export.needsConfig',
      'colorManagement.export.pq',
      'colorManagement.export.sdr',
      'colorManagement.hdrHint',
      'colorManagement.hdrView',
      'colorManagement.loading',
      'colorManagement.noHdr',
      'colorManagement.title',
      'colorManagement.view',
      'colorManagement.viewer.hdr',
      'colorManagement.viewer.needsConfig',
      'colorManagement.viewer.noHeadroom',
      'colorManagement.viewer.showHdr',
      'colorManagement.viewer.showSdr',
      'colorManagement.workingFormat.float16',
      'colorManagement.workingFormat.float32',
      'colorManagement.workingFormat.gpuFallback',
      'colorManagement.workingFormat.label',
      'colorManagement.workingFormat.lockedByColorManagement',
      'colorManagement.workingSpace',
    ])

    expect(collectLeafKeys(parsePartial('en', 'transcript-editing.json')!).sort()).toEqual([
      'textCut.engineMissing',
      'textCut.failed',
      'textCut.refusal.keyframes',
      'textCut.refusal.linkedClips',
      'textCut.refusal.unmappedClips',
      'transcriptPauses.apply',
      'transcriptPauses.computing',
      'transcriptPauses.failed',
      'transcriptPauses.invalid',
      'transcriptPauses.label',
      'transcriptPauses.needsTranscript',
      'transcriptPauses.none',
      'transcriptPauses.preview',
      'transcriptPauses.toastRemoved',
      'transcriptPauses.unit',
    ])

    const requiredFeatureKeys = [
      'toolbar.importCaptions',
      'toolbar.userGuide',
      'interchange.formats.otio.label',
      'interchange.formats.aaf.label',
      'interchange.modes.export',
      'interchange.modes.import',
      'puppet.title',
      'multicam.syncDialog.title',
      'multicam.syncDialog.needTwoAngles',
      'multicam.actions.flattenToTracks',
      'scene3d.views.activeCamera',
      'scene3d.inspector.layerTitle',
      'scene3d.inspector.cameraTitle',
      'scene3d.dof.fStop',
      'tracker.title',
      'cameraTracker.title',
      'plugins.manager.title',
      'wasmAe.installDialog.title',
      'wasmAe.aeImportDialog.title',
      'effects.section.title',
      'effects.names.gpu-hue-curves',
      'effects.names.gpu-color-match',
      'effects.hueCurves.hueVsSat',
      'effects.colorMatch.matchColor',
      'timeline.keyframeEditor.legend.colorsHeading',
      'export.settings.alphaMode',
      'export.settings.alphaModeStraight',
      'export.settings.alphaModePremultiplied',
      'export.settings.presetProres4444Alpha',
      'export.settings.presetAv1',
      'export.settings.alphaBadge.straight',
      'export.settings.alphaBadge.premultiplied',
      'export.settings.categoryAll',
      'export.settings.categorySequence',
      'export.errors.missingShadowPiecePath',
      'export.errors.missingShadowPieceFile',
      'export.preflight.checks.missing-extension-files-blocks-export.title',
      'export.preflight.checks.missing-extension-files-blocks-export.detail',
      'export.preflight.checks.missing-extension-files-blocks-export.detail_one',
      'export.preflight.checks.missing-extension-files-blocks-export.detail_other',
      'export.preflight.checks.missing-extension-files-blocks-export.fix',
      'export.preflight.checks.missing-extension-files-blocks-export.fix_one',
      'export.preflight.checks.missing-extension-files-blocks-export.fix_other',
      'editor.autoSave.finishCurrentEdit',
      'editor.autoSave.timelineOutOfSync',
    ]

    expect(
      collectLeafKeys(parsePartial('en', 'audio-mixer.json')!).some((k) => k.startsWith('audioMixer.dsp.')),
    ).toBe(true)
    expect(readLeaf(parsePartial('en', 'tracker.json'), 'tracker.settings.forwardBackwardThreshold')).toBe(
      'Drift limit',
    )
    expect(readLeaf(parsePartial('it', 'tracker.json'), 'tracker.settings.forwardBackwardThreshold')).toBe(
      'Limite deriva',
    )

    for (const lang of SUPPORTED_LANGUAGE_CODES) {
      const t = localeTranslator(lang)
      for (const key of requiredFeatureKeys) {
        const text = t(key, { defaultValue: '' })
        expect(typeof text === 'string' && text.trim().length > 0 && text !== key, `${lang} ${key}`).toBe(true)
      }
      expect(t('captions.cueCount', { count: 7 })).toContain('7')
      expect(t('interchange.warnings.heading', { count: 3 })).toContain('3')
      expect(t('layerStyles.toggle', { name: '<style>' })).toContain('<style>')
      expect(t('layerStyles.remove', { name: '<style>' })).toContain('<style>')
      expect(t('colorManagement.config.studio', { aces: '2.0', ocio: '2.5' })).toBe(
        'ACES 2.0 Studio (OCIO 2.5)',
      )
      expect(t('colorManagement.errors.apply', { message: 'unknown view' })).toContain('unknown view')
    }
  })
})

describe('i18n overrides', () => {
  afterEach(() => {
    applyI18nOverrides(undefined)
  })

  it('overrides nested keys on eager en without clobbering sibling keys, and restores base text on reset', async () => {
    await i18nReady
    const originalTitle = i18n.getResource('en', 'translation', 'editor.shadowSection.title') as string
    const originalIntro = i18n.getResource('en', 'translation', 'editor.shadowSection.intro') as string
    const originalReason = i18n.getResource(
      'en',
      'translation',
      'export.settings.smartCopyStatus.shadow-pieces',
    ) as string

    applyI18nOverrides({
      en: {
        editor: {
          shadowSection: {
            title: 'Custom Brand Shadow',
          },
        },
        export: {
          settings: {
            smartCopyStatus: {
              'shadow-pieces': 'Custom Copy Reason',
            },
          },
        },
      },
    })
    expect(i18n.getResource('en', 'translation', 'editor.shadowSection.title')).toBe('Custom Brand Shadow')
    expect(i18n.getResource('en', 'translation', 'editor.shadowSection.intro')).toBe(originalIntro)
    expect(i18n.getResource('en', 'translation', 'export.settings.smartCopyStatus.shadow-pieces')).toBe(
      'Custom Copy Reason',
    )

    applyI18nOverrides({
      en: {
        export: {
          settings: {
            smartCopyStatus: {
              'shadow-pieces': 'Updated Copy Reason',
            },
          },
        },
      },
    })
    expect(i18n.getResource('en', 'translation', 'editor.shadowSection.title')).toBe(originalTitle)
    expect(i18n.getResource('en', 'translation', 'export.settings.smartCopyStatus.shadow-pieces')).toBe(
      'Updated Copy Reason',
    )

    applyI18nOverrides(undefined)
    expect(i18n.getResource('en', 'translation', 'export.settings.smartCopyStatus.shadow-pieces')).toBe(
      originalReason,
    )
  })

  it('applies, replaces, and restores overrides on lazily loaded locales', async () => {
    await i18nReady
    applyI18nOverrides({
      it: {
        editor: {
          shadowSection: {
            title: 'Ombra Personalizzata',
          },
        },
      },
    })
    await loadLanguageResources('it')
    expect(i18n.getResource('it', 'translation', 'editor.shadowSection.title')).toBe('Ombra Personalizzata')
    expect(i18n.getResource('it', 'translation', 'editor.shadowSection.intro')).toBeTruthy()

    applyI18nOverrides({
      it: {
        editor: {
          shadowSection: {
            title: 'Ombra Aggiornata',
          },
        },
      },
    })
    expect(i18n.getResource('it', 'translation', 'editor.shadowSection.title')).toBe('Ombra Aggiornata')

    applyI18nOverrides(undefined)
    const restoredTitle = i18n.getResource('it', 'translation', 'editor.shadowSection.title') as string
    expect(restoredTitle).toBeTruthy()
    expect(restoredTitle).not.toBe('Ombra Aggiornata')
  })

  it('defines media.picker.descFiltered and noFilesFiltered for video, audio, and image across all locales', async () => {
    await i18nReady
    const langs = ['de', 'en', 'es', 'fr', 'it', 'ja', 'ko', 'pt-BR', 'tr', 'zh'] as const
    for (const lang of langs) {
      await loadLanguageResources(lang)
      for (const kind of ['video', 'audio', 'image'] as const) {
        const desc = i18n.getResource(lang, 'translation', `media.picker.descFiltered.${kind}`)
        const empty = i18n.getResource(lang, 'translation', `media.picker.noFilesFiltered.${kind}`)
        expect(typeof desc, `${lang}: media.picker.descFiltered.${kind}`).toBe('string')
        expect(String(desc).trim().length, `${lang}: media.picker.descFiltered.${kind}`).toBeGreaterThan(0)
        expect(typeof empty, `${lang}: media.picker.noFilesFiltered.${kind}`).toBe('string')
        expect(String(empty).trim().length, `${lang}: media.picker.noFilesFiltered.${kind}`).toBeGreaterThan(0)
      }
    }
  })
})
