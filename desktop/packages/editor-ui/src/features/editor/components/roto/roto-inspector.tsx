import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Brush,
  Download,
  Eraser,
  Loader2,
  MinusCircle,
  Play,
  PlusCircle,
  Sparkles,
  Trash2,
  X,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Progress } from '@/components/ui/progress'
import { Slider } from '@/components/ui/slider'
import { Switch } from '@/components/ui/switch'
import type { EditorExtensions } from '@editor/host-bridge'
import { getEditorExtensions } from '@/extensions'
import {
  EMPTY_ROTO_PROMPTS,
  INPAINT_QUALITIES,
  ROTO_TOOL_MODES,
  computePromptFingerprint,
  formatDownloadSizeMb,
  type InpaintProviderContract,
  type InpaintQualityOption,
  type RotoModelStatusInfo,
  type RotoPromptSetData,
  type RotoProviderContract,
  type RotoToolMode,
} from './types'

export interface RotoInspectorProps {
  readonly mediaId: string
  readonly currentFrame: number
  readonly startFrame: number
  readonly endFrame: number
  readonly prompts: RotoPromptSetData
  readonly activeTool: RotoToolMode
  readonly brushSizePx: number
  readonly modelStatus: RotoModelStatusInfo | null
  readonly rotoProvider?: RotoProviderContract | null
  readonly inpaintProvider?: InpaintProviderContract | null
  readonly onToolChange: (tool: RotoToolMode) => void
  readonly onBrushSizeChange: (radiusPx: number) => void
  readonly onPromptsChange: (next: RotoPromptSetData) => void
  readonly onModelStatusChange?: (status: RotoModelStatusInfo) => void
  readonly disabled?: boolean
}

export function RotoInspector({
  mediaId,
  currentFrame,
  startFrame,
  endFrame,
  prompts,
  activeTool,
  brushSizePx,
  modelStatus,
  rotoProvider: explicitRotoProvider,
  inpaintProvider: explicitInpaintProvider,
  onToolChange,
  onBrushSizeChange,
  onPromptsChange,
  onModelStatusChange,
  disabled = false,
}: RotoInspectorProps) {
  const { t } = useTranslation()
  const extensions: EditorExtensions & {
    readonly rotoProvider?: RotoProviderContract
    readonly inpaintProvider?: InpaintProviderContract
  } = getEditorExtensions()
  const rotoProvider = explicitRotoProvider ?? extensions.rotoProvider ?? null
  const inpaintProvider = explicitInpaintProvider ?? extensions.inpaintProvider ?? null

  const [downloading, setDownloading] = useState(false)
  const [downloadFraction, setDownloadFraction] = useState(0)
  const [runningRoto, setRunningRoto] = useState(false)
  const [rotoProgress, setRotoProgress] = useState<{ done: number; total: number } | null>(null)
  const [inpaintQuality, setInpaintQuality] = useState<InpaintQualityOption>('balanced')
  const [runningInpaint, setRunningInpaint] = useState(false)
  const [inpaintProgress, setInpaintProgress] = useState<{ done: number; total: number } | null>(
    null,
  )
  const [statusError, setStatusError] = useState<string | null>(null)

  const rotoAbortRef = useRef<AbortController | null>(null)
  const inpaintAbortRef = useRef<AbortController | null>(null)

  const modelInstalled = modelStatus ? modelStatus.installed : Boolean(rotoProvider?.isRemote)
  const hasPrompts =
    prompts.points.length > 0 || prompts.strokes.length > 0 || prompts.boxes.length > 0
  const isBrushTool = activeTool === 'brushForeground' || activeTool === 'brushBackground'
  const fgCount =
    prompts.points.filter((p) => p.kind === 'foreground').length +
    prompts.strokes.filter((s) => s.kind === 'foreground').length
  const bgCount =
    prompts.points.filter((p) => p.kind === 'background').length +
    prompts.strokes.filter((s) => s.kind === 'background').length

  const handleDownloadModel = async () => {
    if (!rotoProvider?.downloadModel || downloading) return
    setStatusError(null)
    setDownloading(true)
    setDownloadFraction(0)
    try {
      const updated = await rotoProvider.downloadModel((fraction) => {
        setDownloadFraction(Math.min(1, Math.max(0, fraction)))
      })
      onModelStatusChange?.(updated)
    } catch (err) {
      setStatusError(err instanceof Error ? err.message : String(err))
    } finally {
      setDownloading(false)
    }
  }

  const handleSegmentFrame = async () => {
    if (!rotoProvider || !hasPrompts || runningRoto) return
    setStatusError(null)
    const controller = new AbortController()
    rotoAbortRef.current = controller
    setRunningRoto(true)
    try {
      await rotoProvider.segmentFrame({ mediaId, frame: currentFrame, prompts }, controller.signal)
    } catch (err) {
      if (!controller.signal.aborted) {
        setStatusError(err instanceof Error ? err.message : String(err))
      }
    } finally {
      rotoAbortRef.current = null
      setRunningRoto(false)
    }
  }

  const handlePropagate = async () => {
    if (!rotoProvider?.propagate || !hasPrompts || runningRoto) return
    setStatusError(null)
    const controller = new AbortController()
    rotoAbortRef.current = controller
    setRunningRoto(true)
    setRotoProgress({ done: 0, total: Math.max(1, endFrame - startFrame + 1) })
    try {
      await rotoProvider.propagate(
        { mediaId, startFrame, endFrame, anchorFrame: currentFrame, prompts },
        (completed, total) => setRotoProgress({ done: completed, total }),
        controller.signal,
      )
    } catch (err) {
      if (!controller.signal.aborted) {
        setStatusError(err instanceof Error ? err.message : String(err))
      }
    } finally {
      rotoAbortRef.current = null
      setRunningRoto(false)
      setRotoProgress(null)
    }
  }

  const handleCancelRoto = () => {
    rotoAbortRef.current?.abort()
  }

  const handleClearPrompts = () => {
    onPromptsChange(EMPTY_ROTO_PROMPTS)
    void rotoProvider?.clearCache?.(mediaId)
  }

  const handleTriggerInpaint = async () => {
    if (!inpaintProvider || !hasPrompts || runningInpaint) return
    setStatusError(null)
    const controller = new AbortController()
    inpaintAbortRef.current = controller
    setRunningInpaint(true)
    setInpaintProgress({ done: 0, total: Math.max(1, endFrame - startFrame + 1) })
    try {
      await inpaintProvider.removeObject(
        {
          mediaId,
          startFrame,
          endFrame,
          promptHash: computePromptFingerprint(prompts),
          quality: inpaintQuality,
        },
        (progress) =>
          setInpaintProgress({
            done: progress.completedFrames,
            total: progress.totalFrames,
          }),
        controller.signal,
      )
    } catch (err) {
      if (!controller.signal.aborted) {
        setStatusError(err instanceof Error ? err.message : String(err))
      }
    } finally {
      inpaintAbortRef.current = null
      setRunningInpaint(false)
      setInpaintProgress(null)
    }
  }

  const handleCancelInpaint = () => {
    inpaintAbortRef.current?.abort()
  }

  return (
    <section
      className="space-y-3 rounded-md border border-border/60 bg-secondary/20 p-3"
      data-testid="roto-inspector"
    >
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-xs font-semibold">{t('roto.title')}</h3>
        <span className="text-[10px] text-muted-foreground" data-testid="roto-prompt-summary">
          {t('roto.promptCount', { fg: fgCount, bg: bgCount })}
        </span>
      </div>

      {!modelInstalled && modelStatus && (
        <div
          className="space-y-2 rounded-md border border-border/70 bg-background/60 p-2.5"
          data-testid="roto-model-download-prompt"
        >
          <div className="text-[11px] font-medium">{t('roto.model.downloadTitle')}</div>
          <p className="text-[10px] leading-relaxed text-muted-foreground">
            {t('roto.model.downloadDescription', {
              label: modelStatus.label,
              size: formatDownloadSizeMb(modelStatus.downloadBytes),
            })}
          </p>
          <div className="text-[10px] text-muted-foreground">{modelStatus.licence}</div>
          {downloading ? (
            <div className="space-y-1">
              <Progress value={Math.round(downloadFraction * 100)} className="h-1.5" />
              <div className="flex items-center gap-1.5 text-[10px] text-muted-foreground">
                <Loader2 className="h-3 w-3 animate-spin" />
                <span>
                  {t('roto.model.downloading', { percent: Math.round(downloadFraction * 100) })}
                </span>
              </div>
            </div>
          ) : (
            <Button
              type="button"
              size="sm"
              className="h-7 w-full gap-1.5 text-[11px]"
              disabled={disabled || !rotoProvider?.downloadModel}
              data-testid="roto-download-model-btn"
              onClick={() => {
                void handleDownloadModel()
              }}
            >
              <Download className="h-3.5 w-3.5" />
              {t('roto.model.downloadAction', {
                size: formatDownloadSizeMb(modelStatus.downloadBytes),
              })}
            </Button>
          )}
        </div>
      )}

      <div className="space-y-1.5">
        <Label className="text-[11px] font-medium text-muted-foreground">
          {t('roto.tools.label')}
        </Label>
        <div className="grid grid-cols-2 gap-1.5" role="radiogroup" aria-label={t('roto.tools.label')}>
          {ROTO_TOOL_MODES.map((mode) => {
            const active = activeTool === mode
            const Icon =
              mode === 'foreground'
                ? PlusCircle
                : mode === 'background'
                  ? MinusCircle
                  : mode === 'brushForeground'
                    ? Brush
                    : Eraser
            return (
              <Button
                key={mode}
                type="button"
                size="sm"
                variant={active ? 'default' : 'outline'}
                disabled={disabled}
                role="radio"
                aria-checked={active}
                data-testid={`roto-tool-${mode}`}
                className="h-7 justify-start gap-1.5 px-2 text-[11px]"
                onClick={() => onToolChange(mode)}
              >
                <Icon className="h-3.5 w-3.5 shrink-0" />
                <span className="truncate">{t(`roto.tools.${mode}`)}</span>
              </Button>
            )
          })}
        </div>
      </div>

      {isBrushTool && (
        <div className="space-y-1" data-testid="roto-brush-size-row">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.brushSize')}</Label>
            <span className="tabular-nums text-muted-foreground">{Math.round(brushSizePx)} px</span>
          </div>
          <Slider
            value={[brushSizePx]}
            min={4}
            max={120}
            step={1}
            disabled={disabled}
            data-testid="roto-brush-size-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') onBrushSizeChange(v)
            }}
          />
        </div>
      )}

      <div className="space-y-2 border-t border-border/50 pt-2">
        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.refine.feather')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {prompts.featherPx.toFixed(1)} px
            </span>
          </div>
          <Slider
            value={[prompts.featherPx]}
            min={0}
            max={32}
            step={0.5}
            disabled={disabled}
            data-testid="roto-feather-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') onPromptsChange({ ...prompts, featherPx: v })
            }}
          />
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px]">
            <Label>{t('roto.refine.choke')}</Label>
            <span className="tabular-nums text-muted-foreground">
              {Math.round(prompts.choke * 100)}%
            </span>
          </div>
          <Slider
            value={[prompts.choke]}
            min={-1}
            max={1}
            step={0.01}
            disabled={disabled}
            data-testid="roto-choke-slider"
            onValueChange={([v]) => {
              if (typeof v === 'number') onPromptsChange({ ...prompts, choke: v })
            }}
          />
        </div>

        <div className="flex items-center justify-between">
          <Label htmlFor="roto-invert-switch" className="text-[11px]">
            {t('roto.refine.invert')}
          </Label>
          <Switch
            id="roto-invert-switch"
            checked={prompts.invert}
            disabled={disabled}
            data-testid="roto-invert-switch"
            onCheckedChange={(invert) => onPromptsChange({ ...prompts, invert })}
          />
        </div>
      </div>

      <div className="flex flex-wrap gap-1.5 pt-1">
        {runningRoto ? (
          <Button
            type="button"
            size="sm"
            variant="destructive"
            className="h-7 flex-1 gap-1.5 text-[11px]"
            data-testid="roto-cancel-btn"
            onClick={handleCancelRoto}
          >
            <X className="h-3.5 w-3.5" />
            {rotoProgress
              ? t('roto.actions.cancelProgress', {
                  done: rotoProgress.done,
                  total: rotoProgress.total,
                })
              : t('roto.actions.cancel')}
          </Button>
        ) : (
          <>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              className="h-7 flex-1 gap-1 text-[11px]"
              disabled={disabled || !modelInstalled || !hasPrompts || !rotoProvider}
              data-testid="roto-segment-btn"
              onClick={() => {
                void handleSegmentFrame()
              }}
            >
              <Sparkles className="h-3.5 w-3.5" />
              {t('roto.actions.segmentFrame')}
            </Button>
            <Button
              type="button"
              size="sm"
              className="h-7 flex-1 gap-1 text-[11px]"
              disabled={disabled || !modelInstalled || !hasPrompts || !rotoProvider?.propagate}
              data-testid="roto-propagate-btn"
              onClick={() => {
                void handlePropagate()
              }}
            >
              <Play className="h-3.5 w-3.5" />
              {t('roto.actions.propagate')}
            </Button>
          </>
        )}
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="h-7 px-2 text-[11px]"
          disabled={disabled || !hasPrompts || runningRoto}
          data-testid="roto-clear-btn"
          aria-label={t('roto.actions.clear')}
          onClick={handleClearPrompts}
        >
          <Trash2 className="h-3.5 w-3.5" />
        </Button>
      </div>

      {inpaintProvider && (
        <div
          className="space-y-2 border-t border-border/50 pt-2.5"
          data-testid="roto-inpaint-section"
        >
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-medium">{t('roto.inpaint.title')}</span>
            <span className="text-[10px] text-muted-foreground">{inpaintProvider.label}</span>
          </div>
          <div className="grid grid-cols-3 gap-1" role="radiogroup" aria-label={t('roto.inpaint.qualityLabel')}>
            {INPAINT_QUALITIES.map((q) => (
              <Button
                key={q}
                type="button"
                size="sm"
                variant={inpaintQuality === q ? 'default' : 'outline'}
                disabled={disabled || runningInpaint}
                role="radio"
                aria-checked={inpaintQuality === q}
                className="h-6 px-1.5 text-[10px]"
                onClick={() => setInpaintQuality(q)}
              >
                {t(`roto.inpaint.qualities.${q}`)}
              </Button>
            ))}
          </div>
          {runningInpaint ? (
            <Button
              type="button"
              size="sm"
              variant="destructive"
              className="h-7 w-full gap-1.5 text-[11px]"
              data-testid="roto-inpaint-cancel-btn"
              onClick={handleCancelInpaint}
            >
              <X className="h-3.5 w-3.5" />
              {inpaintProgress
                ? t('roto.inpaint.cancelling', {
                    done: inpaintProgress.done,
                    total: inpaintProgress.total,
                  })
                : t('roto.actions.cancel')}
            </Button>
          ) : (
            <Button
              type="button"
              size="sm"
              variant="secondary"
              className="h-7 w-full gap-1.5 text-[11px]"
              disabled={disabled || !hasPrompts}
              data-testid="roto-inpaint-trigger-btn"
              onClick={() => {
                void handleTriggerInpaint()
              }}
            >
              <Sparkles className="h-3.5 w-3.5" />
              {t('roto.inpaint.removeObject')}
            </Button>
          )}
        </div>
      )}

      {statusError && (
        <div
          role="alert"
          className="rounded border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[10px] text-destructive"
          data-testid="roto-error"
        >
          {statusError}
        </div>
      )}
    </section>
  )
}
