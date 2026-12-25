import { useCallback, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { DraftNumberField, UnitColorField } from '@/shared/ui/property-controls'
import type { AnimatableProperty } from '@/types/keyframe'
import { Plus, Shuffle, Sparkles, Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Slider } from '@/components/ui/slider'
import {
  EMITTER_SHAPE_KINDS,
  MAX_CURVE_STOPS,
  MAX_PARTICLES_LIMIT,
  PARTICLE_BLEND_MODES,
  PARTICLE_PRESET_IDS,
  SPRITE_KINDS,
  addColorStop,
  addSizeStop,
  applyParticlePreset,
  buildColorRampCss,
  createShapeOfKind,
  normalizeParticleConfig,
  removeColorStop,
  removeSizeStop,
  updateColorStop,
  updateSizeStop,
  type EmitterShapeKind,
  type ParticleBlendMode,
  type ParticlePresetId,
  type ParticleSystemConfig,
  type SpriteKind,
  type Vec3,
} from './types'

export interface ParticleEmitterInspectorProps {
  readonly config: ParticleSystemConfig
  readonly onChange: (next: ParticleSystemConfig) => void
  readonly renderKeyframeToggle?: (property: AnimatableProperty, value: number) => ReactNode
  readonly colorKeyframeToggle?: ReactNode
  readonly disabled?: boolean
}

export function ParticleEmitterInspector({
  config,
  onChange,
  renderKeyframeToggle,
  colorKeyframeToggle,
  disabled = false,
}: ParticleEmitterInspectorProps) {
  const { t } = useTranslation()

  const commit = useCallback(
    (next: ParticleSystemConfig) => {
      onChange(normalizeParticleConfig(next))
    },
    [onChange],
  )

  const handlePreset = useCallback((preset: ParticlePresetId) => commit(applyParticlePreset(preset)), [commit])

  const handleShapeKind = useCallback(
    (kind: EmitterShapeKind) => commit({ ...config, emitterShape: createShapeOfKind(kind, config.emitterShape) }),
    [commit, config],
  )

  const handleGravityAxis = useCallback(
    (axis: 0 | 1 | 2, value: number) => {
      const nextGravity: [number, number, number] = [
        config.physics.gravity[0],
        config.physics.gravity[1],
        config.physics.gravity[2],
      ]
      nextGravity[axis] = value
      commit({
        ...config,
        physics: { ...config.physics, gravity: nextGravity },
      })
    },
    [commit, config],
  )

  const handleBoxAxis = useCallback(
    (axis: 0 | 1 | 2, value: number) => {
      if (config.emitterShape.kind !== 'box') return
      const nextSize: [number, number, number] = [
        config.emitterShape.size[0],
        config.emitterShape.size[1],
        config.emitterShape.size[2],
      ]
      nextSize[axis] = Math.max(0, value)
      commit({
        ...config,
        emitterShape: { kind: 'box', size: nextSize },
      })
    },
    [commit, config],
  )

  const handleRandomizeSeed = useCallback(() => {
    const nextSeed = ((config.seed * 1664525 + 1013904223) >>> 0) % 999_999
    commit({ ...config, seed: nextSeed })
  }, [commit, config])

  const handleSpriteKind = useCallback(
    (spriteKind: SpriteKind) => commit({ ...config, visual: { ...config.visual, spriteKind } }),
    [commit, config],
  )

  const handleBlendMode = useCallback(
    (blendMode: ParticleBlendMode) => commit({ ...config, visual: { ...config.visual, blendMode } }),
    [commit, config],
  )

  const updateOriginAxis = useCallback(
    (axis: 0 | 1 | 2, value: number) => {
      const nextOrigin: [number, number, number] = [
        config.emitterOrigin[0],
        config.emitterOrigin[1],
        config.emitterOrigin[2],
      ]
      nextOrigin[axis] = value
      commit({ ...config, emitterOrigin: nextOrigin as Vec3 })
    },
    [commit, config],
  )

  return (
    <div
      data-testid="particle-emitter-inspector"
      className="flex flex-col gap-3 p-3 text-xs text-foreground"
    >
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-1.5 font-medium">
          <Sparkles className="h-3.5 w-3.5 text-amber-400" />
          <span>{t('particles.title')}</span>
        </div>
        <span className="text-[10px] text-muted-foreground">
          {t('particles.maxCountBadge', { count: config.maxParticles })}
        </span>
      </div>

      {/* Presets */}
      <section className="flex flex-col gap-1.5" data-testid="particle-presets-section">
        <Label className="text-[11px] text-muted-foreground">{t('particles.presets.label')}</Label>
        <div className="grid grid-cols-4 gap-1">
          {PARTICLE_PRESET_IDS.map((preset) => (
            <Button
              key={preset}
              type="button"
              size="sm"
              variant="outline"
              disabled={disabled}
              data-testid={`particle-preset-${preset}`}
              onClick={() => handlePreset(preset)}
              className="h-7 px-2 text-[11px]"
            >
              {t(`particles.presets.${preset}`)}
            </Button>
          ))}
        </div>
      </section>

      {/* Emitter Shape & Bounds */}
      <section className="flex flex-col gap-2" data-testid="particle-emitter-section">
        <Label className="text-[11px] text-muted-foreground">{t('particles.emitter.shape')}</Label>
        <div className="grid grid-cols-4 gap-1">
          {EMITTER_SHAPE_KINDS.map((kind) => (
            <Button
              key={kind}
              type="button"
              size="sm"
              variant={config.emitterShape.kind === kind ? 'default' : 'outline'}
              disabled={disabled}
              data-testid={`particle-shape-${kind}`}
              onClick={() => handleShapeKind(kind)}
              className="h-7 px-2 text-[11px]"
            >
              {t(`particles.emitter.shapes.${kind}`)}
            </Button>
          ))}
        </div>

        {config.emitterShape.kind === 'box' && (
          <div className="grid grid-cols-3 gap-1.5" data-testid="particle-box-dimensions">
            {(['X', 'Y', 'Z'] as const).map((axis, idx) => (
              <label key={axis} className="flex flex-col gap-0.5">
                <span className="text-[10px] text-muted-foreground">
                  {t('particles.emitter.boxSize', { axis })}
                </span>
                <DraftNumberField
                  min={0}
                  step={10}
                  disabled={disabled}
                  data-testid={`particle-box-size-${axis.toLowerCase()}`}
                  value={config.emitterShape.kind === 'box' ? config.emitterShape.size[idx]! : 0}
                  onCommit={(v) => handleBoxAxis(idx as 0 | 1 | 2, v)}
                  className="h-7 rounded border border-border bg-background px-2 text-[11px]"
                />
              </label>
            ))}
          </div>
        )}

        {config.emitterShape.kind === 'sphere' && (
          <div className="flex flex-col gap-1" data-testid="particle-sphere-radius-row">
            <div className="flex justify-between">
              <Label className="text-[11px]">{t('particles.emitter.sphereRadius')}</Label>
              <span className="tabular-nums text-muted-foreground">
                {config.emitterShape.radius.toFixed(0)}
              </span>
            </div>
            <Slider
              data-testid="particle-sphere-radius-slider"
              disabled={disabled}
              min={1}
              max={1000}
              step={1}
              value={[config.emitterShape.radius]}
              onValueChange={([radius]) =>
                commit({ ...config, emitterShape: { kind: 'sphere', radius: radius ?? 1 } })
              }
            />
          </div>
        )}

        {config.emitterShape.kind === 'layer' && (
          <div className="grid grid-cols-2 gap-1.5" data-testid="particle-layer-dimensions">
            <label className="flex flex-col gap-0.5">
              <span className="text-[10px] text-muted-foreground">
                {t('particles.emitter.layerWidth')}
              </span>
              <DraftNumberField
                min={0}
                step={5}
                disabled={disabled}
                data-testid="particle-layer-width"
                value={config.emitterShape.width}
                onCommit={(v) =>
                  commit({
                    ...config,
                    emitterShape: {
                      kind: 'layer',
                      width: v,
                      height: config.emitterShape.kind === 'layer' ? config.emitterShape.height : 90,
                    },
                  })
                }
                className="h-7 rounded border border-border bg-background px-2 text-[11px]"
              />
            </label>
            <label className="flex flex-col gap-0.5">
              <span className="text-[10px] text-muted-foreground">
                {t('particles.emitter.layerHeight')}
              </span>
              <DraftNumberField
                min={0}
                step={5}
                disabled={disabled}
                data-testid="particle-layer-height"
                value={config.emitterShape.height}
                onCommit={(v) =>
                  commit({
                    ...config,
                    emitterShape: {
                      kind: 'layer',
                      width: config.emitterShape.kind === 'layer' ? config.emitterShape.width : 90,
                      height: v,
                    },
                  })
                }
                className="h-7 rounded border border-border bg-background px-2 text-[11px]"
              />
            </label>
          </div>
        )}

        {/* Origin XYZ */}
        <div className="grid grid-cols-3 gap-1.5">
          {(['X', 'Y', 'Z'] as const).map((axis, idx) => (
            <label key={axis} className="flex flex-col gap-0.5">
              <span className="text-[10px] text-muted-foreground">
                {t('particles.emitter.originAxis', { axis })}
              </span>
              <DraftNumberField
                step={5}
                disabled={disabled}
                data-testid={`particle-origin-${axis.toLowerCase()}`}
                value={config.emitterOrigin[idx]!}
                onCommit={(v) => updateOriginAxis(idx as 0 | 1 | 2, v)}
                className="h-7 rounded border border-border bg-background px-2 text-[11px]"
              />
            </label>
          ))}
        </div>

        {/* Birth Rate, Lifetime, Max Particles, Seed */}
        <div className="flex flex-col gap-1">
          <div className="flex items-center justify-between gap-1">
            <Label className="text-[11px]">{t('particles.emitter.birthRate')}</Label>
            <div className="flex items-center gap-1">
              <span className="tabular-nums text-muted-foreground">{config.birthRate.toFixed(0)}/s</span>
              {renderKeyframeToggle?.('particleBirthRate', config.birthRate)}
            </div>
          </div>
          <Slider
            data-testid="particle-birth-rate-slider"
            disabled={disabled}
            min={0}
            max={25_000}
            step={50}
            value={[config.birthRate]}
            onValueChange={([birthRate]) => commit({ ...config, birthRate: birthRate ?? 0 })}
          />
        </div>

        <div className="flex flex-col gap-1">
          <div className="flex items-center justify-between gap-1">
            <Label className="text-[11px]">{t('particles.emitter.lifetime')}</Label>
            <div className="flex items-center gap-1">
              <span className="tabular-nums text-muted-foreground">{config.lifetimeSec.toFixed(2)}s</span>
              {renderKeyframeToggle?.('particleLongevity', config.lifetimeSec)}
            </div>
          </div>
          <Slider
            data-testid="particle-lifetime-slider"
            disabled={disabled}
            min={0.1}
            max={10}
            step={0.05}
            value={[config.lifetimeSec]}
            onValueChange={([lifetimeSec]) => commit({ ...config, lifetimeSec: lifetimeSec ?? 1 })}
          />
        </div>

        <div className="grid grid-cols-2 gap-2">
          <label className="flex flex-col gap-0.5">
            <span className="text-[10px] text-muted-foreground">
              {t('particles.emitter.maxParticles')}
            </span>
            <DraftNumberField
              min={0}
              max={MAX_PARTICLES_LIMIT}
              step={500}
              disabled={disabled}
              data-testid="particle-max-count-input"
              value={config.maxParticles}
              onCommit={(v) => commit({ ...config, maxParticles: v })}
              className="h-7 rounded border border-border bg-background px-2 text-[11px]"
            />
          </label>
          <div className="flex flex-col gap-0.5">
            <div className="flex items-center justify-between">
              <span className="text-[10px] text-muted-foreground">{t('particles.emitter.seed')}</span>
              {renderKeyframeToggle?.('particleSeed', config.seed)}
            </div>
            <div className="flex gap-1">
              <DraftNumberField
                min={0}
                disabled={disabled}
                data-testid="particle-seed-input"
                value={config.seed}
                onCommit={(v) => commit({ ...config, seed: v })}
                className="h-7 w-full rounded border border-border bg-background px-2 text-[11px]"
              />
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={disabled}
                data-testid="particle-seed-randomize"
                aria-label={t('particles.emitter.randomizeSeed')}
                onClick={handleRandomizeSeed}
                className="h-7 w-7 shrink-0 p-0"
              >
                <Shuffle className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
        </div>

        <div className="grid grid-cols-2 gap-3">
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between gap-1">
              <Label className="text-[11px]">{t('particles.emitter.initialSpeed')}</Label>
              <div className="flex items-center gap-1">
                <span className="tabular-nums text-muted-foreground">{config.initialSpeed.toFixed(0)}</span>
                {renderKeyframeToggle?.('particleVelocity', config.initialSpeed)}
              </div>
            </div>
            <Slider
              data-testid="particle-initial-speed-slider"
              disabled={disabled}
              min={0}
              max={1500}
              step={10}
              value={[config.initialSpeed]}
              onValueChange={([initialSpeed]) =>
                commit({ ...config, initialSpeed: initialSpeed ?? 0 })
              }
            />
          </div>
          <div className="flex flex-col gap-1">
            <div className="flex justify-between">
              <Label className="text-[11px]">{t('particles.emitter.spreadDeg')}</Label>
              <span className="tabular-nums text-muted-foreground">
                {config.emitterSpreadDeg.toFixed(0)}°
              </span>
            </div>
            <Slider
              data-testid="particle-spread-slider"
              disabled={disabled}
              min={0}
              max={180}
              step={1}
              value={[config.emitterSpreadDeg]}
              onValueChange={([emitterSpreadDeg]) =>
                commit({ ...config, emitterSpreadDeg: emitterSpreadDeg ?? 0 })
              }
            />
          </div>
        </div>
      </section>

      {/* Physics: Gravity, Drag, Curl-Noise Turbulence */}
      <section className="flex flex-col gap-2" data-testid="particle-physics-section">
        <Label className="text-[11px] font-medium text-muted-foreground">
          {t('particles.physics.title')}
        </Label>
        <div className="grid grid-cols-3 gap-1.5">
          {(['X', 'Y', 'Z'] as const).map((axis, idx) => (
            <div key={axis} className="flex flex-col gap-0.5">
              <div className="flex items-center justify-between">
                <span className="text-[10px] text-muted-foreground">{t('particles.physics.gravityAxis', { axis })}</span>
                {idx === 1 && renderKeyframeToggle?.('particleGravity', config.physics.gravity[1]!)}
              </div>
              <DraftNumberField
                step={10}
                disabled={disabled}
                data-testid={`particle-gravity-${axis.toLowerCase()}`}
                value={config.physics.gravity[idx]!}
                onCommit={(v) => handleGravityAxis(idx as 0 | 1 | 2, v)}
                className="h-7 rounded border border-border bg-background px-2 text-[11px]"
              />
            </div>
          ))}
        </div>

        <div className="flex flex-col gap-1">
          <div className="flex justify-between">
            <Label className="text-[11px]">{t('particles.physics.drag')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {config.physics.drag.toFixed(2)}
            </span>
          </div>
          <Slider
            data-testid="particle-drag-slider"
            disabled={disabled}
            min={0}
            max={5}
            step={0.05}
            value={[config.physics.drag]}
            onValueChange={([drag]) =>
              commit({ ...config, physics: { ...config.physics, drag: drag ?? 0 } })
            }
          />
        </div>

        <div className="flex flex-col gap-1">
          <div className="flex justify-between">
            <Label className="text-[11px]">{t('particles.physics.turbulenceStrength')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {config.physics.turbulenceStrength.toFixed(0)}
            </span>
          </div>
          <Slider
            data-testid="particle-turbulence-strength-slider"
            disabled={disabled}
            min={0}
            max={600}
            step={5}
            value={[config.physics.turbulenceStrength]}
            onValueChange={([turbulenceStrength]) =>
              commit({
                ...config,
                physics: { ...config.physics, turbulenceStrength: turbulenceStrength ?? 0 },
              })
            }
          />
        </div>

        <div className="grid grid-cols-2 gap-2">
          <div className="flex flex-col gap-1">
            <div className="flex justify-between">
              <Label className="text-[11px]">{t('particles.physics.turbulenceScale')}</Label>
              <span className="tabular-nums text-muted-foreground">
                {config.physics.turbulenceScale.toFixed(3)}
              </span>
            </div>
            <Slider
              data-testid="particle-turbulence-scale-slider"
              disabled={disabled}
              min={0.001}
              max={0.05}
              step={0.001}
              value={[config.physics.turbulenceScale]}
              onValueChange={([turbulenceScale]) =>
                commit({
                  ...config,
                  physics: { ...config.physics, turbulenceScale: turbulenceScale ?? 0.005 },
                })
              }
            />
          </div>
          <div className="flex flex-col gap-1">
            <div className="flex justify-between">
              <Label className="text-[11px]">{t('particles.physics.turbulenceSpeed')}</Label>
              <span className="tabular-nums text-muted-foreground">
                {config.physics.turbulenceSpeed.toFixed(2)}
              </span>
            </div>
            <Slider
              data-testid="particle-turbulence-speed-slider"
              disabled={disabled}
              min={0}
              max={5}
              step={0.05}
              value={[config.physics.turbulenceSpeed]}
              onValueChange={([turbulenceSpeed]) =>
                commit({
                  ...config,
                  physics: { ...config.physics, turbulenceSpeed: turbulenceSpeed ?? 0 },
                })
              }
            />
          </div>
        </div>
      </section>

      {/* Visual: Sprite, Blend Mode, Motion Blur Stretch */}
      <section className="flex flex-col gap-2" data-testid="particle-visual-section">
        <Label className="text-[11px] font-medium text-muted-foreground">
          {t('particles.visual.title')}
        </Label>
        <div className="grid grid-cols-5 gap-1">
          {SPRITE_KINDS.map((kind) => (
            <Button
              key={kind}
              type="button"
              size="sm"
              variant={config.visual.spriteKind === kind ? 'default' : 'outline'}
              disabled={disabled}
              data-testid={`particle-sprite-${kind}`}
              onClick={() => handleSpriteKind(kind)}
              className="h-7 px-1 text-[10px]"
            >
              {t(`particles.visual.sprites.${kind}`)}
            </Button>
          ))}
        </div>

        <div className="grid grid-cols-2 gap-1">
          {PARTICLE_BLEND_MODES.map((mode) => (
            <Button
              key={mode}
              type="button"
              size="sm"
              variant={config.visual.blendMode === mode ? 'default' : 'outline'}
              disabled={disabled}
              data-testid={`particle-blend-${mode}`}
              onClick={() => handleBlendMode(mode)}
              className="h-7 text-[11px]"
            >
              {t(`particles.visual.blendModes.${mode}`)}
            </Button>
          ))}
        </div>

        <div className="flex flex-col gap-1">
          <div className="flex justify-between">
            <Label className="text-[11px]">{t('particles.visual.motionBlurStretch')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {config.visual.motionBlurStretch.toFixed(2)}
            </span>
          </div>
          <Slider
            data-testid="particle-motion-blur-slider"
            disabled={disabled}
            min={0}
            max={3}
            step={0.05}
            value={[config.visual.motionBlurStretch]}
            onValueChange={([motionBlurStretch]) =>
              commit({
                ...config,
                visual: { ...config.visual, motionBlurStretch: motionBlurStretch ?? 0 },
              })
            }
          />
        </div>
      </section>

      {/* Size Over Life Ramp */}
      <section className="flex flex-col gap-1.5" data-testid="particle-size-ramp-section">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1">
            <Label className="text-[11px] text-muted-foreground">{t('particles.visual.sizeOverLife')}</Label>
            {renderKeyframeToggle?.(
              'particleSize',
              config.visual.sizeOverLife.reduce((m, [, s]) => Math.max(m, s), 0) || 8,
            )}
          </div>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={disabled || config.visual.sizeOverLife.length >= MAX_CURVE_STOPS}
            data-testid="particle-add-size-stop"
            onClick={() =>
              commit({
                ...config,
                visual: {
                  ...config.visual,
                  sizeOverLife: addSizeStop(config.visual.sizeOverLife, 0.5, 10),
                },
              })
            }
            className="h-6 px-1.5 text-[10px]"
          >
            <Plus className="mr-0.5 h-3 w-3" />
            {t('particles.visual.addStop')}
          </Button>
        </div>
        <div className="flex flex-col gap-1">
          {config.visual.sizeOverLife.map(([stopT, size], index) => (
            <div
              key={`${index}-${stopT}`}
              data-testid={`particle-size-stop-${index}`}
              className="flex items-center gap-1.5"
            >
              <DraftNumberField
                min={0}
                max={1}
                step={0.05}
                disabled={disabled}
                value={stopT}
                onCommit={(v) =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      sizeOverLife: updateSizeStop(
                        config.visual.sizeOverLife,
                        index,
                        v,
                        size,
                      ),
                    },
                  })
                }
                className="h-6 w-16 rounded border border-border bg-background px-1.5 text-[11px]"
              />
              <DraftNumberField
                min={0}
                max={500}
                step={1}
                disabled={disabled}
                value={size}
                onCommit={(v) =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      sizeOverLife: updateSizeStop(
                        config.visual.sizeOverLife,
                        index,
                        stopT,
                        v,
                      ),
                    },
                  })
                }
                className="h-6 w-20 rounded border border-border bg-background px-1.5 text-[11px]"
              />
              <Button
                type="button"
                size="sm"
                variant="ghost"
                disabled={disabled || config.visual.sizeOverLife.length <= 1}
                aria-label={t('particles.visual.removeStop')}
                onClick={() =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      sizeOverLife: removeSizeStop(config.visual.sizeOverLife, index),
                    },
                  })
                }
                className="h-6 w-6 p-0"
              >
                <Trash2 className="h-3 w-3" />
              </Button>
            </div>
          ))}
        </div>
      </section>

      {/* Color Over Life Ramp */}
      <section className="flex flex-col gap-1.5" data-testid="particle-color-ramp-section">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1">
            <Label className="text-[11px] text-muted-foreground">
              {t('particles.visual.colorOverLife')}
            </Label>
            {colorKeyframeToggle}
          </div>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={disabled || config.visual.colorOverLife.length >= MAX_CURVE_STOPS}
            data-testid="particle-add-color-stop"
            onClick={() =>
              commit({
                ...config,
                visual: {
                  ...config.visual,
                  colorOverLife: addColorStop(config.visual.colorOverLife, 0.5, [1, 0.8, 0.3, 0.8]),
                },
              })
            }
            className="h-6 px-1.5 text-[10px]"
          >
            <Plus className="mr-0.5 h-3 w-3" />
            {t('particles.visual.addStop')}
          </Button>
        </div>
        <div
          data-testid="particle-color-ramp-preview"
          className="h-3 w-full rounded border border-border"
          style={{ background: buildColorRampCss(config.visual.colorOverLife) }}
        />
        <div className="flex flex-col gap-1">
          {config.visual.colorOverLife.map(([stopT, rgba], index) => (
            <div
              key={`${index}-${stopT}`}
              data-testid={`particle-color-stop-${index}`}
              className="flex items-center gap-1.5"
            >
              <DraftNumberField
                min={0}
                max={1}
                step={0.05}
                disabled={disabled}
                value={stopT}
                onCommit={(v) =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      colorOverLife: updateColorStop(
                        config.visual.colorOverLife,
                        index,
                        v,
                        rgba,
                      ),
                    },
                  })
                }
                className="h-6 w-16 rounded border border-border bg-background px-1.5 text-[11px]"
              />
              <UnitColorField
                disabled={disabled}
                color={rgba}
                onChange={(rgb) =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      colorOverLife: updateColorStop(config.visual.colorOverLife, index, stopT, [
                        ...rgb,
                        rgba[3],
                      ]),
                    },
                  })
                }
              />
              <DraftNumberField
                min={0}
                max={1}
                step={0.05}
                disabled={disabled}
                value={Number(rgba[3].toFixed(2))}
                onCommit={(v) =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      colorOverLife: updateColorStop(config.visual.colorOverLife, index, stopT, [
                        rgba[0],
                        rgba[1],
                        rgba[2],
                        v,
                      ]),
                    },
                  })
                }
                className="h-6 w-14 rounded border border-border bg-background px-1.5 text-[11px]"
              />
              <Button
                type="button"
                size="sm"
                variant="ghost"
                disabled={disabled || config.visual.colorOverLife.length <= 1}
                aria-label={t('particles.visual.removeStop')}
                onClick={() =>
                  commit({
                    ...config,
                    visual: {
                      ...config.visual,
                      colorOverLife: removeColorStop(config.visual.colorOverLife, index),
                    },
                  })
                }
                className="h-6 w-6 p-0"
              >
                <Trash2 className="h-3 w-3" />
              </Button>
            </div>
          ))}
        </div>
      </section>
    </div>
  )
}
