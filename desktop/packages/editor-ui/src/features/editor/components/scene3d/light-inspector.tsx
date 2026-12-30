import type { ReactNode } from 'react'
import { sceneNumber } from './scene-number'
import { useTranslation } from 'react-i18next'
import { Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Vec3Row } from '@/features/editor/deps/preview'
import { LIGHT_AXES } from '@/features/editor/deps/keyframes'
import { DraftNumberField, NameField, UnitColorField } from '@/shared/ui/property-controls'
import type { AnimatableProperty } from '@/types/keyframe'
import { SceneParentSelect, SceneSpanFields, type SceneParent } from './scene-object-fields'
import {
  LIGHT3D_KINDS,
  LIGHT_FALLOFF_MODES,
  SHADOW_RESOLUTIONS,
  normalizeLight3D,
  type Light3DKind,
  type Light3DState,
  type LightFalloffMode,
} from './types'

type KeyframeToggleRenderer = (property: AnimatableProperty, value: number) => ReactNode

export interface LightInspectorProps {
  light: Light3DState
  /** The 3D layers that can carry the light. */
  parents?: readonly SceneParent[]
  /** Extra buttons in the header row (e.g. previous/next keyframe and open keyframe panel). */
  headerActions?: ReactNode
  /** Draws the keyframe diamond beside an animatable scalar field. */
  renderKeyframeToggle?: KeyframeToggleRenderer
  /** Draws the keyframe diamond beside the light color field. */
  colorKeyframeToggle?: ReactNode
  onChange: (next: Light3DState, preview?: boolean) => void
  onRemove?: (lightId: string) => void
}

export function LightInspector({
  light,
  parents = [],
  headerActions,
  renderKeyframeToggle,
  colorKeyframeToggle,
  onChange,
  onRemove,
}: LightInspectorProps) {
  const { t } = useTranslation()
  const patch = (partial: Partial<Light3DState>, preview?: boolean) => onChange(normalizeLight3D({ ...light, ...partial }), preview)
  const supportsShadows = light.kind === 'spot' || light.kind === 'directional'
  const supportsFalloff = light.kind === 'point' || light.kind === 'spot'

  return (
    <section
      data-testid="scene3d-light-inspector"
      className="flex flex-col gap-2.5 rounded border border-border/60 p-2.5 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <input
            type="checkbox"
            data-testid="light-enabled-toggle"
            checked={light.enabled}
            onChange={(e) => patch({ enabled: e.target.checked })}
          />
          <NameField
            aria-label={t('scene3dLights.light.name')}
            data-testid="light-name"
            name={light.name}
            onRename={(name) => patch({ name })}
            className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px]"
          />
        </div>
        <div className="flex shrink-0 items-center gap-0.5">
          {headerActions}
          {onRemove ? (
            <Button
              type="button"
              size="icon"
              variant="ghost"
              data-testid="light-remove-button"
              aria-label={t('scene3dLights.light.remove')}
              title={t('scene3dLights.light.remove')}
              onClick={() => onRemove(light.id)}
              className="h-6 w-6 text-muted-foreground hover:text-foreground"
            >
              <Trash2 className="h-3 w-3" />
            </Button>
          ) : null}
        </div>
      </div>

      <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.type')}</span>
        <select
          data-testid="light-kind-select"
          value={light.kind}
          onChange={(e) => patch({ kind: e.target.value as Light3DKind })}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
        >
          {LIGHT3D_KINDS.map((kind) => (
            <option key={kind} value={kind}>
              {t(`scene3dLights.light.kinds.${kind}`)}
            </option>
          ))}
        </select>
      </label>

      <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.color')}</span>
        <div className="flex min-w-0 items-center gap-1">
          <div className="min-w-0 flex-1">
            <UnitColorField
              data-testid="light-color-input"
              color={light.color}
              onChange={(color) => patch({ color })}
            />
          </div>
          {colorKeyframeToggle}
        </div>
      </div>

      <div className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.intensity')}</span>
        <div className="flex min-w-0 items-center gap-1">
          <DraftNumberField
            aria-label={t('scene3dLights.light.intensity')}
            min={0}
            step={0.1}
            data-testid="light-intensity-input"
            value={Number(light.intensity.toFixed(2))}
            {...sceneNumber((v, preview) => patch({ intensity: v }, preview))}
            className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
          />
          {renderKeyframeToggle?.('lightIntensity', light.intensity)}
        </div>
      </div>

      <SceneSpanFields span={light} testIdPrefix="light" onChange={patch} />

      {light.kind !== 'ambient' ? (
        <SceneParentSelect
          value={light.parentId}
          parents={parents}
          testId="light-parent-select"
          onChange={(parentId) => patch({ parentId })}
        />
      ) : null}

      {light.kind !== 'ambient' ? (
        <Vec3Row
          label={t('scene3dLights.light.position')}
          value={light.position}
          testIdPrefix="light-pos"
          properties={LIGHT_AXES.position}
          renderKeyframeToggle={renderKeyframeToggle}
          onChange={(position) => patch({ position })}
          onLiveChange={(position) => patch({ position }, true)}
        />
      ) : null}

      {light.kind === 'spot' ? (
        <>
          <Vec3Row
            label={t('scene3dLights.light.target')}
            value={light.target}
            testIdPrefix="light-target"
            properties={LIGHT_AXES.target}
            renderKeyframeToggle={renderKeyframeToggle}
            onChange={(target) => patch({ target })}
            onLiveChange={(target) => patch({ target }, true)}
          />
          <div className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.coneAngle')}</span>
            <div className="flex min-w-0 items-center gap-1">
              <DraftNumberField
                aria-label={t('scene3dLights.light.coneAngle')}
                min={1}
                max={178}
                step={1}
                data-testid="light-cone-angle"
                value={Number(light.coneAngleDeg.toFixed(1))}
                {...sceneNumber((v, preview) => patch({ coneAngleDeg: v }, preview))}
                className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
              {renderKeyframeToggle?.('lightConeAngle', light.coneAngleDeg)}
            </div>
          </div>
          <div className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.coneFeather')}</span>
            <div className="flex min-w-0 items-center gap-1">
              <DraftNumberField
                aria-label={t('scene3dLights.light.coneFeather')}
                min={0}
                max={1}
                step={0.05}
                data-testid="light-cone-feather"
                value={Number(light.coneFeather.toFixed(2))}
                {...sceneNumber((v, preview) => patch({ coneFeather: v }, preview))}
                className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
              {renderKeyframeToggle?.('lightConeFeather', light.coneFeather)}
            </div>
          </div>
        </>
      ) : null}

      {light.kind === 'directional' ? (
        <Vec3Row
          label={t('scene3dLights.light.direction')}
          value={light.direction}
          testIdPrefix="light-dir"
          properties={LIGHT_AXES.direction}
          renderKeyframeToggle={renderKeyframeToggle}
          onChange={(direction) => patch({ direction })}
          onLiveChange={(direction) => patch({ direction }, true)}
        />
      ) : null}

      {supportsFalloff ? (
        <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
          <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.falloff')}</span>
          <select
            data-testid="light-falloff-select"
            value={light.falloff}
            onChange={(e) => patch({ falloff: e.target.value as LightFalloffMode })}
            className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
          >
            {LIGHT_FALLOFF_MODES.map((mode) => (
              <option key={mode} value={mode}>
                {t(`scene3dLights.light.falloffModes.${mode}`)}
              </option>
            ))}
          </select>
        </label>
      ) : null}

      {supportsFalloff && light.falloff !== 'none' ? (
        <>
          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.light.radius')}
            </span>
            <DraftNumberField
              min={1}
              step={10}
              data-testid="light-radius"
              value={light.radius}
              {...sceneNumber((radius, preview) => patch({ radius }, preview))}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>
          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.light.falloffDistance')}
            </span>
            <DraftNumberField
              min={1}
              step={10}
              data-testid="light-falloff-distance"
              value={light.falloffDistance}
              {...sceneNumber((falloffDistance, preview) => patch({ falloffDistance }, preview))}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>
        </>
      ) : null}

      {supportsShadows ? (
        <div className="flex flex-col gap-1.5 border-t border-border/50 pt-2">
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              data-testid="light-casts-shadows"
              checked={light.castsShadows}
              onChange={(e) => patch({ castsShadows: e.target.checked })}
            />
            <span className="font-medium text-foreground">
              {t('scene3dLights.light.castsShadows')}
            </span>
          </label>

          {light.castsShadows ? (
            <div className="flex flex-col gap-1.5 pl-2">
              <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowDarkness')}
                </span>
                <DraftNumberField
                  min={0}
                  max={1}
                  step={0.05}
                  data-testid="light-shadow-darkness"
                  value={Number(light.shadowDarkness.toFixed(2))}
                  {...sceneNumber((v, preview) => patch({ shadowDarkness: v }, preview))}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowDiffusion')}
                </span>
                <DraftNumberField
                  min={0}
                  max={16}
                  step={0.25}
                  data-testid="light-shadow-diffusion"
                  value={Number(light.shadowDiffusion.toFixed(2))}
                  {...sceneNumber((v, preview) => patch({ shadowDiffusion: v }, preview))}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowBias')}
                </span>
                <DraftNumberField
                  min={0}
                  max={0.1}
                  step={0.0005}
                  data-testid="light-shadow-bias"
                  value={Number(light.shadowBias.toFixed(4))}
                  {...sceneNumber((v, preview) => patch({ shadowBias: v }, preview))}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowResolution')}
                </span>
                <select
                  data-testid="light-shadow-resolution"
                  value={light.shadowResolution}
                  onChange={(e) => {
                    const v = Number(e.target.value)
                    if (Number.isFinite(v)) patch({ shadowResolution: v })
                  }}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                >
                  {SHADOW_RESOLUTIONS.map((res) => (
                    <option key={res} value={res}>
                      {res}px
                    </option>
                  ))}
                </select>
              </label>
              <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowLightSize')}
                </span>
                <DraftNumberField
                  min={0}
                  max={1000}
                  step={2}
                  data-testid="light-shadow-light-size"
                  value={Number(light.shadowLightSize.toFixed(1))}
                  {...sceneNumber((v, preview) => patch({ shadowLightSize: v }, preview))}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              {light.kind === 'directional' ? (
                <label className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                  <span>{t('scene3dLights.light.shadowFitCamera')}</span>
                  <input
                    type="checkbox"
                    data-testid="light-shadow-fit-camera"
                    checked={light.shadowFitCamera}
                    onChange={(e) => patch({ shadowFitCamera: e.target.checked })}
                  />
                </label>
              ) : null}
            </div>
          ) : null}
        </div>
      ) : null}
    </section>
  )
}
