import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import {
  ParticlesSection,
  baseParticleColorOf,
  commitParticleEditBundle,
  evaluateParticleConfigAtFrame,
  reconcileAnimatedParticleConfigEdit,
  reconcileParticleSizeStops,
} from '../properties-sidebar/clip-panel/particles-section'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import { getAnimatablePropertiesForItem } from '@/features/keyframes/utils/animatable-properties'
import type { AnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { ParticleEmitterInspector } from './particle-emitter-inspector'
import { ParticleEmitterOverlay } from './particle-emitter-overlay'
import {
  DEFAULT_PARTICLE_SYSTEM_CONFIG,
  MAX_PARTICLES_LIMIT,
  PARTICLE_PRESETS,
  PARTICLE_PRESET_IDS,
  addColorStop,
  addSizeStop,
  applyParticlePreset,
  buildColorRampCss,
  normalizeParticleConfig,
  projectEmitterPoint,
  removeColorStop,
  removeSizeStop,
} from './types'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string, options?: Record<string, unknown>) =>
    options ? `${key} ${JSON.stringify(options)}` : key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

describe('ParticleEmitterInspector', () => {
  it('renders presets, emitter controls, physics, ramps, sprite and blend selectors', () => {
    const html = renderToStaticMarkup(
      <ParticleEmitterInspector config={DEFAULT_PARTICLE_SYSTEM_CONFIG} onChange={() => {}} />,
    )
    expect(html).toContain('data-testid="particle-emitter-inspector"')
    for (const preset of PARTICLE_PRESET_IDS) {
      expect(html).toContain(`data-testid="particle-preset-${preset}"`)
    }
    expect(html).toContain('data-testid="particle-shape-point"')
    expect(html).toContain('data-testid="particle-shape-box"')
    expect(html).toContain('data-testid="particle-shape-sphere"')
    expect(html).toContain('data-testid="particle-shape-layer"')
    expect(html).toContain('data-testid="particle-birth-rate-slider"')
    expect(html).toContain('data-testid="particle-lifetime-slider"')
    expect(html).toContain('data-testid="particle-seed-input"')
    expect(html).toContain('data-testid="particle-drag-slider"')
    expect(html).toContain('data-testid="particle-turbulence-strength-slider"')
    expect(html).toContain('data-testid="particle-motion-blur-slider"')
    expect(html).toContain('data-testid="particle-sprite-spark"')
    expect(html).toContain('data-testid="particle-blend-additive"')
    expect(html).toContain('data-testid="particle-color-ramp-preview"')
  })

  it('shows shape-specific bounds controls for Box, Sphere, and Layer presets', () => {
    const snowHtml = renderToStaticMarkup(
      <ParticleEmitterInspector config={PARTICLE_PRESETS.snow} onChange={() => {}} />,
    )
    expect(snowHtml).toContain('data-testid="particle-box-dimensions"')

    const dustHtml = renderToStaticMarkup(
      <ParticleEmitterInspector config={PARTICLE_PRESETS.dust} onChange={() => {}} />,
    )
    expect(dustHtml).toContain('data-testid="particle-sphere-radius-row"')
    const controls = [...dustHtml.matchAll(/data-testid="(particle-[^"]+)-slider"/g)]
    expect(controls).toHaveLength(10)
    for (const [, id] of controls) {
      expect(dustHtml).toContain(`data-testid="${id}-value"`)
    }

    const smokeHtml = renderToStaticMarkup(
      <ParticleEmitterInspector config={PARTICLE_PRESETS.smoke} onChange={() => {}} />,
    )
    expect(smokeHtml).toContain('data-testid="particle-layer-dimensions"')
  })

  it('renders keyframe diamonds in ParticlesSection and exposes particle lanes in animatable properties', () => {
    const item = {
      id: 'p-item',
      type: 'shape',
      shapeType: 'rectangle',
      fillColor: '#ffffff',
      trackId: 't0',
      from: 0,
      durationInFrames: 90,
      label: 'Particles',
      metadata: { particleSystem: DEFAULT_PARTICLE_SYSTEM_CONFIG },
    } as unknown as TimelineItem

    const props = getAnimatablePropertiesForItem(item)
    expect(props).toContain('particleBirthRate')
    expect(props).toContain('particleLongevity')
    expect(props).toContain('particleVelocity')
    expect(props).toContain('particleGravity')
    expect(props).toContain('particleSize')
    expect(props).toContain('particleSeed')

    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ParticlesSection items={[item]} />
      </TooltipProvider>,
    )
    expect(html).toContain('data-keyframe-property="particleBirthRate"')
    expect(html).toContain('data-keyframe-property="particleLongevity"')
    expect(html).toContain('data-keyframe-property="particleVelocity"')
    expect(html).toContain('data-keyframe-property="particleGravity"')
    expect(html).toContain('data-keyframe-property="particleSize"')
    expect(html).toContain('data-keyframe-property="particleSeed"')
    expect(html).toContain('data-keyframe-property="particleColor"')
  })

  it('does not clobber base sizeOverLife when particleSize is unkeyed or animated', () => {
    const base = {
      ...DEFAULT_PARTICLE_SYSTEM_CONFIG,
      visual: {
        ...DEFAULT_PARTICLE_SYSTEM_CONFIG.visual,
        sizeOverLife: [
          [0, 10],
          [1, 5],
        ] as Array<[number, number]>,
      },
    }
    const stubEvaluated = {
      world: { x: 0, y: 0, width: 100, height: 100, anchorX: 50, anchorY: 50, rotation: 0, flipHorizontal: false, flipVertical: false, opacity: 1, cornerRadius: 0 },
      local: { x: 0, y: 0, width: 100, height: 100, anchorX: 50, anchorY: 50, rotation: 0, flipHorizontal: false, flipVertical: false, opacity: 1, cornerRadius: 0 },
      properties: { particleSize: 30, particleColor: [0, 0.5, 1, 0.75] },
    }

    // Without a particleSize lane, evaluated.properties.particleSize must NOT rescale base sizeOverLife!
    const unkeyed = evaluateParticleConfigAtFrame(base, 0, 10, stubEvaluated, undefined)
    expect(unkeyed.visual.sizeOverLife).toEqual([
      [0, 10],
      [1, 5],
    ])

    // With an animated particleSize lane, shown stops scale 3x (10->30, 5->15), and editing a non-peak
    // stop in shown space (15 -> 24) inversely rescales back into base space (10, 8) without clobbering peak 10!
    const keyedKfs = {
      itemId: 'p-item',
      properties: [
        { property: 'particleSize' as AnimatableProperty, keyframes: [{ id: 'k1', frame: 0, value: 30, easing: 'linear' as const }] },
        { property: 'particleColor' as unknown as AnimatableProperty, keyframes: [{ id: 'k2', frame: 0, value: 0, easing: 'linear' as const }] },
      ],
    }
    const shown = evaluateParticleConfigAtFrame(base, 0, 10, stubEvaluated, keyedKfs)
    expect(shown.visual.sizeOverLife).toEqual([
      [0, 30],
      [1, 15],
    ])
    // Evaluated particleColor tints RGB of the dominant stop while preserving curve alpha (1.0).
    expect(shown.visual.colorOverLife[0]?.[1]).toEqual([0, 0.5, 1, 1])

    const reconciledUnchanged = reconcileParticleSizeStops(
      base.visual.sizeOverLife,
      shown.visual.sizeOverLife,
      shown.visual.sizeOverLife,
      true,
    )
    expect(reconciledUnchanged).toEqual([
      [0, 10],
      [1, 5],
    ])

    const reconciledEdited = reconcileParticleSizeStops(
      base.visual.sizeOverLife,
      shown.visual.sizeOverLife,
      [
        [0, 30],
        [1, 24],
      ],
      true,
    )
    expect(reconciledEdited).toEqual([
      [0, 10],
      [1, 8],
    ])

    // When particleSize evaluates to 0, reconcileParticleSizeStops preserves baseStops without falling back to 8.
    expect(
      reconcileParticleSizeStops(base.visual.sizeOverLife, [[0, 0], [1, 0]], [[0, 0], [1, 4]], true, 0),
    ).toEqual(base.visual.sizeOverLife)
  })

  it('seeds particleColor with alpha 1.0 on fade-in Snow/Smoke presets and bundles preset+color into one undo transaction', () => {
    for (const preset of [PARTICLE_PRESETS.snow, PARTICLE_PRESETS.dust, PARTICLE_PRESETS.smoke]) {
      expect(preset.visual.colorOverLife[0]?.[1][3]).toBe(0)
      const seed = baseParticleColorOf(preset)
      expect(seed[3]).toBe(1)
    }

    const runInTransactionSpy = vi
      .spyOn(useSessionStore.getState(), 'runInTransaction')
      .mockImplementation((_label, _cmd, fn) => {
        fn()
      })
    const submitSpy = vi
      .spyOn(useSessionStore.getState(), 'submitTypedCommand')
      .mockImplementation(() => {})
    const writeStored = vi.fn()

    commitParticleEditBundle(
      'p-item',
      [],
      {
        op: 'setKeyframe',
        item_id: 'p-item',
        property: 'particleColor',
        frame: 10,
        value: '#ffffffFF',
        easing: 'linear',
      },
      writeStored,
    )
    expect(runInTransactionSpy).toHaveBeenCalledTimes(1)
    expect(submitSpy).toHaveBeenCalledTimes(1)
    expect(writeStored).toHaveBeenCalledTimes(1)
    runInTransactionSpy.mockRestore()
    submitSpy.mockRestore()
  })
})

describe('ParticleEmitterOverlay', () => {
  it('renders 3D viewport gizmo handles for Point, Box, Sphere, and Layer emitters', () => {
    for (const [preset, expectedBoundsId] of [
      ['sparks', 'particle-overlay-bounds-point'],
      ['snow', 'particle-overlay-bounds-box'],
      ['dust', 'particle-overlay-bounds-sphere'],
      ['smoke', 'particle-overlay-bounds-layer'],
    ] as const) {
      const html = renderToStaticMarkup(
        <ParticleEmitterOverlay
          viewportSize={[960, 540]}
          canvasSize={[1920, 1080]}
          config={PARTICLE_PRESETS[preset]}
          onChange={() => {}}
        />,
      )
      expect(html).toContain('data-testid="particle-emitter-overlay"')
      expect(html).toContain('data-testid="particle-overlay-origin"')
      expect(html).toContain('data-testid="particle-overlay-direction-handle"')
      expect(html).toContain(`data-testid="${expectedBoundsId}"`)
      if (preset !== 'sparks') {
        expect(html).toContain('data-testid="particle-overlay-bounds-handle"')
      }
    }
  })

  it('projects world origin to viewport center under default 3D camera', () => {
    const projected = projectEmitterPoint([0, 0, 0], [800, 450], [1920, 1080])
    expect(projected).not.toBeNull()
    expect(projected?.[0]).toBeCloseTo(400, 3)
    expect(projected?.[1]).toBeCloseTo(225, 3)
  })
})

describe('particle config normalization & curve helpers', () => {
  it('clamps out-of-range values and keeps stops sorted', () => {
    const norm = normalizeParticleConfig({
      ...applyParticlePreset('sparks'),
      maxParticles: 500_000,
      lifetimeSec: -2,
      emitterSpreadDeg: 360,
      visual: {
        ...PARTICLE_PRESETS.sparks.visual,
        sizeOverLife: [
          [0.9, 2],
          [0.1, 10],
        ],
        motionBlurStretch: 50,
      },
    })
    expect(norm.maxParticles).toBe(MAX_PARTICLES_LIMIT)
    expect(norm.lifetimeSec).toBeGreaterThanOrEqual(0.05)
    expect(norm.emitterSpreadDeg).toBe(180)
    expect(norm.visual.motionBlurStretch).toBe(10)
    expect(norm.visual.sizeOverLife[0]?.[0]).toBe(0.1)
    expect(norm.visual.sizeOverLife[1]?.[0]).toBe(0.9)
  })

  it('supports adding/removing stops and hex/rgba round-trip', () => {
    const sizes = addSizeStop([[0, 4]], 0.5, 12)
    expect(sizes).toHaveLength(2)
    expect(removeSizeStop(sizes, 0)).toHaveLength(1)
    // Never removes the last remaining stop.
    expect(removeSizeStop([[0, 4]], 0)).toHaveLength(1)

    const colors = addColorStop([[0, [1, 0, 0, 1]]], 1, [0, 0, 1, 0])
    expect(colors).toHaveLength(2)
    expect(buildColorRampCss(colors)).toContain('linear-gradient')
    expect(removeColorStop(colors, 1)).toHaveLength(1)
  })

  it('preserves base values of animated scalar particle fields when editing an unrelated field', () => {
    const primary = {
      id: 'layer-p1',
      type: 'shape',
      trackId: 't1',
      from: 0,
      durationInFrames: 120,
      label: 'Particles',
    } as unknown as TimelineItem
    const baseConfig = {
      ...DEFAULT_PARTICLE_SYSTEM_CONFIG,
      birthRate: 20,
      lifetimeSec: 1.5,
      initialSpeed: 100,
    }
    // Frame-evaluated values differ from stored base values because birthRate is keyframed.
    const shownConfig = {
      ...baseConfig,
      birthRate: 250,
    }
    // User edits an unrelated field (emitterSpreadDeg) starting from shownConfig.
    const next = {
      ...shownConfig,
      emitterSpreadDeg: 45,
    }
    const { storedNext, keyOps } = reconcileAnimatedParticleConfigEdit({
      primary,
      kfs: {
        itemId: 'layer-p1',
        properties: [
          {
            property: 'particleBirthRate',
            keyframes: [{ id: 'k1', frame: 0, value: 250, easing: 'linear' }],
          },
        ],
      },
      baseConfig,
      shownConfig,
      next,
      frame: 10,
    })

    expect(keyOps).toEqual([])
    expect(storedNext.birthRate).toBe(20)
    expect(storedNext.emitterSpreadDeg).toBe(45)
  })
})
