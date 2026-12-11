import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { usePuppetWarpStore } from './puppet-store'
import {
  LIQUIFY_BRUSHES,
  PUPPET_PIN_KINDS,
  type BezierHandleKey,
  type LiquifyBrushKind,
  type PuppetPinKind,
  type WarpToolMode,
} from './puppet-types'

export interface WarpInspectorProps {
  onClose?: () => void
}

const TOOL_MODES: readonly WarpToolMode[] = ['puppet', 'mesh-warp', 'bezier-warp', 'liquify']

const BEZIER_CORNERS: readonly BezierHandleKey[] = [
  'topLeft',
  'topRight',
  'bottomRight',
  'bottomLeft',
]

export const WarpInspector = memo(function WarpInspector({ onClose }: WarpInspectorProps) {
  const { t } = useTranslation()
  const isActive = usePuppetWarpStore((s) => s.isActive)
  const toolMode = usePuppetWarpStore((s) => s.toolMode)
  const activePinKind = usePuppetWarpStore((s) => s.activePinKind)
  const selectedPinId = usePuppetWarpStore((s) => s.selectedPinId)
  const pins = usePuppetWarpStore((s) => s.pins)
  const meshSettings = usePuppetWarpStore((s) => s.meshSettings)
  const meshWarpGrid = usePuppetWarpStore((s) => s.meshWarpGrid)
  const bezierWarp = usePuppetWarpStore((s) => s.bezierWarp)
  const liquifySettings = usePuppetWarpStore((s) => s.liquifySettings)
  const liquifyStrokes = usePuppetWarpStore((s) => s.liquifyStrokes)

  const setToolMode = usePuppetWarpStore((s) => s.setToolMode)
  const setActivePinKind = usePuppetWarpStore((s) => s.setActivePinKind)
  const selectPin = usePuppetWarpStore((s) => s.selectPin)
  const updatePin = usePuppetWarpStore((s) => s.updatePin)
  const removePin = usePuppetWarpStore((s) => s.removePin)
  const resetPins = usePuppetWarpStore((s) => s.resetPins)
  const setMeshSettings = usePuppetWarpStore((s) => s.setMeshSettings)
  const setMeshWarpSize = usePuppetWarpStore((s) => s.setMeshWarpSize)
  const resetMeshWarp = usePuppetWarpStore((s) => s.resetMeshWarp)
  const setBezierHandle = usePuppetWarpStore((s) => s.setBezierHandle)
  const resetBezierWarp = usePuppetWarpStore((s) => s.resetBezierWarp)
  const setLiquifyBrush = usePuppetWarpStore((s) => s.setLiquifyBrush)
  const setLiquifySettings = usePuppetWarpStore((s) => s.setLiquifySettings)
  const reconstructLiquify = usePuppetWarpStore((s) => s.reconstructLiquify)
  const stopSession = usePuppetWarpStore((s) => s.stopSession)

  if (!isActive) return null

  const modeLabelKey: Record<WarpToolMode, string> = {
    puppet: 'puppet.tabs.puppet',
    'mesh-warp': 'puppet.tabs.meshWarp',
    'bezier-warp': 'puppet.tabs.bezierWarp',
    liquify: 'puppet.tabs.liquify',
  }

  const pinKindLabelKey: Record<PuppetPinKind, string> = {
    position: 'puppet.pinKinds.position',
    bend: 'puppet.pinKinds.bend',
    starch: 'puppet.pinKinds.starch',
    overlap: 'puppet.pinKinds.overlap',
  }

  const brushLabelKey: Record<LiquifyBrushKind, string> = {
    push: 'puppet.liquify.brushes.push',
    bloat: 'puppet.liquify.brushes.bloat',
    pucker: 'puppet.liquify.brushes.pucker',
    'twirl-cw': 'puppet.liquify.brushes.twirlCw',
    'twirl-ccw': 'puppet.liquify.brushes.twirlCcw',
    reconstruct: 'puppet.liquify.brushes.reconstruct',
  }

  const selectedPin = pins.find((p) => p.id === selectedPinId) ?? null

  const handleClose = () => {
    stopSession()
    onClose?.()
  }

  return (
    <section
      data-testid="warp-inspector"
      aria-label={t('puppet.title')}
      className="flex flex-col gap-3 rounded-md border border-border bg-background/95 p-3 text-xs shadow-lg backdrop-blur"
    >
      <header className="flex items-center justify-between gap-2">
        <span className="font-semibold text-foreground">{t('puppet.title')}</span>
        <button
          type="button"
          data-testid="warp-inspector-close"
          className="rounded border border-border px-2 py-0.5 text-muted-foreground hover:bg-muted"
          onClick={handleClose}
        >
          {t('puppet.actions.done')}
        </button>
      </header>

      <div className="flex flex-wrap gap-1" role="tablist" aria-label={t('puppet.modeLabel')}>
        {TOOL_MODES.map((m) => (
          <button
            key={m}
            type="button"
            role="tab"
            data-testid={`warp-tab-${m}`}
            aria-selected={toolMode === m}
            className={`rounded px-2 py-1 transition-colors ${
              toolMode === m
                ? 'bg-amber-500/20 text-amber-300 ring-1 ring-amber-500/60'
                : 'text-muted-foreground hover:bg-muted'
            }`}
            onClick={() => setToolMode(m)}
          >
            {t(modeLabelKey[m])}
          </button>
        ))}
      </div>

      {toolMode === 'puppet' && (
        <div className="flex flex-col gap-2.5" data-testid="warp-section-puppet">
          <div className="flex flex-wrap items-center gap-1" role="group" aria-label={t('puppet.pinToolLabel')}>
            {PUPPET_PIN_KINDS.map((kind) => (
              <button
                key={kind}
                type="button"
                data-testid={`puppet-pin-kind-${kind}`}
                aria-pressed={activePinKind === kind}
                className={`rounded px-2 py-0.5 ${
                  activePinKind === kind
                    ? 'bg-cyan-500/20 text-cyan-300 ring-1 ring-cyan-500/60'
                    : 'text-muted-foreground hover:bg-muted'
                }`}
                onClick={() => setActivePinKind(kind)}
              >
                {t(pinKindLabelKey[kind])}
              </button>
            ))}
          </div>

          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.mesh.density')}: {meshSettings.density}
              </span>
              <input
                type="range"
                data-testid="puppet-mesh-density"
                min={2}
                max={64}
                step={1}
                value={meshSettings.density}
                onChange={(e) => setMeshSettings({ density: Number(e.target.value) })}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.mesh.expansion')}: {meshSettings.expansionPx}px
              </span>
              <input
                type="range"
                data-testid="puppet-mesh-expansion"
                min={0}
                max={32}
                step={0.5}
                value={meshSettings.expansionPx}
                onChange={(e) => setMeshSettings({ expansionPx: Number(e.target.value) })}
              />
            </label>
          </div>

          <div className="flex items-center justify-between gap-2">
            <label className="flex items-center gap-1.5 text-muted-foreground">
              <input
                type="checkbox"
                data-testid="puppet-show-mesh"
                checked={meshSettings.showMesh}
                onChange={(e) => setMeshSettings({ showMesh: e.target.checked })}
              />
              <span>{t('puppet.mesh.showOverlay')}</span>
            </label>
            <button
              type="button"
              data-testid="puppet-reset-pins"
              className="rounded border border-border px-2 py-0.5 hover:bg-muted"
              onClick={resetPins}
            >
              {t('puppet.actions.reset')}
            </button>
          </div>

          <div className="flex flex-col gap-1">
            <span className="font-medium text-muted-foreground">
              {t('puppet.pinListTitle', { count: pins.length })}
            </span>
            {pins.length === 0 ? (
              <p className="text-muted-foreground/80">{t('puppet.emptyPinsHint')}</p>
            ) : (
              <ul className="flex max-h-36 flex-col gap-1 overflow-y-auto">
                {pins.map((pin) => (
                  <li
                    key={pin.id}
                    className={`flex items-center justify-between rounded px-2 py-1 ${
                      pin.id === selectedPinId ? 'bg-muted' : 'hover:bg-muted/50'
                    }`}
                  >
                    <button
                      type="button"
                      className="flex-1 text-left"
                      onClick={() => selectPin(pin.id)}
                    >
                      <span className="font-medium text-foreground">{pin.name}</span>{' '}
                      <span className="text-muted-foreground">({t(pinKindLabelKey[pin.kind])})</span>
                    </button>
                    <button
                      type="button"
                      data-testid={`puppet-delete-${pin.id}`}
                      className="rounded px-1.5 text-muted-foreground hover:text-destructive"
                      onClick={() => removePin(pin.id)}
                    >
                      {t('puppet.actions.deletePin')}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {selectedPin && (
            <div className="flex flex-col gap-1.5 rounded border border-border/70 p-2">
              <span className="font-medium text-foreground">{selectedPin.name}</span>
              {selectedPin.kind === 'bend' && (
                <div className="grid grid-cols-2 gap-2">
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">
                      {t('puppet.pinProps.rotation')}: {selectedPin.rotationDeg}°
                    </span>
                    <input
                      type="range"
                      min={-180}
                      max={180}
                      step={1}
                      value={selectedPin.rotationDeg}
                      onChange={(e) =>
                        updatePin(selectedPin.id, { rotationDeg: Number(e.target.value) })
                      }
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">
                      {t('puppet.pinProps.scale')}: {selectedPin.scale.toFixed(2)}x
                    </span>
                    <input
                      type="range"
                      min={0.2}
                      max={3}
                      step={0.05}
                      value={selectedPin.scale}
                      onChange={(e) => updatePin(selectedPin.id, { scale: Number(e.target.value) })}
                    />
                  </label>
                </div>
              )}
              {selectedPin.kind === 'starch' && (
                <div className="grid grid-cols-2 gap-2">
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">
                      {t('puppet.pinProps.amount')}: {selectedPin.starchAmount.toFixed(1)}
                    </span>
                    <input
                      type="range"
                      min={0}
                      max={20}
                      step={0.5}
                      value={selectedPin.starchAmount}
                      onChange={(e) =>
                        updatePin(selectedPin.id, { starchAmount: Number(e.target.value) })
                      }
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">
                      {t('puppet.pinProps.extent')}: {Math.round(selectedPin.starchExtent)}px
                    </span>
                    <input
                      type="range"
                      min={10}
                      max={300}
                      step={5}
                      value={selectedPin.starchExtent}
                      onChange={(e) =>
                        updatePin(selectedPin.id, { starchExtent: Number(e.target.value) })
                      }
                    />
                  </label>
                </div>
              )}
              {selectedPin.kind === 'overlap' && (
                <div className="grid grid-cols-2 gap-2">
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">
                      {t('puppet.pinProps.inFront')}: {selectedPin.overlapDepth.toFixed(1)}
                    </span>
                    <input
                      type="range"
                      min={-50}
                      max={50}
                      step={1}
                      value={selectedPin.overlapDepth}
                      onChange={(e) =>
                        updatePin(selectedPin.id, { overlapDepth: Number(e.target.value) })
                      }
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-muted-foreground">
                      {t('puppet.pinProps.extent')}: {Math.round(selectedPin.overlapExtent)}px
                    </span>
                    <input
                      type="range"
                      min={10}
                      max={300}
                      step={5}
                      value={selectedPin.overlapExtent}
                      onChange={(e) =>
                        updatePin(selectedPin.id, { overlapExtent: Number(e.target.value) })
                      }
                    />
                  </label>
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {toolMode === 'mesh-warp' && (
        <div className="flex flex-col gap-2" data-testid="warp-section-mesh-warp">
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.meshWarp.rows')}: {meshWarpGrid.rows}
              </span>
              <input
                type="range"
                data-testid="mesh-warp-rows"
                min={1}
                max={16}
                step={1}
                value={meshWarpGrid.rows}
                onChange={(e) => setMeshWarpSize(Number(e.target.value), meshWarpGrid.cols)}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.meshWarp.cols')}: {meshWarpGrid.cols}
              </span>
              <input
                type="range"
                data-testid="mesh-warp-cols"
                min={1}
                max={16}
                step={1}
                value={meshWarpGrid.cols}
                onChange={(e) => setMeshWarpSize(meshWarpGrid.rows, Number(e.target.value))}
              />
            </label>
          </div>
          <button
            type="button"
            data-testid="mesh-warp-reset"
            className="self-end rounded border border-border px-2 py-0.5 hover:bg-muted"
            onClick={resetMeshWarp}
          >
            {t('puppet.actions.reset')}
          </button>
        </div>
      )}

      {toolMode === 'bezier-warp' && (
        <div className="flex flex-col gap-2" data-testid="warp-section-bezier-warp">
          <p className="text-muted-foreground">{t('puppet.bezierWarp.hint')}</p>
          <div className="grid grid-cols-2 gap-2">
            {BEZIER_CORNERS.map((key) => {
              const pt = bezierWarp[key]
              return (
                <div key={key} className="flex flex-col gap-1 rounded border border-border/60 p-1.5">
                  <span className="font-medium text-foreground">
                    {t(`puppet.bezierWarp.handles.${key}`)}
                  </span>
                  <div className="flex gap-1">
                    <input
                      type="number"
                      step={0.05}
                      aria-label={`${key} X`}
                      className="w-full rounded border border-border bg-background px-1 py-0.5"
                      value={Number(pt[0].toFixed(2))}
                      onChange={(e) => setBezierHandle(key, [Number(e.target.value), pt[1]])}
                    />
                    <input
                      type="number"
                      step={0.05}
                      aria-label={`${key} Y`}
                      className="w-full rounded border border-border bg-background px-1 py-0.5"
                      value={Number(pt[1].toFixed(2))}
                      onChange={(e) => setBezierHandle(key, [pt[0], Number(e.target.value)])}
                    />
                  </div>
                </div>
              )
            })}
          </div>
          <button
            type="button"
            data-testid="bezier-warp-reset"
            className="self-end rounded border border-border px-2 py-0.5 hover:bg-muted"
            onClick={resetBezierWarp}
          >
            {t('puppet.actions.reset')}
          </button>
        </div>
      )}

      {toolMode === 'liquify' && (
        <div className="flex flex-col gap-2.5" data-testid="warp-section-liquify">
          <div className="flex flex-wrap gap-1" role="group" aria-label={t('puppet.liquify.brushLabel')}>
            {LIQUIFY_BRUSHES.map((brush) => (
              <button
                key={brush}
                type="button"
                data-testid={`liquify-brush-${brush}`}
                aria-pressed={liquifySettings.brush === brush}
                className={`rounded px-2 py-0.5 ${
                  liquifySettings.brush === brush
                    ? 'bg-emerald-500/20 text-emerald-300 ring-1 ring-emerald-500/60'
                    : 'text-muted-foreground hover:bg-muted'
                }`}
                onClick={() => setLiquifyBrush(brush)}
              >
                {t(brushLabelKey[brush])}
              </button>
            ))}
          </div>

          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.liquify.brushSize')}: {Math.round(liquifySettings.radius * 100)}%
              </span>
              <input
                type="range"
                data-testid="liquify-radius"
                min={0.02}
                max={0.5}
                step={0.01}
                value={liquifySettings.radius}
                onChange={(e) => setLiquifySettings({ radius: Number(e.target.value) })}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.liquify.pressure')}: {Math.round(liquifySettings.pressure * 100)}%
              </span>
              <input
                type="range"
                data-testid="liquify-pressure"
                min={0.05}
                max={1}
                step={0.05}
                value={liquifySettings.pressure}
                onChange={(e) => setLiquifySettings({ pressure: Number(e.target.value) })}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.liquify.feather')}: {Math.round(liquifySettings.feather * 100)}%
              </span>
              <input
                type="range"
                data-testid="liquify-feather"
                min={0}
                max={1}
                step={0.05}
                value={liquifySettings.feather}
                onChange={(e) => setLiquifySettings({ feather: Number(e.target.value) })}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-muted-foreground">
                {t('puppet.liquify.distortion')}: {Math.round(liquifySettings.distortionPct)}%
              </span>
              <input
                type="range"
                data-testid="liquify-distortion"
                min={0}
                max={200}
                step={5}
                value={liquifySettings.distortionPct}
                onChange={(e) => setLiquifySettings({ distortionPct: Number(e.target.value) })}
              />
            </label>
          </div>

          <div className="flex items-center justify-between">
            <span className="text-muted-foreground">
              {t('puppet.liquify.strokeCount', { count: liquifyStrokes.length })}
            </span>
            <button
              type="button"
              data-testid="liquify-reconstruct-all"
              className="rounded border border-border px-2 py-0.5 hover:bg-muted"
              onClick={reconstructLiquify}
            >
              {t('puppet.liquify.reconstructAll')}
            </button>
          </div>
        </div>
      )}
    </section>
  )
})
