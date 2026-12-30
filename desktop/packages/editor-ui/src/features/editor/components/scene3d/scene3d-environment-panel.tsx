import { useEffect, useMemo, useState } from 'react'
import { sceneNumber } from './scene-number'
import { useTranslation } from 'react-i18next'
import { DraftNumberField, UnitColorField } from '@/shared/ui/property-controls'
import {
  FOG3D_MODES,
  SKY3D_KINDS,
  MAX_SKY_ROTATION_DEG,
  clampSkyRotation,
  applySkyKindSelection,
  clearSkyImageState,
  createDefaultFog3D,
  createDefaultMotionBlur3D,
  createDefaultSky3D,
  type Fog3DMode,
  type Fog3DState,
  type MotionBlur3DState,
  type Scene3DEnvironmentState,
  type Sky3DImageOption,
  type Sky3DKind,
  type Sky3DState,
} from './types'
import { useLastSetting } from './use-last-setting'

/** Where the fog is full. The exponential fog of an agent can have a density in place of the end. */
function shownFogEnd({ mode, start, end, density }: Fog3DState): number {
  return mode === 'exponential' && density ? start + 3 / density : end
}

export interface Scene3DEnvironmentPanelProps {
  /** The composition the settings belong to. */
  scope: string
  environment: Scene3DEnvironmentState
  onChange: (next: Scene3DEnvironmentState, preview?: boolean) => void
  availableImages?: readonly Sky3DImageOption[]
}

export function Scene3DEnvironmentPanel({
  scope,
  environment,
  onChange,
  availableImages = [],
}: Scene3DEnvironmentPanelProps) {
  const { t } = useTranslation()
  const [awaitingImagePick, setAwaitingImagePick] = useState(false)
  const lastSky = useLastSetting('sky', environment.sky, scope, createDefaultSky3D)
  const lastFog = useLastSetting('fog', environment.fog, scope, createDefaultFog3D)
  const lastMotionBlur = useLastSetting('motionBlur', environment.motionBlur, scope, createDefaultMotionBlur3D)

  useEffect(() => {
    if (!environment.sky || environment.sky.kind === 'image') {
      setAwaitingImagePick(false)
    }
  }, [environment.sky])

  const imageOptions = useMemo(() => {
    const activeId = environment.sky?.mediaId ?? ''
    if (!activeId || availableImages.some((img) => img.id === activeId)) {
      return availableImages
    }
    return [...availableImages, { id: activeId, label: activeId }]
  }, [availableImages, environment.sky?.mediaId])

  const patchSky = (partial: Partial<Sky3DState>, preview?: boolean) => {
    const base = environment.sky ?? createDefaultSky3D()
    onChange({ ...environment, sky: { ...base, ...partial } }, preview)
  }

  const handleSkyKindChange = (nextKind: Sky3DKind) => {
    const base = environment.sky ?? createDefaultSky3D()
    const { nextSky, awaitingImage } = applySkyKindSelection(base, nextKind, imageOptions)
    setAwaitingImagePick(awaitingImage)
    if (nextSky) {
      onChange({ ...environment, sky: nextSky })
    }
  }

  const handleClearSkyImage = () => {
    setAwaitingImagePick(false)
    const base = environment.sky ?? createDefaultSky3D()
    onChange({ ...environment, sky: clearSkyImageState(base) })
  }

  const showImageSkyControls =
    environment.sky !== null && (environment.sky.kind === 'image' || awaitingImagePick)
  const displayedSkyKind: Sky3DKind = showImageSkyControls
    ? 'image'
    : (environment.sky?.kind ?? 'gradient')

  const patchFog = (partial: Partial<Fog3DState>, preview?: boolean) => {
    const base = environment.fog ?? createDefaultFog3D()
    const nextStart = Math.max(0, partial.start ?? base.start)
    const nextEnd = Math.max(nextStart + 1, partial.end ?? base.end)
    // A stored density hides End, so a new End drops it.
    const density = partial.end === undefined ? base.density : undefined
    onChange({
      ...environment,
      fog: { ...base, ...partial, start: nextStart, end: nextEnd, density },
    }, preview)
  }

  const patchMotionBlur = (partial: Partial<MotionBlur3DState>, preview?: boolean) => {
    const base = environment.motionBlur ?? createDefaultMotionBlur3D()
    onChange({ ...environment, motionBlur: { ...base, ...partial } }, preview)
  }

  return (
    <section
      data-testid="scene3d-environment-panel"
      className="flex flex-col gap-2 rounded border border-border/60 p-2.5 text-xs"
    >
      <label className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
        <span>{t('scene3dLights.scene.linearShading')}</span>
        <input
          type="checkbox"
          className="h-3.5 w-3.5 accent-primary"
          data-testid="scene3d-linear-shading-toggle"
          checked={environment.linearShading}
          onChange={(e) => onChange({ ...environment, linearShading: e.target.checked })}
        />
      </label>

      <div className="flex flex-col gap-1.5 border-t border-border/50 pt-2">
        <label className="flex items-center justify-between gap-2 text-[11px] font-medium text-foreground">
          <span>{t('scene3dLights.scene.skyTitle')}</span>
          <input
            type="checkbox"
            data-testid="scene3d-sky-toggle"
            checked={environment.sky !== null}
            onChange={(e) =>
              onChange({ ...environment, sky: e.target.checked ? lastSky() : null })
            }
          />
        </label>

        {environment.sky ? (
          <div className="flex flex-col gap-1.5 pl-1">
            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.skyKind')}
              </span>
              <select
                data-testid="scene3d-sky-kind"
                value={displayedSkyKind}
                onChange={(e) => handleSkyKindChange(e.target.value as Sky3DKind)}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
              >
                {SKY3D_KINDS.map((k) => (
                  <option key={k} value={k}>
                    {t(`scene3dLights.scene.skyKinds.${k}`)}
                  </option>
                ))}
              </select>
            </label>

            {showImageSkyControls ? (
              <>
                <div className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyImage')}
                  </span>
                  <div className="flex items-center gap-1">
                    <select
                      data-testid="scene3d-sky-image"
                      disabled={imageOptions.length === 0}
                      value={environment.sky.mediaId}
                      onChange={(e) => {
                        const mediaId = e.target.value
                        if (!mediaId) {
                          handleClearSkyImage()
                          return
                        }
                        setAwaitingImagePick(false)
                        patchSky({ kind: 'image', mediaId })
                      }}
                      className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px] disabled:opacity-60"
                    >
                      {imageOptions.length === 0 ? (
                        <option value="">{t('scene3dLights.scene.skyImageEmpty')}</option>
                      ) : (
                        <>
                          <option value="">{t('scene3dLights.scene.skyImageSelect')}</option>
                          {imageOptions.map((img) => (
                            <option key={img.id} value={img.id}>
                              {img.label}
                            </option>
                          ))}
                        </>
                      )}
                    </select>
                    {environment.sky.mediaId ? (
                      <button
                        type="button"
                        data-testid="scene3d-sky-image-clear"
                        onClick={handleClearSkyImage}
                        className="h-6 shrink-0 rounded border border-border px-1.5 text-[11px] text-muted-foreground hover:text-foreground"
                      >
                        {t('scene3dLights.scene.skyImageClear')}
                      </button>
                    ) : null}
                  </div>
                </div>

                <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyRotation')}
                  </span>
                  <DraftNumberField
                    step={1}
                    min={-MAX_SKY_ROTATION_DEG}
                    max={MAX_SKY_ROTATION_DEG}
                    disabled={!environment.sky.mediaId}
                    data-testid="scene3d-sky-rotation"
                    value={Number(environment.sky.rotationDeg.toFixed(1))}
                    {...sceneNumber((v, preview) => {
                      if (environment.sky?.mediaId) {
                        patchSky({ kind: 'image', rotationDeg: clampSkyRotation(v) }, preview)
                      }
                    })}
                    className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums disabled:opacity-60"
                  />
                </label>
              </>
            ) : null}

            {!showImageSkyControls ? (
              <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.scene.skyColor')}
                </span>
                <UnitColorField
                  data-testid="scene3d-sky-color"
                  color={environment.sky.color}
                  onChange={(color) => patchSky({ color })}
                />
              </div>
            ) : null}

            {displayedSkyKind === 'gradient' ? (
              <>
                <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyTopColor')}
                  </span>
                  <UnitColorField
                    data-testid="scene3d-sky-top-color"
                    color={environment.sky.topColor}
                    onChange={(topColor) => patchSky({ topColor })}
                  />
                </div>
                <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyBottomColor')}
                  </span>
                  <UnitColorField
                    data-testid="scene3d-sky-bottom-color"
                    color={environment.sky.bottomColor}
                    onChange={(bottomColor) => patchSky({ bottomColor })}
                  />
                </div>
              </>
            ) : null}

            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.skyIntensity')}
              </span>
              <DraftNumberField
                min={0}
                max={8}
                step={0.1}
                data-testid="scene3d-sky-intensity"
                value={Number(environment.sky.intensity.toFixed(2))}
                {...sceneNumber((v, preview) => patchSky({ intensity: Math.max(0, Math.min(8, v)) }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>
          </div>
        ) : null}
      </div>

      <div className="flex flex-col gap-1.5 border-t border-border/50 pt-2">
        <label className="flex items-center justify-between gap-2 text-[11px] font-medium text-foreground">
          <span>{t('scene3dLights.scene.fogTitle')}</span>
          <input
            type="checkbox"
            data-testid="scene3d-fog-toggle"
            checked={environment.fog !== null}
            onChange={(e) =>
              onChange({ ...environment, fog: e.target.checked ? lastFog() : null })
            }
          />
        </label>

        {environment.fog ? (
          <div className="flex flex-col gap-1.5 pl-1">
            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogMode')}
              </span>
              <select
                data-testid="scene3d-fog-mode"
                value={environment.fog.mode}
                onChange={(e) => patchFog({ mode: e.target.value as Fog3DMode })}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
              >
                {FOG3D_MODES.map((m) => (
                  <option key={m} value={m}>
                    {t(`scene3dLights.scene.fogModes.${m}`)}
                  </option>
                ))}
              </select>
            </label>

            <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogColor')}
              </span>
              <UnitColorField
                data-testid="scene3d-fog-color"
                color={environment.fog.color}
                onChange={(color) => patchFog({ color })}
              />
            </div>

            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogStart')}
              </span>
              <DraftNumberField
                min={0}
                step={50}
                data-testid="scene3d-fog-start"
                value={Math.round(environment.fog.start)}
                {...sceneNumber((v, preview) => patchFog({ start: v }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogEnd')}
              </span>
              <DraftNumberField
                min={1}
                step={50}
                data-testid="scene3d-fog-end"
                value={Math.round(shownFogEnd(environment.fog))}
                {...sceneNumber((v, preview) => patchFog({ end: v }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>
          </div>
        ) : null}
      </div>

      <div className="flex flex-col gap-1.5 border-t border-border/50 pt-2">
        <label className="flex items-center justify-between gap-2 text-[11px] font-medium text-foreground">
          <span>{t('scene3dLights.scene.motionBlurTitle')}</span>
          <input
            type="checkbox"
            data-testid="scene3d-motion-blur-toggle"
            checked={environment.motionBlur !== null}
            onChange={(e) =>
              onChange({
                ...environment,
                motionBlur: e.target.checked ? lastMotionBlur() : null,
              })
            }
          />
        </label>

        {environment.motionBlur ? (
          <div className="flex flex-col gap-1.5 pl-1">
            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.shutterDegrees')}
              </span>
              <DraftNumberField
                min={0}
                max={360}
                step={15}
                data-testid="scene3d-mb-shutter-degrees"
                value={Math.round(environment.motionBlur.shutterDegrees)}
                {...sceneNumber((v, preview) => patchMotionBlur({ shutterDegrees: Math.max(0, Math.min(360, v)) }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.shutterPhase')}
              </span>
              <DraftNumberField
                min={-360}
                max={360}
                step={15}
                data-testid="scene3d-mb-shutter-phase"
                value={Math.round(environment.motionBlur.shutterPhase)}
                {...sceneNumber((v, preview) => patchMotionBlur({ shutterPhase: Math.max(-360, Math.min(360, v)) }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.exportSamples')}
              </span>
              <DraftNumberField
                min={2}
                max={64}
                step={1}
                data-testid="scene3d-mb-samples"
                value={environment.motionBlur.samples}
                {...sceneNumber((v, preview) => patchMotionBlur({ samples: Math.round(Math.max(2, Math.min(64, v))) }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.previewSamples')}
              </span>
              <DraftNumberField
                min={1}
                max={64}
                step={1}
                data-testid="scene3d-mb-preview-samples"
                value={environment.motionBlur.previewSamples}
                {...sceneNumber((v, preview) => patchMotionBlur({ previewSamples: Math.round(Math.max(1, Math.min(64, v))) }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
              <span>{t('scene3dLights.scene.accumulateDof')}</span>
              <input
                type="checkbox"
                data-testid="scene3d-mb-accumulate-dof"
                checked={environment.motionBlur.accumulateDof}
                onChange={(e) => patchMotionBlur({ accumulateDof: e.target.checked })}
              />
            </label>
          </div>
        ) : null}
      </div>
    </section>
  )
}
