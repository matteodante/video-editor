import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ParticlesSection } from '../properties-sidebar/clip-panel/particles-section'
import { getAnimatablePropertiesForItem } from '@/features/keyframes/utils/animatable-properties'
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
})
