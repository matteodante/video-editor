import { memo, useCallback, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { FileUp, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  parseCubeLut,
  resampleCubeLut,
  encodeLutData,
} from '@/infrastructure/gpu-effects/lut/cube-lut'
import { KeyframeToggle } from '@/features/effects/deps/keyframes-contract'
import { KeyedField } from '@/features/effects/deps/timeline-contract'
import { PropertyRow, SliderInput } from '@/shared/ui/property-controls'
import { createLogger } from '@/shared/logging/logger'
import { readNativeTextFile } from '@/studio/desktop/bridge'
import { getEffectDefinitionName } from '@/features/effects/utils/effect-i18n'
import { EffectPanelHeaderRow } from './effect-panel-header-actions'
import { ParamResetButton } from './param-reset-button'
import type { GpuKeyframePanelProps, GpuParamUpdates } from './panel-props'

const logger = createLogger('GpuLutPanel')

const MAX_EMBEDDED_LUT_SIZE = 33

interface GpuLutPanelProps extends GpuKeyframePanelProps {
  onParamsBatchChange: (effectId: string, updates: GpuParamUpdates) => void
}

export const GpuLutPanel = memo(function GpuLutPanel({
  itemIds,
  effect,
  gpuEffect,
  definition,
  getKeyframeProperty,
  onParamChange,
  onParamLiveChange,
  onParamsBatchChange,
  onReset,
  onToggle,
  onRemove,
  onMove,
  canMoveUp,
  canMoveDown,
}: GpuLutPanelProps) {
  const { t } = useTranslation()
  const [importError, setImportError] = useState<string | null>(null)
  const [collapsed, setCollapsed] = useState(false)

  const lutName = typeof gpuEffect.params.lutName === 'string' ? gpuEffect.params.lutName : ''
  const hasLut = typeof gpuEffect.params.lutData === 'string' && gpuEffect.params.lutData.length > 0
  const intensityParam = definition.params.intensity
  const intensityDefault = typeof intensityParam?.default === 'number' ? intensityParam.default : 1
  const intensity =
    typeof gpuEffect.params.intensity === 'number' ? gpuEffect.params.intensity : intensityDefault
  const lutParamKeys = ['lutName', 'lutSize', 'lutData'] as const
  const lutIsDefault = lutParamKeys.every(
    (key) =>
      (gpuEffect.params[key] ?? definition.params[key]?.default) ===
      definition.params[key]?.default,
  )
  const isDefault = lutIsDefault && intensity === intensityDefault
  const fileLabel = t('effects.lut.file')
  const resetFileLabel = `${t('effects.panel.resetToDefaults')}: ${fileLabel}`

  const handleImport = useCallback(async () => {
    const applyCubeText = (fileName: string, text: string) => {
      const parsed = resampleCubeLut(parseCubeLut(text), MAX_EMBEDDED_LUT_SIZE)
      onParamsBatchChange(effect.id, {
        lutName: parsed.title ?? fileName.replace(/\.cube$/i, ''),
        lutSize: String(parsed.size),
        lutData: encodeLutData(parsed.data),
      })
      setImportError(null)
    }

    const nativeFiles = typeof window !== 'undefined' ? window.editorHost?.files : undefined
    if (nativeFiles) {
      let pickedPath: string | null
      try {
        pickedPath = await nativeFiles.pickOpenFile({
          filters: [{ name: '3D LUT', extensions: ['cube'] }],
        })
      } catch {
        return
      }
      if (!pickedPath) return

      try {
        const text = await readNativeTextFile(pickedPath)
        const fileName = pickedPath.split(/[/\\]/).pop() ?? pickedPath
        applyCubeText(fileName, text)
      } catch (error) {
        logger.warn('Failed to import .cube LUT:', error)
        setImportError(t('effects.lut.importFailed'))
      }
      return
    }

    if (typeof window.showOpenFilePicker !== 'function') {
      setImportError(t('effects.lut.unsupportedBrowser'))
      return
    }

    let handles: FileSystemFileHandle[]
    try {
      handles = await window.showOpenFilePicker({
        multiple: false,
        types: [
          {
            description: '3D LUT',
            accept: { 'application/octet-stream': ['.cube'] },
          },
        ],
      })
    } catch {
      return
    }

    const handle = handles[0]
    if (!handle) return

    try {
      const file = await handle.getFile()
      applyCubeText(file.name, await file.text())
    } catch (error) {
      logger.warn('Failed to import .cube LUT:', error)
      setImportError(t('effects.lut.importFailed'))
    }
  }, [effect.id, onParamsBatchChange, t])

  const keyframeProperty = getKeyframeProperty(effect.id, 'intensity')

  return (
    <div className="space-y-0">
      <EffectPanelHeaderRow
        label={getEffectDefinitionName(t, definition)}
        effectId={effect.id}
        enabled={effect.enabled}
        isDefault={isDefault}
        onReset={onReset}
        onToggle={onToggle}
        onRemove={onRemove}
        onMove={onMove}
        canMoveUp={canMoveUp}
        canMoveDown={canMoveDown}
        collapsed={collapsed}
        onToggleCollapsed={() => setCollapsed((value) => !value)}
      />

      {collapsed ? null : (
        <div className="px-2 py-1.5 space-y-0.5">
          <PropertyRow
            label={t('effects.lut.file')}
            className={!effect.enabled ? 'opacity-50' : undefined}
          >
            <div className="flex items-center gap-1 min-w-0 w-full">
              <Button
                variant="outline"
                size="sm"
                className="h-6 flex-1 min-w-0 justify-start gap-1.5 text-xs"
                onClick={() => void handleImport()}
                disabled={!effect.enabled}
                title={t('effects.lut.importTooltip')}
              >
                <FileUp className="w-3 h-3 flex-shrink-0" />
                <span className="truncate">
                  {hasLut && lutName ? lutName : t('effects.lut.import')}
                </span>
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="h-6 w-6 flex-shrink-0 text-muted-foreground hover:text-foreground"
                onClick={() =>
                  onParamsBatchChange(effect.id, {
                    lutName: definition.params.lutName?.default ?? '',
                    lutSize: definition.params.lutSize?.default ?? '0',
                    lutData: definition.params.lutData?.default ?? '',
                  })
                }
                title={resetFileLabel}
                aria-label={resetFileLabel}
                disabled={lutIsDefault}
              >
                <RotateCcw className="h-3 w-3" />
              </Button>
            </div>
          </PropertyRow>
          {importError && (
            <div className="pb-1 text-[11px] text-destructive">{importError}</div>
          )}

          <PropertyRow
            label={t('effects.lut.intensity')}
            className={!effect.enabled ? 'opacity-50' : undefined}
          >
            <KeyedField itemIds={itemIds} property={keyframeProperty}>
              <SliderInput
                value={intensity}
                onChange={(v) => onParamChange(effect.id, 'intensity', v)}
                onLiveChange={(v) => onParamLiveChange(effect.id, 'intensity', v)}
                min={0}
                max={1}
                step={0.01}
                disabled={!effect.enabled}
                className="flex-1 min-w-0"
              />
              {keyframeProperty ? (
                <KeyframeToggle
                  itemIds={itemIds}
                  property={keyframeProperty}
                  currentValue={intensity}
                  disabled={!effect.enabled}
                />
              ) : null}
              {intensityParam ? (
                <ParamResetButton
                  effectId={effect.id}
                  paramKey="intensity"
                  label={t('effects.lut.intensity')}
                  value={intensity}
                  defaultValue={intensityParam.default}
                  onParamChange={onParamChange}
                />
              ) : null}
            </KeyedField>
          </PropertyRow>
        </div>
      )}
    </div>
  )
})
