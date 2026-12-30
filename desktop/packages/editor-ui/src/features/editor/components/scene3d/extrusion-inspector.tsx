import { sceneNumber } from './scene-number'
import { useTranslation } from 'react-i18next'
import { DraftNumberField, UnitColorField } from '@/shared/ui/property-controls'
import {
  EXTRUSION_BEVEL_STYLES,
  EXTRUSION_DIRECTIONS,
  createDefaultExtrusion,
  normalizeExtrusion,
  type ExtrusionBevelStyle,
  type ExtrusionDirection,
  type ExtrusionMaterialState,
  type ExtrusionSettingsState,
} from './types'
import { useLastSetting } from './use-last-setting'

export interface ExtrusionInspectorProps {
  /** The layer the settings belong to. */
  scope: string
  extrusion: ExtrusionSettingsState | null
  onChange: (next: ExtrusionSettingsState | null, preview?: boolean) => void
}

function MaterialEditorSection({
  title,
  testIdPrefix,
  material,
  onChange,
}: {
  title: string
  testIdPrefix: string
  material: ExtrusionMaterialState
  onChange: (next: ExtrusionMaterialState, preview?: boolean) => void
}) {
  const { t } = useTranslation()
  return (
    <div
      data-testid={`${testIdPrefix}-section`}
      className="flex flex-col gap-1.5 rounded border border-border/50 bg-background/40 p-2"
    >
      <div className="text-[11px] font-medium text-foreground">{title}</div>
      <div className="grid grid-cols-[72px_minmax(0,1fr)] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.material.baseColor')}
        </span>
        <UnitColorField
          data-testid={`${testIdPrefix}-color`}
          color={material.baseColor}
          onChange={(rgb) => onChange({ ...material, baseColor: [...rgb, material.baseColor[3]] })}
        />
      </div>
      <label className="grid grid-cols-[96px_minmax(0,1fr)] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.material.metallic')}
        </span>
        <DraftNumberField
          min={0}
          max={1}
          step={0.05}
          data-testid={`${testIdPrefix}-metallic`}
          value={Number(material.metallic.toFixed(2))}
          {...sceneNumber((v, preview) => onChange({ ...material, metallic: v }, preview))}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
        />
      </label>
      <label className="grid grid-cols-[96px_minmax(0,1fr)] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.material.roughness')}
        </span>
        <DraftNumberField
          min={0.04}
          max={1}
          step={0.05}
          data-testid={`${testIdPrefix}-roughness`}
          value={Number(material.roughness.toFixed(2))}
          {...sceneNumber((v, preview) => onChange({ ...material, roughness: v }, preview))}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
        />
      </label>
    </div>
  )
}

export function ExtrusionInspector({ scope, extrusion, onChange }: ExtrusionInspectorProps) {
  const { t } = useTranslation()
  const lastExtrusion = useLastSetting('extrusion', extrusion, scope, createDefaultExtrusion)
  const enabled = extrusion !== null

  const patch = (partial: Partial<ExtrusionSettingsState>, preview?: boolean) => {
    const base = extrusion ?? createDefaultExtrusion()
    onChange(normalizeExtrusion({ ...base, ...partial }), preview)
  }

  return (
    <section
      data-testid="scene3d-extrusion-inspector"
      className="flex flex-col gap-2.5 rounded border border-border/60 p-2.5 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-semibold text-foreground">{t('scene3dLights.extrusion.title')}</h3>
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            data-testid="extrusion-enabled-toggle"
            checked={enabled}
            onChange={(e) => onChange(e.target.checked ? lastExtrusion() : null)}
          />
          <span>{t('scene3dLights.extrusion.enable')}</span>
        </label>
      </div>

      {extrusion ? (
        <>
          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.extrusion.depth')}
            </span>
            <DraftNumberField
              min={0}
              step={2}
              data-testid="extrusion-depth-input"
              value={Number(extrusion.depth.toFixed(1))}
              {...sceneNumber((v, preview) => patch({ depth: v }, preview))}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>

          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.extrusion.direction')}
            </span>
            <select
              data-testid="extrusion-direction"
              value={extrusion.direction}
              onChange={(e) => patch({ direction: e.target.value as ExtrusionDirection })}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
            >
              {EXTRUSION_DIRECTIONS.map((dir) => (
                <option key={dir} value={dir}>
                  {t(`scene3dLights.extrusion.directions.${dir}`)}
                </option>
              ))}
            </select>
          </label>

          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.extrusion.bevelStyle')}
            </span>
            <select
              data-testid="extrusion-bevel-style"
              value={extrusion.bevelStyle}
              onChange={(e) => patch({ bevelStyle: e.target.value as ExtrusionBevelStyle })}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px]"
            >
              {EXTRUSION_BEVEL_STYLES.map((style) => (
                <option key={style} value={style}>
                  {t(`scene3dLights.extrusion.bevelStyles.${style}`)}
                </option>
              ))}
            </select>
          </label>

          {extrusion.bevelStyle !== 'none' ? (
            <>
              <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                <span className="text-[11px] text-muted-foreground">
                  {t('scene3dLights.extrusion.bevelDepth')}
                </span>
                <DraftNumberField
                  min={0}
                  step={0.5}
                  data-testid="extrusion-bevel-depth"
                  value={Number(extrusion.bevelDepth.toFixed(1))}
                  {...sceneNumber((v, preview) => patch({ bevelDepth: v }, preview))}
                  className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                />
              </label>

              {extrusion.bevelStyle === 'concave' || extrusion.bevelStyle === 'convex' ? (
                <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
                  <span className="text-[11px] text-muted-foreground">
                    {t('scene3dLights.extrusion.bevelSegments')}
                  </span>
                  <DraftNumberField
                    min={1}
                    max={16}
                    step={1}
                    data-testid="extrusion-bevel-segments"
                    value={extrusion.bevelSegments}
                    {...sceneNumber((v, preview) => patch({ bevelSegments: v }, preview))}
                    className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
                  />
                </label>
              ) : null}
            </>
          ) : null}

          <div className="flex flex-col gap-2 pt-1">
            <MaterialEditorSection
              title={t('scene3dLights.extrusion.frontMaterial')}
              testIdPrefix="extrusion-front"
              material={extrusion.frontMaterial}
              onChange={(frontMaterial, preview) => patch({ frontMaterial }, preview)}
            />
            <MaterialEditorSection
              title={t('scene3dLights.extrusion.bevelMaterial')}
              testIdPrefix="extrusion-bevel"
              material={extrusion.bevelMaterial}
              onChange={(bevelMaterial, preview) => patch({ bevelMaterial }, preview)}
            />
            <MaterialEditorSection
              title={t('scene3dLights.extrusion.sideMaterial')}
              testIdPrefix="extrusion-side"
              material={extrusion.sideMaterial}
              onChange={(sideMaterial, preview) => patch({ sideMaterial }, preview)}
            />
          </div>
        </>
      ) : null}
    </section>
  )
}
