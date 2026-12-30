import { sceneNumber } from './scene-number'
import { useTranslation } from 'react-i18next'
import { DraftNumberField } from '@/shared/ui/property-controls'
import {
  createDefaultLayerMaterial3D,
  normalizeLayerMaterial3D,
  type LayerMaterial3DState,
} from './types'
import { useLastSetting } from './use-last-setting'

export interface LayerMaterialInspectorProps {
  /** The layer the material belongs to. */
  scope: string
  material: LayerMaterial3DState | null
  onChange: (next: LayerMaterial3DState | null, preview?: boolean) => void
}

export function LayerMaterialInspector({ scope, material, onChange }: LayerMaterialInspectorProps) {
  const { t } = useTranslation()
  const lastMaterial = useLastSetting('material', material, scope, createDefaultLayerMaterial3D)
  const enabled = material !== null

  const patch = (partial: Partial<LayerMaterial3DState>, preview?: boolean) => {
    const base = material ?? createDefaultLayerMaterial3D()
    onChange(normalizeLayerMaterial3D({ ...base, ...partial }), preview)
  }

  return (
    <section
      data-testid="scene3d-layer-material-inspector"
      className="flex flex-col gap-2 rounded border border-border/60 p-2.5 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-semibold text-foreground">{t('scene3dLights.material.title')}</h3>
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            data-testid="layer-material-enabled-toggle"
            checked={enabled}
            onChange={(e) => onChange(e.target.checked ? lastMaterial() : null)}
          />
          <span>{t('scene3dLights.material.enable')}</span>
        </label>
      </div>

      {material ? (
        <div className="flex flex-col gap-1.5">
          <label className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
            <span>{t('scene3dLights.material.acceptsLights')}</span>
            <input
              type="checkbox"
              data-testid="layer-material-accepts-lights"
              checked={material.acceptsLights}
              onChange={(e) => patch({ acceptsLights: e.target.checked })}
            />
          </label>

          <label className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
            <span>{t('scene3dLights.material.castsShadows')}</span>
            <input
              type="checkbox"
              data-testid="layer-material-casts-shadows"
              checked={material.castsShadows}
              onChange={(e) => patch({ castsShadows: e.target.checked })}
            />
          </label>

          <label className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
            <span>{t('scene3dLights.material.receivesShadows')}</span>
            <input
              type="checkbox"
              data-testid="layer-material-receives-shadows"
              checked={material.receivesShadows}
              onChange={(e) => patch({ receivesShadows: e.target.checked })}
            />
          </label>

          {material.receivesShadows ? (
            <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
              <span className="text-[11px] text-muted-foreground">
                {t('scene3dLights.material.shadowStrength')}
              </span>
              <DraftNumberField
                min={0}
                max={100}
                step={5}
                data-testid="layer-material-shadow-strength"
                value={Math.round(material.shadowStrength * 100)}
                {...sceneNumber((v, preview) => patch({ shadowStrength: v / 100 }, preview))}
                className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
              />
            </label>
          ) : null}

          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.material.metallic')}
            </span>
            <DraftNumberField
              min={0}
              max={1}
              step={0.05}
              data-testid="layer-material-metallic"
              value={Number(material.metallic.toFixed(2))}
              {...sceneNumber((v, preview) => patch({ metallic: v }, preview))}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>

          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.material.roughness')}
            </span>
            <DraftNumberField
              min={0.04}
              max={1}
              step={0.05}
              data-testid="layer-material-roughness"
              value={Number(material.roughness.toFixed(2))}
              {...sceneNumber((v, preview) => patch({ roughness: v }, preview))}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>

          <label className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-1.5">
            <span className="text-[11px] text-muted-foreground">
              {t('scene3dLights.material.reflection')}
            </span>
            <DraftNumberField
              min={0}
              max={4}
              step={0.1}
              data-testid="layer-material-reflection"
              value={Number(material.reflection.toFixed(2))}
              {...sceneNumber((v, preview) => patch({ reflection: v }, preview))}
              className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
            />
          </label>
        </div>
      ) : null}
    </section>
  )
}
