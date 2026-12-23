import { useTranslation } from 'react-i18next'
import { DraftNumberField, NameField } from '@/shared/ui/property-controls'
import {
  LIGHT3D_KINDS,
  LIGHT_FALLOFF_MODES,
  SHADOW_RESOLUTIONS,
  hexToRgbUnit,
  normalizeLight3D,
  rgbUnitToHex,
  type Light3DKind,
  type Light3DState,
  type LightFalloffMode,
  type Vec3,
} from './types'

export interface LightInspectorProps {
  light: Light3DState
  /** The 3D layers that can carry the light. */
  parents?: readonly { id: string; label: string }[]
  onChange: (next: Light3DState) => void
  onRemove?: (lightId: string) => void
}

function Vec3InputRow({
  label,
  value,
  testIdPrefix,
  onChange,
}: {
  label: string
  value: Vec3
  testIdPrefix: string
  onChange: (next: Vec3) => void
}) {
  const axes = ['X', 'Y', 'Z'] as const
  return (
    <div className="grid grid-cols-[96px_1fr_1fr_1fr] items-center gap-1.5">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      {axes.map((axis, idx) => (
        <label key={axis} className="flex items-center gap-1">
          <span className="text-[10px] font-semibold text-muted-foreground">{axis}</span>
          <DraftNumberField
            step="1"
            data-testid={`${testIdPrefix}-${axis.toLowerCase()}`}
            value={Number(value[idx]!.toFixed(2))}
            onCommit={(num) => {
              const next: [number, number, number] = [value[0], value[1], value[2]]
              next[idx] = num
              onChange(next)
            }}
            className="h-6 w-full rounded border border-border bg-background px-1 text-[11px] tabular-nums"
          />
        </label>
      ))}
    </div>
  )
}

export function LightInspector({ light, parents = [], onChange, onRemove }: LightInspectorProps) {
  const { t } = useTranslation()
  const patch = (partial: Partial<Light3DState>) => onChange(normalizeLight3D({ ...light, ...partial }))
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
        {onRemove ? (
          <button
            type="button"
            data-testid="light-remove-button"
            onClick={() => onRemove(light.id)}
            className="rounded border border-border px-2 py-0.5 text-[11px] text-muted-foreground hover:text-foreground"
          >
            {t('scene3dLights.light.remove')}
          </button>
        ) : null}
      </div>

      <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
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

      <div className="grid grid-cols-[110px_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.color')}</span>
        <div className="flex items-center gap-2">
          <input
            type="color"
            data-testid="light-color-input"
            value={rgbUnitToHex(light.color)}
            onChange={(e) => patch({ color: hexToRgbUnit(e.target.value) })}
            className="h-6 w-10 cursor-pointer rounded border border-border bg-background p-0.5"
          />
          <span className="font-mono text-[11px] text-muted-foreground">
            {rgbUnitToHex(light.color)}
          </span>
        </div>
      </div>

      <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.intensity')}</span>
        <DraftNumberField
          min={0}
          step={0.1}
          data-testid="light-intensity-input"
          value={Number(light.intensity.toFixed(2))}
          onCommit={(v) => patch({ intensity: v })}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
        />
      </label>

      {light.kind !== 'ambient' && (parents.length > 0 || light.parentId) ? (
        <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
          <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.parent')}</span>
          <select
            data-testid="light-parent-select"
            value={light.parentId}
            onChange={(e) => patch({ parentId: e.target.value })}
            className="h-6 min-w-0 rounded border border-border bg-background px-1.5 text-[11px]"
          >
            <option value="">{t('scene3dLights.light.noParent')}</option>
            {light.parentId && !parents.some((parent) => parent.id === light.parentId) ? (
              <option value={light.parentId}>{light.parentId}</option>
            ) : null}
            {parents.map((parent) => (
              <option key={parent.id} value={parent.id}>
                {parent.label}
              </option>
            ))}
          </select>
        </label>
      ) : null}

      {light.kind !== 'ambient' ? (
        <Vec3InputRow
          label={t('scene3dLights.light.position')}
          value={light.position}
          testIdPrefix="light-pos"
          onChange={(position) => patch({ position })}
        />
      ) : null}

      {light.kind === 'spot' ? (
        <>
          <Vec3InputRow
            label={t('scene3dLights.light.target')}
            value={light.target}
            testIdPrefix="light-target"
            onChange={(target) => patch({ target })}
          />
          <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.coneAngle')}</span>
            <DraftNumberField
              min={1}
              max={178}
              step={1}
              data-testid="light-cone-angle"
              value={Number(light.coneAngleDeg.toFixed(1))}
              onCommit={(v) => patch({ coneAngleDeg: v })}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>
          <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">{t('scene3dLights.light.coneFeather')}</span>
            <DraftNumberField
              min={0}
              max={1}
              step={0.05}
              data-testid="light-cone-feather"
              value={Number(light.coneFeather.toFixed(2))}
              onCommit={(v) => patch({ coneFeather: v })}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>
        </>
      ) : null}

      {light.kind === 'directional' ? (
        <Vec3InputRow
          label={t('scene3dLights.light.direction')}
          value={light.direction}
          testIdPrefix="light-dir"
          onChange={(direction) => patch({ direction })}
        />
      ) : null}

      {supportsFalloff ? (
        <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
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
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowDarkness')}
                </span>
                <DraftNumberField
                  min={0}
                  max={1}
                  step={0.05}
                  data-testid="light-shadow-darkness"
                  value={Number(light.shadowDarkness.toFixed(2))}
                  onCommit={(v) => patch({ shadowDarkness: v })}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowDiffusion')}
                </span>
                <DraftNumberField
                  min={0}
                  max={16}
                  step={0.25}
                  data-testid="light-shadow-diffusion"
                  value={Number(light.shadowDiffusion.toFixed(2))}
                  onCommit={(v) => patch({ shadowDiffusion: v })}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowBias')}
                </span>
                <DraftNumberField
                  min={0}
                  max={0.1}
                  step={0.0005}
                  data-testid="light-shadow-bias"
                  value={Number(light.shadowBias.toFixed(4))}
                  onCommit={(v) => patch({ shadowBias: v })}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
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
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.light.shadowLightSize')}
                </span>
                <DraftNumberField
                  min={0}
                  max={1000}
                  step={2}
                  data-testid="light-shadow-light-size"
                  value={Number(light.shadowLightSize.toFixed(1))}
                  onCommit={(v) => patch({ shadowLightSize: v })}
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
