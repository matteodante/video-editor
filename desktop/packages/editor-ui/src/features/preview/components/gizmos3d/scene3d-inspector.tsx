import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import type { AnimatableProperty } from '@/types/keyframe'
import { NameField } from '@/shared/ui/property-controls/name-field'
import { NumberInput } from '@/shared/ui/property-controls/number-input'
import { dropEdit } from './scene-edit'
import type { Camera3DState, CameraNodeMode, Transform3DState, Vec3 } from './math3d'

export interface Scene3DInspectorProps {
  layerTransform?: Transform3DState
  camera?: Camera3DState
  onLayerTransformChange?: (next: Transform3DState, preview?: boolean) => void
  onCameraChange?: (next: Camera3DState, preview?: boolean) => void
  /** The lane the Z rotation of the layer lives on. */
  rotationZProperty?: AnimatableProperty
  /** Draws the keyframe button of a field; a field without a lane gets none. */
  renderKeyframeToggle?: KeyframeToggleRenderer
  /** Omit redundant heading/padding when embedded inside a titled PropertySection. */
  hideLayerTitle?: boolean
}

type KeyframeToggleRenderer = (property: AnimatableProperty, value: number) => ReactNode
type AxisProperties = readonly [
  AnimatableProperty | null,
  AnimatableProperty | null,
  AnimatableProperty | null,
]

/** Two decimals at most, and none that say nothing: 12.5, not 12.50 or 12.499999. */
function formatNumber(value: number): string {
  return String(Number(value.toFixed(2)))
}

export function Vec3Row({
  label,
  value,
  testIdPrefix,
  properties,
  renderKeyframeToggle,
  onChange,
  onLiveChange,
}: {
  label: string
  value: Vec3
  testIdPrefix: string
  properties?: AxisProperties
  renderKeyframeToggle?: KeyframeToggleRenderer
  onChange: (next: Vec3) => void
  onLiveChange?: (next: Vec3) => void
}) {
  const axes = ['X', 'Y', 'Z'] as const
  return (
    <div className="flex flex-col gap-1">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      <div className="grid grid-cols-3 gap-1">
        {axes.map((axis, idx) => {
          const property = properties?.[idx]
          const withValue = (num: number): Vec3 => {
            const next: [number, number, number] = [...value]
            next[idx] = num
            return next
          }
          return (
            <div key={axis} className="flex min-w-0 flex-col">
              <div className="flex h-5 items-center justify-between pl-1 text-[10px] text-muted-foreground">
                {axis}
                {property && renderKeyframeToggle?.(property, value[idx]!)}
              </div>
              <NumberInput
                aria-label={`${label} ${axis}`}
                data-testid={`${testIdPrefix}-${axis.toLowerCase()}`}
                value={value[idx]!}
                formatInputValue={formatNumber}
                unitWidth={0}
                onChange={(num) => onChange(withValue(num))}
                onLiveChange={onLiveChange && ((num) => onLiveChange(withValue(num)))}
                onCancel={onLiveChange && dropEdit}
                className="min-w-0! h-6 w-full"
              />
            </div>
          )
        })}
      </div>
    </div>
  )
}

function CameraNumberRow({
  label,
  testId,
  value,
  min,
  max,
  step,
  keyframeToggle,
  onChange,
  onLiveChange,
}: {
  label: string
  testId: string
  keyframeToggle?: ReactNode
  value: number
  min: number
  max?: number
  step?: number
  onChange: (value: number) => void
  onLiveChange: (value: number) => void
}) {
  return (
    <div className="grid grid-cols-[110px_1fr] items-center gap-1.5">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      <div className="flex min-w-0 items-center">
        <NumberInput
          aria-label={label}
          data-testid={testId}
          value={value}
          min={min}
          max={max}
          step={step}
          formatInputValue={formatNumber}
          unitWidth={0}
          onChange={onChange}
          onLiveChange={onLiveChange}
          onCancel={dropEdit}
          className="min-w-0! h-6 flex-1"
        />
        {keyframeToggle}
      </div>
    </div>
  )
}

/** A scrub previews and stores the same edit, always relative to the value at the press. */
function field<T>(change: (value: T, preview: boolean) => void) {
  return {
    onChange: (value: T) => change(value, false),
    onLiveChange: (value: T) => change(value, true),
  }
}

export function Scene3DInspector({
  layerTransform,
  camera,
  onLayerTransformChange,
  onCameraChange,
  rotationZProperty = 'rotation',
  renderKeyframeToggle,
  hideLayerTitle = false,
}: Scene3DInspectorProps) {
  const { t } = useTranslation()

  return (
    <div
      data-testid="scene3d-inspector"
      className={hideLayerTitle ? 'flex flex-col gap-2 text-xs' : 'flex flex-col gap-3 p-2 text-xs'}
    >
      {layerTransform && onLayerTransformChange ? (
        <section className="flex flex-col gap-2">
          <div className="flex items-center justify-between">
            {hideLayerTitle ? null : (
              <h3 className="font-semibold text-foreground">{t('scene3d.inspector.layerTitle')}</h3>
            )}
            <label className="flex items-center gap-1.5 text-muted-foreground hover:text-foreground cursor-pointer">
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
                properties={['x', 'y', 'z']}
                renderKeyframeToggle={renderKeyframeToggle}
                {...field<Vec3>((position, preview) => onLayerTransformChange({ ...layerTransform, position }, preview))}
              />
              <Vec3Row
                label={t('scene3d.inspector.anchor')}
                value={layerTransform.anchor}
                testIdPrefix="scene3d-anchor"
                properties={[null, null, 'anchorZ']}
                renderKeyframeToggle={renderKeyframeToggle}
                {...field<Vec3>((anchor, preview) => onLayerTransformChange({ ...layerTransform, anchor }, preview))}
              />
              <Vec3Row
                label={t('scene3d.inspector.scale')}
                value={layerTransform.scale}
                testIdPrefix="scene3d-scale"
                properties={['scaleX', 'scaleY', 'scaleZ']}
                renderKeyframeToggle={renderKeyframeToggle}
                {...field<Vec3>((scale, preview) => onLayerTransformChange({ ...layerTransform, scale }, preview))}
              />
              <Vec3Row
                label={t('scene3d.inspector.rotation')}
                value={layerTransform.rotation}
                testIdPrefix="scene3d-rot"
                properties={['rotationX', 'rotationY', rotationZProperty]}
                renderKeyframeToggle={renderKeyframeToggle}
                {...field<Vec3>((rotation, preview) => onLayerTransformChange({ ...layerTransform, rotation }, preview))}
              />
              <Vec3Row
                label={t('scene3d.inspector.orientation')}
                value={layerTransform.orientation}
                testIdPrefix="scene3d-orient"
                {...field<Vec3>((orientation, preview) => onLayerTransformChange({ ...layerTransform, orientation }, preview))}
              />
            </>
          ) : null}
        </section>
      ) : null}

      {camera && onCameraChange ? (
        <section className="flex flex-col gap-2">
          <div className="flex items-center gap-1.5">
            <input
              type="checkbox"
              data-testid="scene3d-camera-enabled"
              aria-label={t('scene3d.camera.enabled')}
              title={t('scene3d.camera.enabled')}
              checked={camera.enabled}
              onChange={(e) => onCameraChange({ ...camera, enabled: e.target.checked })}
            />
            <NameField
              aria-label={t('scene3d.inspector.cameraName')}
              data-testid="scene3d-camera-name"
              name={camera.name}
              onRename={(name) => onCameraChange({ ...camera, name })}
              className="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-[11px]"
            />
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
            properties={['x', 'y', 'z']}
            renderKeyframeToggle={renderKeyframeToggle}
            {...field<Vec3>((position, preview) => onCameraChange({ ...camera, position }, preview))}
          />
          {camera.mode === 'twoNode' ? (
            <Vec3Row
              label={t('scene3d.camera.pointOfInterest')}
              value={camera.pointOfInterest}
              testIdPrefix="scene3d-cam-poi"
              properties={['pointOfInterestX', 'pointOfInterestY', 'pointOfInterestZ']}
              renderKeyframeToggle={renderKeyframeToggle}
              {...field<Vec3>((pointOfInterest, preview) => onCameraChange({ ...camera, pointOfInterest }, preview))}
            />
          ) : null}
          <Vec3Row
            label={t('scene3d.inspector.rotation')}
            value={camera.rotation}
            testIdPrefix="scene3d-cam-rot"
            properties={['rotationX', 'rotationY', 'rotationZ']}
            renderKeyframeToggle={renderKeyframeToggle}
            {...field<Vec3>((rotation, preview) => onCameraChange({ ...camera, rotation }, preview))}
          />
          <Vec3Row
            label={t('scene3d.inspector.orientation')}
            value={camera.orientation}
            testIdPrefix="scene3d-cam-orient"
            {...field<Vec3>((orientation, preview) => onCameraChange({ ...camera, orientation }, preview))}
          />

          <CameraNumberRow
            label={t('scene3d.camera.focalLength')}
            testId="scene3d-cam-focal"
            keyframeToggle={renderKeyframeToggle?.('cameraZoom', camera.focalLengthMm)}
            value={camera.focalLengthMm}
            min={1}
            step={1}
            {...field<number>((focalLengthMm, preview) => onCameraChange({ ...camera, focalLengthMm }, preview))}
          />
          <CameraNumberRow
            label={t('scene3d.camera.filmSize')}
            testId="scene3d-cam-film"
            value={camera.filmSizeMm}
            min={1}
            step={1}
            {...field<number>((filmSizeMm, preview) => onCameraChange({ ...camera, filmSizeMm }, preview))}
          />
          <CameraNumberRow
            label={t('scene3d.camera.nearPlane')}
            testId="scene3d-cam-near"
            value={camera.nearPlane}
            min={0.1}
            max={camera.farPlane - 1}
            step={1}
            {...field<number>((nearPlane, preview) => onCameraChange({ ...camera, nearPlane }, preview))}
          />
          <CameraNumberRow
            label={t('scene3d.camera.farPlane')}
            testId="scene3d-cam-far"
            value={camera.farPlane}
            min={camera.nearPlane + 1}
            step={100}
            {...field<number>((farPlane, preview) => onCameraChange({ ...camera, farPlane }, preview))}
          />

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
              <CameraNumberRow
                label={t('scene3d.dof.focusDistance')}
                testId="scene3d-dof-focus"
                keyframeToggle={renderKeyframeToggle?.('cameraFocusDistance', camera.dof.focusDistance)}
                value={camera.dof.focusDistance}
                min={1}
                step={10}
                {...field<number>((focusDistance, preview) => onCameraChange({ ...camera, dof: { ...camera.dof, focusDistance } }, preview))}
              />
              <CameraNumberRow
                label={t('scene3d.dof.aperture')}
                testId="scene3d-dof-aperture"
                keyframeToggle={renderKeyframeToggle?.('cameraAperture', camera.dof.aperture)}
                value={camera.dof.aperture}
                min={0}
                step={1}
                {...field<number>((aperture, preview) => onCameraChange({ ...camera, dof: { ...camera.dof, aperture } }, preview))}
              />
              <CameraNumberRow
                label={t('scene3d.dof.blurLevel')}
                testId="scene3d-dof-blur"
                keyframeToggle={renderKeyframeToggle?.('cameraBlurLevel', camera.dof.blurLevel)}
                value={camera.dof.blurLevel}
                min={0}
                step={0.1}
                {...field<number>((blurLevel, preview) => onCameraChange({ ...camera, dof: { ...camera.dof, blurLevel } }, preview))}
              />
              <CameraNumberRow
                label={t('scene3d.dof.fStop')}
                testId="scene3d-dof-fstop"
                value={camera.dof.fStop}
                min={0.1}
                step={0.1}
                {...field<number>((fStop, preview) => onCameraChange({ ...camera, dof: { ...camera.dof, fStop } }, preview))}
              />
            </div>
          ) : null}
        </section>
      ) : null}
    </div>
  )
}
