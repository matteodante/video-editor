import { useTranslation } from 'react-i18next'
import {
  GLTF_IBL_MAX,
  GLTF_SCALE_MAX,
  GLTF_SCALE_MIN,
  hexToRgbUnit,
  normalizeGltfModel,
  rgbUnitToHex,
  type GltfModelState,
} from './types'

export interface GltfMaterialPanelProps {
  model: GltfModelState
  onChange: (next: GltfModelState) => void
}

export function GltfMaterialPanel({ model, onChange }: GltfMaterialPanelProps) {
  const { t } = useTranslation()
  const patch = (partial: Partial<GltfModelState>) =>
    onChange(normalizeGltfModel({ ...model, ...partial }))

  const previewMetallic = model.metallicOverride ?? 0.25
  const previewRoughness = model.roughnessOverride ?? 0.45
  const baseHex = rgbUnitToHex(model.baseColorTint)
  const highlightStop = Math.round(12 + previewRoughness * 42)
  const highlightAlpha = Number(
    Math.min(0.95, 0.25 + (1 - previewRoughness) * 0.55 + previewMetallic * 0.2).toFixed(2),
  )

  return (
    <section
      data-testid="scene3d-gltf-panel"
      className="flex flex-col gap-2.5 rounded border border-border/60 p-2.5 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-semibold text-foreground">{t('scene3dLights.gltf.title')}</h3>
        <div
          data-testid="gltf-pbr-preview-swatch"
          aria-label={t('scene3dLights.gltf.pbrPreview')}
          className="h-7 w-7 rounded-full border border-border"
          style={{
            background: `radial-gradient(circle at 32% 30%, rgba(255,255,255,${highlightAlpha}) 0%, ${baseHex} ${highlightStop}%, #11151d 100%)`,
          }}
        />
      </div>

      <label className="grid grid-cols-[118px_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">{t('scene3dLights.gltf.scale')}</span>
        <input
          type="number"
          min={GLTF_SCALE_MIN}
          max={GLTF_SCALE_MAX}
          step={0.1}
          data-testid="gltf-scale-input"
          value={Number(model.scale.toFixed(4))}
          onChange={(e) => {
            const v = Number(e.target.value)
            if (Number.isFinite(v)) patch({ scale: v })
          }}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
        />
      </label>

      <label className="grid grid-cols-[118px_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.gltf.iblIntensity')}
        </span>
        <input
          type="number"
          min={0}
          max={GLTF_IBL_MAX}
          step={0.05}
          data-testid="gltf-ibl-intensity"
          value={Number(model.iblIntensity.toFixed(2))}
          onChange={(e) => {
            const v = Number(e.target.value)
            if (Number.isFinite(v)) patch({ iblIntensity: v })
          }}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums"
        />
      </label>

      <div className="grid grid-cols-[118px_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.gltf.baseColorTint')}
        </span>
        <input
          type="color"
          data-testid="gltf-tint-color"
          value={baseHex}
          onChange={(e) => {
            const [r, g, b] = hexToRgbUnit(e.target.value)
            patch({ baseColorTint: [r, g, b, model.baseColorTint[3]] })
          }}
          className="h-6 w-10 cursor-pointer rounded border border-border bg-background p-0.5"
        />
      </div>

      <div className="grid grid-cols-[118px_auto_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.material.metallic')}
        </span>
        <input
          type="checkbox"
          data-testid="gltf-metallic-override-toggle"
          checked={model.metallicOverride !== null}
          onChange={(e) => patch({ metallicOverride: e.target.checked ? 0.5 : null })}
        />
        <input
          type="number"
          min={0}
          max={1}
          step={0.05}
          disabled={model.metallicOverride === null}
          data-testid="gltf-metallic-input"
          value={Number((model.metallicOverride ?? 0).toFixed(2))}
          onChange={(e) => {
            const v = Number(e.target.value)
            if (Number.isFinite(v)) patch({ metallicOverride: v })
          }}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums disabled:opacity-50"
        />
      </div>

      <div className="grid grid-cols-[118px_auto_1fr] items-center gap-1.5">
        <span className="text-[11px] text-muted-foreground">
          {t('scene3dLights.material.roughness')}
        </span>
        <input
          type="checkbox"
          data-testid="gltf-roughness-override-toggle"
          checked={model.roughnessOverride !== null}
          onChange={(e) => patch({ roughnessOverride: e.target.checked ? 0.4 : null })}
        />
        <input
          type="number"
          min={0.04}
          max={1}
          step={0.05}
          disabled={model.roughnessOverride === null}
          data-testid="gltf-roughness-input"
          value={Number((model.roughnessOverride ?? 0.5).toFixed(2))}
          onChange={(e) => {
            const v = Number(e.target.value)
            if (Number.isFinite(v)) patch({ roughnessOverride: v })
          }}
          className="h-6 rounded border border-border bg-background px-1.5 text-[11px] tabular-nums disabled:opacity-50"
        />
      </div>

      <div className="flex items-center gap-4 border-t border-border/50 pt-2">
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            data-testid="gltf-casts-shadows"
            checked={model.castsShadows}
            onChange={(e) => patch({ castsShadows: e.target.checked })}
          />
          <span>{t('scene3dLights.gltf.castsShadows')}</span>
        </label>
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            data-testid="gltf-receives-shadows"
            checked={model.receivesShadows}
            onChange={(e) => patch({ receivesShadows: e.target.checked })}
          />
          <span>{t('scene3dLights.gltf.receivesShadows')}</span>
        </label>
      </div>
    </section>
  )
}
