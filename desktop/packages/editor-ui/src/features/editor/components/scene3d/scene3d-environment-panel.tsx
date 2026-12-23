import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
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
  hexToRgbUnit,
  rgbUnitToHex,
  type Fog3DMode,
  type Fog3DState,
  type MotionBlur3DState,
  type Scene3DEnvironmentState,
  type Sky3DImageOption,
  type Sky3DKind,
  type Sky3DState,
} from './types'
import { useLastSetting } from './use-last-setting'

export interface Scene3DEnvironmentPanelProps {
  /** The composition the settings belong to. */
  scope: string
  environment: Scene3DEnvironmentState
  onChange: (next: Scene3DEnvironmentState) => void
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
  const lastSky = useLastSetting(environment.sky, scope, createDefaultSky3D)
  const lastFog = useLastSetting(environment.fog, scope, createDefaultFog3D)
  const lastMotionBlur = useLastSetting(environment.motionBlur, scope, createDefaultMotionBlur3D)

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

  const patchSky = (partial: Partial<Sky3DState>) => {
    const base = environment.sky ?? createDefaultSky3D()
    onChange({ ...environment, sky: { ...base, ...partial } })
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

  const patchFog = (partial: Partial<Fog3DState>) => {
    const base = environment.fog ?? createDefaultFog3D()
    const nextStart = Math.max(0, partial.start ?? base.start)
    const nextEnd = Math.max(nextStart + 1, partial.end ?? base.end)
    onChange({ ...environment, fog: { ...base, ...partial, start: nextStart, end: nextEnd } })
  }

  const patchMotionBlur = (partial: Partial<MotionBlur3DState>) => {
    const base = environment.motionBlur ?? createDefaultMotionBlur3D()
    onChange({ ...environment, motionBlur: { ...base, ...partial } })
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
            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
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
                <div className="grid grid-cols-[100px_1fr] items-center gap-1.5">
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

                <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyRotation')}
                  </span>
                  <input
                    type="number"
                    step={1}
                    min={-MAX_SKY_ROTATION_DEG}
                    max={MAX_SKY_ROTATION_DEG}
                    disabled={!environment.sky.mediaId}
                    data-testid="scene3d-sky-rotation"
                    value={Number(environment.sky.rotationDeg.toFixed(1))}
                    onChange={(e) => {
                      const v = Number(e.target.value)
                      if (Number.isFinite(v) && environment.sky?.mediaId) {
                        patchSky({ kind: 'image', rotationDeg: clampSkyRotation(v) })
                      }
                    }}
                    className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums disabled:opacity-60"
                  />
                </label>
              </>
            ) : null}

            {!showImageSkyControls ? (
              <div className="grid grid-cols-[100px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.scene.skyColor')}
                </span>
                <input
                  type="color"
                  data-testid="scene3d-sky-color"
                  value={rgbUnitToHex(environment.sky.color)}
                  onChange={(e) => patchSky({ color: hexToRgbUnit(e.target.value) })}
                  className="h-6 w-10 cursor-pointer rounded border border-border bg-background p-0.5"
                />
              </div>
            ) : null}

            {displayedSkyKind === 'gradient' ? (
              <>
                <div className="grid grid-cols-[100px_1fr] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyTopColor')}
                  </span>
                  <input
                    type="color"
                    data-testid="scene3d-sky-top-color"
                    value={rgbUnitToHex(environment.sky.topColor)}
                    onChange={(e) => patchSky({ topColor: hexToRgbUnit(e.target.value) })}
                    className="h-6 w-10 cursor-pointer rounded border border-border bg-background p-0.5"
                  />
                </div>
                <div className="grid grid-cols-[100px_1fr] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.scene.skyBottomColor')}
                  </span>
                  <input
                    type="color"
                    data-testid="scene3d-sky-bottom-color"
                    value={rgbUnitToHex(environment.sky.bottomColor)}
                    onChange={(e) => patchSky({ bottomColor: hexToRgbUnit(e.target.value) })}
                    className="h-6 w-10 cursor-pointer rounded border border-border bg-background p-0.5"
                  />
                </div>
              </>
            ) : null}

            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.skyIntensity')}
              </span>
              <input
                type="number"
                min={0}
                max={8}
                step={0.1}
                data-testid="scene3d-sky-intensity"
                value={Number(environment.sky.intensity.toFixed(2))}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v)) patchSky({ intensity: Math.max(0, Math.min(8, v)) })
                }}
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
            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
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

            <div className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogColor')}
              </span>
              <input
                type="color"
                data-testid="scene3d-fog-color"
                value={rgbUnitToHex(environment.fog.color)}
                onChange={(e) => patchFog({ color: hexToRgbUnit(e.target.value) })}
                className="h-6 w-10 cursor-pointer rounded border border-border bg-background p-0.5"
              />
            </div>

            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogStart')}
              </span>
              <input
                type="number"
                min={0}
                step={50}
                data-testid="scene3d-fog-start"
                value={Math.round(environment.fog.start)}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v)) patchFog({ start: v })
                }}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.fogEnd')}
              </span>
              <input
                type="number"
                min={1}
                step={50}
                data-testid="scene3d-fog-end"
                value={Math.round(environment.fog.end)}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v)) patchFog({ end: v })
                }}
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
            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.shutterDegrees')}
              </span>
              <input
                type="number"
                min={0}
                max={360}
                step={15}
                data-testid="scene3d-mb-shutter-degrees"
                value={Math.round(environment.motionBlur.shutterDegrees)}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v))
                    patchMotionBlur({ shutterDegrees: Math.max(0, Math.min(360, v)) })
                }}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.shutterPhase')}
              </span>
              <input
                type="number"
                min={-360}
                max={360}
                step={15}
                data-testid="scene3d-mb-shutter-phase"
                value={Math.round(environment.motionBlur.shutterPhase)}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v))
                    patchMotionBlur({ shutterPhase: Math.max(-360, Math.min(360, v)) })
                }}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.exportSamples')}
              </span>
              <input
                type="number"
                min={2}
                max={64}
                step={1}
                data-testid="scene3d-mb-samples"
                value={environment.motionBlur.samples}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v))
                    patchMotionBlur({ samples: Math.round(Math.max(2, Math.min(64, v))) })
                }}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>

            <label className="grid grid-cols-[100px_1fr] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.scene.previewSamples')}
              </span>
              <input
                type="number"
                min={1}
                max={64}
                step={1}
                data-testid="scene3d-mb-preview-samples"
                value={environment.motionBlur.previewSamples}
                onChange={(e) => {
                  const v = Number(e.target.value)
                  if (Number.isFinite(v))
                    patchMotionBlur({ previewSamples: Math.round(Math.max(1, Math.min(64, v))) })
                }}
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
