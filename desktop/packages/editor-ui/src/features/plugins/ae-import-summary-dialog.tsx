import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, CheckCircle2, Film, X } from 'lucide-react'
import { ScrollArea } from '@/components/ui/scroll-area'
import type { AeImportReport } from './wasm-ae-types'

export interface AeImportSummaryDialogProps {
  readonly open: boolean
  readonly report: AeImportReport | null
  readonly onConfirm?: () => void
  readonly onClose: () => void
}

/**
 * Post-import summary dialog for compositions exported via `scripts/ae-export-bridge.jsx`.
 * Displays imported composition, 2D/3D layer, mask, 3D camera, 3D light, keyframe, and
 * expression counts alongside an explicit warning list for unsupported third-party AE plugins.
 */
export const AeImportSummaryDialog = memo(function AeImportSummaryDialog({
  open,
  report,
  onConfirm,
  onClose,
}: AeImportSummaryDialogProps) {
  const { t } = useTranslation()

  if (!open || !report) return null

  const extraWarnings = report.warnings.filter((w) => w.code !== 'unsupported_ae_effect')
  const hasWarnings = report.unsupportedEffects.length > 0 || extraWarnings.length > 0

  const statCards: ReadonlyArray<{ readonly key: string; readonly label: string; readonly value: number }> = [
    { key: 'comps', label: t('wasmAe.aeImportDialog.statComps'), value: report.compositionsImported },
    { key: 'layers', label: t('wasmAe.aeImportDialog.statLayers'), value: report.layersImported },
    { key: 'layers3d', label: t('wasmAe.aeImportDialog.statLayers3d'), value: report.layers3d },
    { key: 'cameras', label: t('wasmAe.aeImportDialog.statCameras'), value: report.camerasImported },
    { key: 'lights', label: t('wasmAe.aeImportDialog.statLights'), value: report.lightsImported },
    { key: 'masks', label: t('wasmAe.aeImportDialog.statMasks'), value: report.masksImported },
    { key: 'keyframes', label: t('wasmAe.aeImportDialog.statKeyframes'), value: report.keyframesImported },
    {
      key: 'expressions',
      label: t('wasmAe.aeImportDialog.statExpressions'),
      value: report.expressionsImported + report.expressionControlsImported,
    },
  ]

  return (
    <div
      role="dialog"
      aria-label={t('wasmAe.aeImportDialog.title')}
      data-ae-import-dialog="true"
      className="flex w-[540px] max-w-full flex-col gap-3 rounded-lg border border-border bg-background p-4 text-xs shadow-xl"
    >
      <div className="flex items-start justify-between gap-2 border-b border-border/60 pb-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <Film className="h-4 w-4 shrink-0 text-sky-400" />
            <h3 className="truncate text-sm font-semibold text-foreground">
              {t('wasmAe.aeImportDialog.title')}
            </h3>
          </div>
          <p className="mt-0.5 truncate text-[11px] text-muted-foreground">
            {t('wasmAe.aeImportDialog.subtitle', {
              project: report.projectName,
              aeVersion: report.afterEffectsVersion || 'AE',
            })}
          </p>
        </div>
        <button
          type="button"
          aria-label={t('wasmAe.aeImportDialog.close')}
          onClick={onClose}
          className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="grid grid-cols-4 gap-2" data-ae-import-counts="true">
        {statCards.map((stat) => (
          <div
            key={stat.key}
            data-ae-stat={stat.key}
            className="flex flex-col rounded border border-border/60 bg-muted/25 px-2.5 py-2"
          >
            <span className="text-base font-semibold tabular-nums text-foreground">
              {stat.value}
            </span>
            <span className="text-[10px] text-muted-foreground">{stat.label}</span>
          </div>
        ))}
      </div>

      <div className="text-[11px] text-muted-foreground">
        {t('wasmAe.aeImportDialog.layerBreakdown', {
          text: report.textLayers,
          shape: report.shapeLayers,
          nulls: report.nullLayers,
          adjustments: report.adjustmentLayers,
        })}
      </div>

      {!hasWarnings ? (
        <div
          data-ae-import-clean="true"
          className="flex items-center gap-2 rounded border border-emerald-500/30 bg-emerald-950/25 px-2.5 py-2 text-[11px] text-emerald-200"
        >
          <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
          <span>{t('wasmAe.aeImportDialog.noWarnings')}</span>
        </div>
      ) : (
        <div className="flex flex-col gap-1.5" data-ae-unsupported-effects="true">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold text-amber-300">
            <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-400" />
            <span>
              {t('wasmAe.aeImportDialog.unsupportedHeading', {
                count: report.unsupportedEffects.length + extraWarnings.length,
              })}
            </span>
          </div>
          <ScrollArea className="max-h-[180px] rounded border border-amber-500/30 bg-amber-950/20 p-2">
            <ul className="flex flex-col gap-1.5 text-[11px]">
              {report.unsupportedEffects.map((fx, idx) => (
                <li
                  key={`${fx.layerId}-${fx.matchName}-${idx}`}
                  className="flex flex-col rounded bg-background/40 px-2 py-1"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-medium text-amber-100">{fx.effectName}</span>
                    <span className="font-mono text-[10px] text-amber-300/80">{fx.matchName}</span>
                  </div>
                  <span className="text-[10px] text-muted-foreground">
                    {t('wasmAe.aeImportDialog.effectLocation', {
                      layer: fx.layerName,
                      comp: fx.compName,
                    })}
                  </span>
                </li>
              ))}
              {extraWarnings.map((warn, idx) => (
                <li
                  key={`${warn.code}-${idx}`}
                  className="rounded bg-background/40 px-2 py-1 text-[10px] text-amber-200"
                >
                  {warn.message}
                </li>
              ))}
            </ul>
          </ScrollArea>
        </div>
      )}

      <div className="flex items-center justify-end gap-2 border-t border-border/60 pt-2">
        <button
          type="button"
          data-ae-import-close="true"
          onClick={onClose}
          className="h-7 rounded border border-border bg-muted/40 px-3 text-[11px] font-medium text-foreground hover:bg-muted"
        >
          {t('wasmAe.aeImportDialog.close')}
        </button>
        {onConfirm && (
          <button
            type="button"
            data-ae-import-confirm="true"
            onClick={onConfirm}
            className="h-7 rounded bg-sky-600 px-3 text-[11px] font-semibold text-white hover:bg-sky-500"
          >
            {t('wasmAe.aeImportDialog.openProject')}
          </button>
        )}
      </div>
    </div>
  )
})
