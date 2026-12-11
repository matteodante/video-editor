import { useTranslation } from 'react-i18next'
import type { Camera3DState, CameraNodeMode, Transform3DState, Vec3 } from './math3d'

export interface Scene3DInspectorProps {
  layerTransform?: Transform3DState
  camera?: Camera3DState
  onLayerTransformChange?: (next: Transform3DState) => void
  onCameraChange?: (next: Camera3DState) => void
}

function Vec3Row({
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
    <div className="grid grid-cols-[90px_1fr_1fr_1fr] items-center gap-1.5">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      {axes.map((axis, idx) => (
        <label key={axis} className="flex items-center gap-1">
          <span className="text-[10px] font-semibold text-muted-foreground">{axis}</span>
          <input
            type="number"
            step="1"
            data-testid={`${testIdPrefix}-${axis.toLowerCase()}`}
            value={Number(value[idx]!.toFixed(2))}
            onChange={(e) => {
              const num = Number(e.target.value)
              if (!Number.isFinite(num)) return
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

export function Scene3DInspector({
  layerTransform,
  camera,
  onLayerTransformChange,
  onCameraChange,
}: Scene3DInspectorProps) {
  const { t } = useTranslation()

  return (
    <div data-testid="scene3d-inspector" className="flex flex-col gap-3 p-2 text-xs">
      {layerTransform && onLayerTransformChange ? (
        <section className="flex flex-col gap-2">
          <div className="flex items-center justify-between">
            <h3 className="font-semibold text-foreground">{t('scene3d.inspector.layerTitle')}</h3>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                data-testid="scene3d-toggle-is3d"
                checked={layerTransform.is3d}
                onChange={(e) =>
                  onLayerTransformChange({ ...layerTransform, is3d: e.target.checked })
                }
              />
              <span>{t('scene3d.inspector.enable3d')}</span>
            </label>
          </div>

          {layerTransform.is3d ? (
            <>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  data-testid="scene3d-toggle-collapse"
                  checked={layerTransform.collapseTransformations}
                  onChange={(e) =>
                    onLayerTransformChange({
                      ...layerTransform,
                      collapseTransformations: e.target.checked,
                    })
                  }
                />
                <span>{t('scene3d.inspector.collapseTransformations')}</span>
              </label>

              <Vec3Row
                label={t('scene3d.inspector.position')}
                value={layerTransform.position}
                testIdPrefix="scene3d-pos"
                onChange={(position) => onLayerTransformChange({ ...layerTransform, position })}
              />
              <Vec3Row
                label={t('scene3d.inspector.anchor')}
                value={layerTransform.anchor}
                testIdPrefix="scene3d-anchor"
                onChange={(anchor) => onLayerTransformChange({ ...layerTransform, anchor })}
              />
              <Vec3Row
                label={t('scene3d.inspector.scale')}
                value={layerTransform.scale}
                testIdPrefix="scene3d-scale"
                onChange={(scale) => onLayerTransformChange({ ...layerTransform, scale })}
              />
              <Vec3Row
                label={t('scene3d.inspector.rotation')}
                value={layerTransform.rotation}
                testIdPrefix="scene3d-rot"
                onChange={(rotation) => onLayerTransformChange({ ...layerTransform, rotation })}
              />
              <Vec3Row
                label={t('scene3d.inspector.orientation')}
                value={layerTransform.orientation}
                testIdPrefix="scene3d-orient"
                onChange={(orientation) =>
                  onLayerTransformChange({ ...layerTransform, orientation })
                }
              />
            </>
          ) : null}
        </section>
      ) : null}

      {camera && onCameraChange ? (
        <section className="flex flex-col gap-2 border-t border-border/60 pt-2">
          <div className="flex items-center justify-between">
            <h3 className="font-semibold text-foreground">{t('scene3d.inspector.cameraTitle')}</h3>
            <select
              data-testid="scene3d-camera-mode"
              value={camera.mode}
              onChange={(e) =>
                onCameraChange({ ...camera, mode: e.target.value as CameraNodeMode })
              }
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
            >
              <option value="oneNode">{t('scene3d.camera.oneNode')}</option>
              <option value="twoNode">{t('scene3d.camera.twoNode')}</option>
            </select>
          </div>

          <Vec3Row
            label={t('scene3d.inspector.position')}
            value={camera.position}
            testIdPrefix="scene3d-cam-pos"
            onChange={(position) => onCameraChange({ ...camera, position })}
          />
          {camera.mode === 'twoNode' ? (
            <Vec3Row
              label={t('scene3d.camera.pointOfInterest')}
              value={camera.pointOfInterest}
              testIdPrefix="scene3d-cam-poi"
              onChange={(pointOfInterest) => onCameraChange({ ...camera, pointOfInterest })}
            />
          ) : null}

          <label className="grid grid-cols-[120px_1fr] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">{t('scene3d.camera.focalLength')}</span>
            <input
              type="number"
              min={8}
              max={400}
              step={1}
              data-testid="scene3d-cam-focal"
              value={camera.focalLengthMm}
              onChange={(e) => {
                const v = Number(e.target.value)
                if (Number.isFinite(v) && v > 0) {
                  onCameraChange({ ...camera, focalLengthMm: v })
                }
              }}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
            />
          </label>

          <label className="flex items-center gap-1.5 pt-1">
            <input
              type="checkbox"
              data-testid="scene3d-dof-toggle"
              checked={camera.dof.enabled}
              onChange={(e) =>
                onCameraChange({ ...camera, dof: { ...camera.dof, enabled: e.target.checked } })
              }
            />
            <span className="font-medium">{t('scene3d.dof.enable')}</span>
          </label>

          {camera.dof.enabled ? (
            <div className="flex flex-col gap-1.5 pl-2">
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">{t('scene3d.dof.focusDistance')}</span>
                <input
                  type="number"
                  min={1}
                  step={10}
                  data-testid="scene3d-dof-focus"
                  value={camera.dof.focusDistance}
                  onChange={(e) => {
                    const v = Number(e.target.value)
                    if (Number.isFinite(v) && v > 0) {
                      onCameraChange({ ...camera, dof: { ...camera.dof, focusDistance: v } })
                    }
                  }}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
                />
              </label>
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">{t('scene3d.dof.aperture')}</span>
                <input
                  type="number"
                  min={0}
                  step={1}
                  data-testid="scene3d-dof-aperture"
                  value={camera.dof.aperture}
                  onChange={(e) => {
                    const v = Number(e.target.value)
                    if (Number.isFinite(v) && v >= 0) {
                      onCameraChange({ ...camera, dof: { ...camera.dof, aperture: v } })
                    }
                  }}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
                />
              </label>
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">{t('scene3d.dof.blurLevel')}</span>
                <input
                  type="number"
                  min={0}
                  max={5}
                  step={0.1}
                  data-testid="scene3d-dof-blur"
                  value={camera.dof.blurLevel}
                  onChange={(e) => {
                    const v = Number(e.target.value)
                    if (Number.isFinite(v) && v >= 0) {
                      onCameraChange({ ...camera, dof: { ...camera.dof, blurLevel: v } })
                    }
                  }}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
                />
              </label>
              <label className="grid grid-cols-[110px_1fr] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">{t('scene3d.dof.fStop')}</span>
                <input
                  type="number"
                  min={0.5}
                  max={32}
                  step={0.1}
                  data-testid="scene3d-dof-fstop"
                  value={camera.dof.fStop}
                  onChange={(e) => {
                    const v = Number(e.target.value)
                    if (Number.isFinite(v) && v > 0) {
                      onCameraChange({ ...camera, dof: { ...camera.dof, fStop: v } })
                    }
                  }}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
                />
              </label>
            </div>
          ) : null}
        </section>
      ) : null}
    </div>
  )
}
