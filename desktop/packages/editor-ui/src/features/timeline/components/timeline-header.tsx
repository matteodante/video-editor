import {
  useEffect,
  useCallback,
  memo,
  useLayoutEffect,
  useReducer,
  useRef,
  type CSSProperties,
} from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Slider } from '@/components/ui/slider'
import {
  Film,
  ZoomIn,
  ZoomOut,
  Maximize2,
  Magnet,
  Scissors,
  Gauge,
  ArrowRightLeft,
  BetweenHorizontalEnd,
  ChevronDown,
  X,
  MousePointer2,
  Undo2,
  Redo2,
  Flag,
  FlagOff,
  Link2,
  Volume2,
  Diamond,
} from 'lucide-react'
import { Separator } from '@/components/ui/separator'
import { formatHotkeyBinding } from '@/config/hotkeys'
import { useMarkersStore } from '../stores/markers-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { notifyRefusedChange } from '../stores/session-refusal'
import {
  addMarker,
  clearAllMarkers,
  clearInOutPoints,
  removeMarker,
  toggleAudioSkimming,
  toggleSnap,
} from '../stores/actions'
import { useInOutPoints } from '../hooks/use-in-out-points'
import { useCompositionsStore } from '../stores/compositions-store'
import { useSessionStore } from '../stores/session-store'
import {
  findLatestUndoElsewhere,
  formatUndoButtonCopy,
  undoFromUi,
} from '../stores/session-undo-elsewhere'
import { useZoomStore } from '../stores/zoom-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { ZOOM_MIN, ZOOM_MAX, SLIP_SLIDE_TOOLS_ENABLED } from '../constants'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import { MicRecordControl } from './mic-record-control'
import { SmoothEditControl } from '@/studio/smooth-edit/dialog'

interface TimelineHeaderProps {
  onZoomChange?: (newZoom: number) => void
  onZoomIn?: () => void
  onZoomOut?: () => void
  onZoomToFit?: () => void
}

function withHotkeyTooltip(label: string, binding: string | undefined): string {
  if (!binding) return label
  const formatted = formatHotkeyBinding(binding)
  return formatted ? `${label} (${formatted})` : label
}

function TrimEditIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" className={className} aria-hidden="true">
      <rect x="10.6" y="4" width="2.8" height="16" rx="0.75" fill="currentColor" opacity="0.72" />
      <path d="m9 7-6 5 6 5z" fill="currentColor" stroke="none" />
      <path d="m15 7 6 5-6 5z" fill="currentColor" stroke="none" />
    </svg>
  )
}

const InlineKeyframesToggle = memo(function InlineKeyframesToggle({
  isOpen,
  onToggle,
}: {
  isOpen: boolean
  onToggle: () => void
}) {
  const { t } = useTranslation()
  const label = t(
    isOpen ? 'timeline.keyframeEditor.editLane.hide' : 'timeline.keyframeEditor.editLane.show',
    { defaultValue: isOpen ? 'Hide keyframe panel' : 'Show keyframe panel' },
  )

  return (
    <Button
      variant="ghost"
      size="icon"
      className={`h-6 w-6 ${isOpen ? 'bg-primary text-primary-foreground hover:bg-primary/90' : ''}`}
      onClick={onToggle}
      aria-label={label}
      aria-pressed={isOpen}
      data-tooltip={label}
    >
      <Diamond className="h-3.5 w-3.5" />
    </Button>
  )
})

function isDifferentSliderValue(previousValue: number | null, nextValue: number): boolean {
  return previousValue === null || Math.abs(previousValue - nextValue) > 0.000001
}

function isSameZoomLevel(left: number, right: number): boolean {
  const tolerance = Math.max(0.000001, Math.max(Math.abs(left), Math.abs(right)) * 0.0001)
  return Math.abs(left - right) <= tolerance
}

function blurSliderFocus(root: HTMLElement | null): void {
  const activeElement = document.activeElement
  if (activeElement instanceof HTMLElement && root?.contains(activeElement)) {
    activeElement.blur()
  }
}

const TimelineZoomControls = memo(function TimelineZoomControls({
  onZoomChange,
  onZoomIn,
  onZoomOut,
  onZoomToFit,
}: TimelineHeaderProps) {
  const { t } = useTranslation()
  const hotkeys = useResolvedHotkeys()
  const settledZoomLevel = useZoomStore((state) => state.contentLevel)
  const zoomIn = useZoomStore((state) => state.zoomIn)
  const zoomOut = useZoomStore((state) => state.zoomOut)
  const beginZoomGesture = useZoomStore((state) => state.beginZoomGesture)
  const endZoomGesture = useZoomStore((state) => state.endZoomGesture)
  const setZoomImmediate = useZoomStore((state) => state.setZoomLevelImmediate)
  const setZoomSynchronized = useZoomStore((state) => state.setZoomLevelSynchronized)
  const sliderRef = useRef<HTMLSpanElement>(null)
  const sliderRafRef = useRef<number | null>(null)
  const pendingSliderValueRef = useRef<number | null>(null)
  const latestSliderValueRef = useRef<number | null>(null)
  const sliderInteractionRef = useRef<'idle' | 'dragging' | 'awaiting-zoom'>('idle')
  const sliderCommitBaseZoomRef = useRef<number | null>(null)
  const sliderKeyboardInputRef = useRef(false)
  const sliderZoomGestureHeldRef = useRef(false)
  const liveZoomLevelRef = useRef(useZoomStore.getState().level)
  const [, forceKeyboardSliderRender] = useReducer((revision: number) => revision + 1, 0)

  const applyZoom = useCallback(
    (newZoom: number, synchronizeContent = false) => {
      const clampedZoom = Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, newZoom))
      if (onZoomChange) {
        onZoomChange(clampedZoom)
      } else if (synchronizeContent) {
        setZoomSynchronized(clampedZoom)
      } else {
        setZoomImmediate(clampedZoom)
      }
    },
    [onZoomChange, setZoomImmediate, setZoomSynchronized],
  )

  const sliderToZoom = useCallback(
    (sliderValue: number) => ZOOM_MIN * Math.pow(ZOOM_MAX / ZOOM_MIN, sliderValue),
    [],
  )

  const zoomToSlider = useCallback(
    (zoom: number) => Math.log(zoom / ZOOM_MIN) / Math.log(ZOOM_MAX / ZOOM_MIN),
    [],
  )

  const renderSliderPreview = useCallback((sliderValue: number) => {
    const root = sliderRef.current
    const thumb = root?.querySelector<HTMLElement>('[role="slider"]')
    const thumbPositioner = thumb?.parentElement
    const track = root?.firstElementChild as HTMLElement | null
    const range = track?.firstElementChild as HTMLElement | null
    if (!thumb || !thumbPositioner || !range) return

    const value = Math.max(0, Math.min(1, sliderValue))
    const percentage = value * 100
    const thumbOffset = 8 - value * 16
    thumbPositioner.style.left = `calc(${percentage}% + ${thumbOffset}px)`
    range.style.left = '0%'
    range.style.right = `${100 - percentage}%`
    thumb.setAttribute('aria-valuenow', String(value))
  }, [])

  const releaseSliderZoomGesture = useCallback(() => {
    if (!sliderZoomGestureHeldRef.current) {
      return
    }
    sliderZoomGestureHeldRef.current = false
    endZoomGesture()
  }, [endZoomGesture])

  const finishSliderZoomInteraction = useCallback(() => {
    releaseSliderZoomGesture()
    queueMicrotask(() => blurSliderFocus(sliderRef.current))
  }, [releaseSliderZoomGesture])

  const beginSliderZoomGesture = useCallback(() => {
    if (sliderZoomGestureHeldRef.current) {
      return
    }
    sliderZoomGestureHeldRef.current = true
    beginZoomGesture()
  }, [beginZoomGesture])

  const flushSliderChange = useCallback(() => {
    sliderRafRef.current = null
    const sliderValue = pendingSliderValueRef.current
    pendingSliderValueRef.current = null
    if (sliderValue === null) return
    applyZoom(sliderToZoom(sliderValue))
  }, [applyZoom, sliderToZoom])

  useLayoutEffect(() => {
    const liveZoomLevel = useZoomStore.getState().level
    liveZoomLevelRef.current = liveZoomLevel
    const sliderPreviewValue = latestSliderValueRef.current
    if (sliderPreviewValue !== null && sliderInteractionRef.current !== 'dragging') {
      const commitBaseZoom = sliderCommitBaseZoomRef.current
      if (commitBaseZoom === null || !isSameZoomLevel(liveZoomLevel, commitBaseZoom)) {
        latestSliderValueRef.current = null
        sliderCommitBaseZoomRef.current = null
        sliderInteractionRef.current = 'idle'
      }
    }

    if (sliderInteractionRef.current !== 'dragging') {
      const previewValue = latestSliderValueRef.current
      renderSliderPreview(previewValue ?? zoomToSlider(liveZoomLevel))
    }
  }, [renderSliderPreview, settledZoomLevel, zoomToSlider])

  useEffect(() => {
    return useZoomStore.subscribe((state) => {
      const nextZoomLevel = state.level
      if (isSameZoomLevel(nextZoomLevel, liveZoomLevelRef.current)) return
      liveZoomLevelRef.current = nextZoomLevel
      if (sliderInteractionRef.current === 'dragging') return

      const commitBaseZoom = sliderCommitBaseZoomRef.current
      if (
        sliderInteractionRef.current === 'awaiting-zoom' &&
        commitBaseZoom !== null &&
        !isSameZoomLevel(nextZoomLevel, commitBaseZoom)
      ) {
        latestSliderValueRef.current = null
        sliderCommitBaseZoomRef.current = null
        sliderInteractionRef.current = 'idle'
      }

      renderSliderPreview(zoomToSlider(nextZoomLevel))
    })
  }, [renderSliderPreview, zoomToSlider])

  useEffect(() => {
    window.addEventListener('pointerup', finishSliderZoomInteraction)
    window.addEventListener('pointercancel', finishSliderZoomInteraction)

    return () => {
      window.removeEventListener('pointerup', finishSliderZoomInteraction)
      window.removeEventListener('pointercancel', finishSliderZoomInteraction)
      if (sliderRafRef.current !== null) {
        cancelAnimationFrame(sliderRafRef.current)
      }
      releaseSliderZoomGesture()
    }
  }, [finishSliderZoomInteraction, releaseSliderZoomGesture])

  const handleSliderChange = useCallback(
    (values: number[]) => {
      const sliderValue = values[0] ?? 0.5
      sliderInteractionRef.current = 'dragging'
      sliderCommitBaseZoomRef.current = null
      latestSliderValueRef.current = sliderValue
      renderSliderPreview(sliderValue)
      if (sliderKeyboardInputRef.current) {
        forceKeyboardSliderRender()
        if (onZoomChange) {
          applyZoom(sliderToZoom(sliderValue))
          return
        }
        if (sliderRafRef.current !== null) {
          cancelAnimationFrame(sliderRafRef.current)
          sliderRafRef.current = null
        }
        pendingSliderValueRef.current = null
        applyZoom(sliderToZoom(sliderValue), true)
        return
      }
      if (onZoomChange) {
        applyZoom(sliderToZoom(sliderValue))
        return
      }

      pendingSliderValueRef.current = sliderValue
      if (sliderRafRef.current === null) {
        sliderRafRef.current = requestAnimationFrame(flushSliderChange)
      }
    },
    [
      applyZoom,
      flushSliderChange,
      forceKeyboardSliderRender,
      onZoomChange,
      renderSliderPreview,
      sliderToZoom,
    ],
  )

  const commitSliderZoom = useCallback(
    (sliderValue: number, previousSliderValue: number | null) => {
      if (onZoomChange) {
        if (isDifferentSliderValue(previousSliderValue, sliderValue)) {
          applyZoom(sliderToZoom(sliderValue))
        }
        return
      }

      if (
        pendingSliderValueRef.current === null &&
        isDifferentSliderValue(previousSliderValue, sliderValue)
      ) {
        pendingSliderValueRef.current = sliderValue
      }
      if (sliderRafRef.current !== null) {
        cancelAnimationFrame(sliderRafRef.current)
        sliderRafRef.current = null
      }
      flushSliderChange()
    },
    [applyZoom, flushSliderChange, onZoomChange, sliderToZoom],
  )

  const handleSliderCommit = useCallback(
    (values: number[]) => {
      const sliderValue = values[0] ?? 0.5
      const latestSliderValue = latestSliderValueRef.current
      sliderInteractionRef.current = 'awaiting-zoom'
      sliderCommitBaseZoomRef.current = useZoomStore.getState().level
      latestSliderValueRef.current = sliderValue
      renderSliderPreview(sliderValue)
      commitSliderZoom(sliderValue, latestSliderValue)
      if (sliderKeyboardInputRef.current) {
        releaseSliderZoomGesture()
      } else {
        finishSliderZoomInteraction()
      }
    },
    [
      commitSliderZoom,
      finishSliderZoomInteraction,
      releaseSliderZoomGesture,
      renderSliderPreview,
    ],
  )

  const controlledSliderValue = zoomToSlider(settledZoomLevel)
  const sliderCommitBaseZoom = sliderCommitBaseZoomRef.current
  const shouldRenderSliderPreview =
    latestSliderValueRef.current !== null &&
    (sliderInteractionRef.current === 'dragging' ||
      (sliderInteractionRef.current === 'awaiting-zoom' &&
        sliderCommitBaseZoom !== null &&
        isSameZoomLevel(liveZoomLevelRef.current, sliderCommitBaseZoom)))

  return (
    <div className="flex shrink-0 items-center justify-end gap-0.5">
      <Button
        variant="ghost"
        size="icon"
        className="h-6 w-6"
        onClick={onZoomOut ?? zoomOut}
        aria-label={t('timeline.header.zoomOut')}
        data-tooltip={withHotkeyTooltip(t('timeline.header.zoomOutTooltip'), hotkeys.ZOOM_OUT)}
      >
        <ZoomOut className="w-3.5 h-3.5" />
      </Button>

      <Slider
        ref={sliderRef}
        value={[
          shouldRenderSliderPreview
            ? (latestSliderValueRef.current ?? controlledSliderValue)
            : controlledSliderValue,
        ]}
        onValueChange={handleSliderChange}
        onValueCommit={handleSliderCommit}
        onPointerDownCapture={beginSliderZoomGesture}
        onPointerCancelCapture={finishSliderZoomInteraction}
        onKeyDownCapture={() => {
          sliderKeyboardInputRef.current = true
        }}
        onKeyUpCapture={() => {
          queueMicrotask(() => {
            sliderKeyboardInputRef.current = false
          })
        }}
        onBlurCapture={() => {
          sliderKeyboardInputRef.current = false
        }}
        min={0}
        max={1}
        step={0.005}
        className="mx-0.5 w-16 @min-[960px]:w-24"
        aria-label={t('timeline.header.zoomSlider')}
      />

      <Button
        variant="ghost"
        size="icon"
        className="h-6 w-6"
        onClick={onZoomIn ?? zoomIn}
        aria-label={t('timeline.header.zoomIn')}
        data-tooltip={withHotkeyTooltip(t('timeline.header.zoomInTooltip'), hotkeys.ZOOM_IN)}
      >
        <ZoomIn className="w-3.5 h-3.5" />
      </Button>

      <Button
        variant="ghost"
        size="icon"
        className="h-6 w-6"
        onClick={onZoomToFit}
        aria-label={t('timeline.header.zoomToFit')}
        data-tooltip={withHotkeyTooltip(t('timeline.header.zoomToFitTooltip'), hotkeys.ZOOM_TO_FIT)}
      >
        <Maximize2 className="w-3.5 h-3.5" />
      </Button>
    </div>
  )
})

export const TimelineHeader = memo(function TimelineHeader({
  onZoomChange,
  onZoomIn,
  onZoomOut,
  onZoomToFit,
}: TimelineHeaderProps) {
  const { t } = useTranslation()
  const hotkeys = useResolvedHotkeys()
  const snapEnabled = useTimelineSettingsStore((s) => s.snapEnabled)
  const audioSkimmingEnabled = useTimelineSettingsStore((s) => s.audioSkimmingEnabled)
  const { inPoint, outPoint, setInPoint, setOutPoint } = useInOutPoints()
  const hasMarkers = useMarkersStore((s) => s.markers.length > 0)
  const activeTool = useSelectionStore((s) => s.activeTool)
  const setActiveTool = useSelectionStore((s) => s.setActiveTool)
  const selectedMarkerId = useSelectionStore((s) => s.selectedMarkerId)
  const inlineKeyframesOpen = useSelectionStore((s) => s.editKeyframePanelOpen)
  const toggleEditKeyframePanel = useSelectionStore((s) => s.toggleEditKeyframePanel)
  const clearSelection = useSelectionStore((s) => s.clearSelection)
  const linkedSelectionEnabled = useEditorStore((s) => s.linkedSelectionEnabled)
  const setLinkedSelectionEnabled = useEditorStore((s) => s.setLinkedSelectionEnabled)
  const canUndo = useSessionStore((s) => s.canUndo)
  const canRedo = useSessionStore((s) => s.canRedo)
  const undoLabel = useSessionStore((s) => s.undoLabel)
  const redoLabel = useSessionStore((s) => s.redoLabel)
  const activeContextKey = useSessionStore((s) => s.activeContextKey)
  const historyByContext = useSessionStore((s) => s.historyByContext)
  const compositionById = useCompositionsStore((s) => s.compositionById)
  const undoElsewhere = canUndo ? null : findLatestUndoElsewhere({ activeContextKey, historyByContext }, compositionById)
  const canClickUndo = canUndo || undoElsewhere !== null
  const undoCopy = formatUndoButtonCopy(t, undoLabel, undoElsewhere)
  const SlipSlideFlyoutIcon = activeTool === 'slide' ? BetweenHorizontalEnd : ArrowRightLeft

  const headerStyle = {
    height: EDITOR_LAYOUT_CSS_VALUES.timelineHeaderHeight,
    '--editor-toolbar-button-size': '24px',
  } as CSSProperties

  const handleUndo = () => void undoFromUi()
  const handleRedo = () => void useSessionStore.getState().redo().catch(notifyRefusedChange)

  return (
    <div
      className="@container grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-1.5 overflow-hidden border-b border-border px-2"
      style={headerStyle}
      role="toolbar"
      aria-label={t('timeline.header.controls')}
    >
      {/* Left: Title */}
      <div className="flex min-w-0 shrink-0 items-center gap-1.5">
        <h2
          className="text-xs font-medium text-muted-foreground flex items-center gap-1.5"
          title={t('timeline.header.title')}
        >
          <Film className="w-3 h-3 shrink-0" />
          <span className="hidden @min-[960px]:inline">{t('timeline.header.title')}</span>
        </h2>
      </div>

      {/* Middle: Timeline Controls */}
      <div className="min-w-0 overflow-x-auto overflow-y-hidden">
        <div className="flex w-max min-w-full items-center justify-start @min-[1120px]:justify-center gap-1">
          {/* Timeline Tools */}
          <div className="flex items-center gap-0.5">
            <Button
              variant="ghost"
              size="icon"
              className={`h-6 w-6 ${
                activeTool === 'select'
                  ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                  : ''
              }`}
              onClick={() => setActiveTool('select')}
              aria-label={t('timeline.header.selectTool')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.selectToolTooltip'),
                hotkeys.SELECTION_TOOL,
              )}
            >
              <MousePointer2 className="w-3.5 h-3.5" />
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className={`h-6 w-6 ${
                activeTool === 'trim-edit'
                  ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                  : ''
              }`}
              onClick={() => setActiveTool(activeTool === 'trim-edit' ? 'select' : 'trim-edit')}
              aria-label={t('timeline.header.trimEditTool')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.trimEditToolTooltip'),
                hotkeys.TRIM_EDIT_TOOL,
              )}
            >
              <TrimEditIcon className="w-3.5 h-3.5" />
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className={`h-6 w-6 ${
                activeTool === 'razor'
                  ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                  : ''
              }`}
              onClick={() => setActiveTool(activeTool === 'razor' ? 'select' : 'razor')}
              aria-label={t('timeline.header.razorTool')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.razorToolTooltip'),
                hotkeys.RAZOR_TOOL,
              )}
            >
              <Scissors className="w-3.5 h-3.5 -rotate-90" />
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className={`h-6 w-6 ${
                activeTool === 'rate-stretch'
                  ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                  : ''
              }`}
              onClick={() =>
                setActiveTool(activeTool === 'rate-stretch' ? 'select' : 'rate-stretch')
              }
              aria-label={t('timeline.header.rateStretchTool')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.rateStretchToolTooltip'),
                hotkeys.RATE_STRETCH_TOOL,
              )}
            >
              <Gauge className="w-3.5 h-3.5" />
            </Button>

            {SLIP_SLIDE_TOOLS_ENABLED ? (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    className={`h-6 gap-0.5 px-1.5 ${
                      activeTool === 'slip' || activeTool === 'slide'
                        ? 'bg-primary text-primary-foreground hover:bg-primary/90'
                        : ''
                    }`}
                    aria-label={t('timeline.header.slipSlideTools')}
                    data-tooltip={withHotkeyTooltip(
                      t('timeline.header.slipSlideToolsTooltip'),
                      activeTool === 'slide' ? hotkeys.SLIDE_TOOL : hotkeys.SLIP_TOOL,
                    )}
                  >
                    <span className="flex items-center gap-0.5">
                      <span className="inline-flex items-center justify-center">
                        <SlipSlideFlyoutIcon className="w-3.5 h-3.5" />
                      </span>
                      <ChevronDown className="w-3 h-3 opacity-70" />
                    </span>
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start">
                  <DropdownMenuItem
                    onClick={() => setActiveTool(activeTool === 'slip' ? 'select' : 'slip')}
                  >
                    <ArrowRightLeft className="w-3.5 h-3.5" />
                    <span className="flex-1">{t('timeline.header.slipTool')}</span>
                    <span className="text-xs text-muted-foreground">
                      {formatHotkeyBinding(hotkeys.SLIP_TOOL)}
                    </span>
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => setActiveTool(activeTool === 'slide' ? 'select' : 'slide')}
                  >
                    <BetweenHorizontalEnd className="w-3.5 h-3.5" />
                    <span className="flex-1">{t('timeline.header.slideTool')}</span>
                    <span className="text-xs text-muted-foreground">
                      {formatHotkeyBinding(hotkeys.SLIDE_TOOL)}
                    </span>
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            ) : null}
          </div>

          <Separator orientation="vertical" className="h-4 mx-0.5" />

          <div className="flex items-center gap-0.5">
            <Button
              data-testid="timeline-undo-btn"
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={handleUndo}
              disabled={!canClickUndo}
              aria-label={undoCopy.ariaLabel}
              data-tooltip={withHotkeyTooltip(undoCopy.tooltip, hotkeys.UNDO)}
            >
              <Undo2 className="w-3.5 h-3.5" />
            </Button>
            <Button
              data-testid="timeline-redo-btn"
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={handleRedo}
              disabled={!canRedo}
              aria-label={
                redoLabel
                  ? t('timeline.header.redoWithLabel', { label: redoLabel })
                  : t('timeline.header.redo')
              }
              data-tooltip={withHotkeyTooltip(
                redoLabel
                  ? t('timeline.header.redoWithLabelTooltip', { label: redoLabel })
                  : t('timeline.header.redoTooltip'),
                hotkeys.REDO,
              )}
            >
              <Redo2 className="w-3.5 h-3.5" />
            </Button>
          </div>

          <Separator orientation="vertical" className="h-4 mx-0.5" />

          {/* In/Out Points */}
          <div className="flex items-center gap-0.5">
            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={() => setInPoint(usePlaybackStore.getState().currentFrame)}
              aria-label={t('timeline.header.setInPoint')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.setInPointTooltip'),
                hotkeys.MARK_IN,
              )}
            >
              <span className="text-sm font-bold" style={{ color: 'var(--color-timeline-in)' }}>
                [
              </span>
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={() => setOutPoint(usePlaybackStore.getState().currentFrame)}
              aria-label={t('timeline.header.setOutPoint')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.setOutPointTooltip'),
                hotkeys.MARK_OUT,
              )}
            >
              <span className="text-sm font-bold" style={{ color: 'var(--color-timeline-out)' }}>
                ]
              </span>
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={clearInOutPoints}
              disabled={inPoint === null && outPoint === null}
              aria-label={t('timeline.header.clearInOutPoints')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.clearInOutPointsTooltip'),
                hotkeys.CLEAR_IN_OUT,
              )}
            >
              <X className="w-3.5 h-3.5" />
            </Button>
          </div>

          <Separator orientation="vertical" className="h-4 mx-0.5" />

          {/* Markers */}
          <div className="flex items-center gap-0.5">
            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={() => addMarker(usePlaybackStore.getState().currentFrame)}
              aria-label={t('timeline.header.addMarker')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.addMarkerTooltip'),
                hotkeys.ADD_MARKER,
              )}
            >
              <Flag className="w-3.5 h-3.5" style={{ color: 'var(--color-timeline-marker)' }} />
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={() => {
                if (selectedMarkerId) {
                  removeMarker(selectedMarkerId)
                  clearSelection()
                }
              }}
              disabled={!selectedMarkerId}
              aria-label={t('timeline.header.removeSelectedMarker')}
              data-tooltip={withHotkeyTooltip(
                t('timeline.header.removeSelectedMarkerTooltip'),
                hotkeys.REMOVE_MARKER,
              )}
            >
              <FlagOff className="w-3.5 h-3.5" />
            </Button>

            <Button
              variant="ghost"
              size="icon"
              className="h-6 w-6"
              onClick={clearAllMarkers}
              disabled={!hasMarkers}
              aria-label={t('timeline.header.clearAllMarkers')}
              data-tooltip={t('timeline.header.clearAllMarkersTooltip')}
            >
              <X className="w-3.5 h-3.5" />
            </Button>
          </div>

          <Separator orientation="vertical" className="h-4 mx-0.5" />

          {/* Microphone voiceover */}
          <MicRecordControl />

          <SmoothEditControl />

          <Separator orientation="vertical" className="h-4 mx-0.5" />

          {/* Snap Toggle */}
          <Button
            variant="ghost"
            size="icon"
            className={`h-6 w-6 ${snapEnabled ? 'bg-primary text-primary-foreground hover:bg-primary/90' : ''}`}
            onClick={toggleSnap}
            aria-label={
              snapEnabled
                ? t('timeline.header.disableSnapping')
                : t('timeline.header.enableSnapping')
            }
            data-tooltip={withHotkeyTooltip(
              snapEnabled ? t('timeline.header.snapEnabled') : t('timeline.header.snapDisabled'),
              hotkeys.TOGGLE_SNAP,
            )}
          >
            <Magnet className="w-3.5 h-3.5" />
          </Button>

          <Button
            variant="ghost"
            size="icon"
            className={`h-6 w-6 ${
              audioSkimmingEnabled ? 'bg-primary text-primary-foreground hover:bg-primary/90' : ''
            }`}
            onClick={toggleAudioSkimming}
            aria-label={
              audioSkimmingEnabled
                ? t('timeline.header.disableAudioSkimming')
                : t('timeline.header.enableAudioSkimming')
            }
            aria-pressed={audioSkimmingEnabled}
            data-tooltip={
              audioSkimmingEnabled
                ? t('timeline.header.audioSkimmingEnabled')
                : t('timeline.header.audioSkimmingDisabled')
            }
          >
            <Volume2 className="w-3.5 h-3.5" />
          </Button>

          <Separator orientation="vertical" className="h-4 mx-0.5" />

          <InlineKeyframesToggle isOpen={inlineKeyframesOpen} onToggle={toggleEditKeyframePanel} />

          <Button
            variant="ghost"
            size="icon"
            className={`h-6 w-6 ${
              linkedSelectionEnabled ? 'bg-primary text-primary-foreground hover:bg-primary/90' : ''
            }`}
            onClick={() => setLinkedSelectionEnabled(!linkedSelectionEnabled)}
            aria-label={
              linkedSelectionEnabled
                ? t('timeline.header.disableLinkedSelection')
                : t('timeline.header.enableLinkedSelection')
            }
            aria-pressed={linkedSelectionEnabled}
            data-tooltip={t('timeline.header.linkedSelectionTooltip', {
              state: linkedSelectionEnabled
                ? t('timeline.header.linkedSelectionOn')
                : t('timeline.header.linkedSelectionOff'),
              shortcut: formatHotkeyBinding(hotkeys.TOGGLE_LINKED_SELECTION),
            })}
          >
            <Link2 className="w-3.5 h-3.5" />
          </Button>
        </div>
      </div>

      <TimelineZoomControls
        onZoomChange={onZoomChange}
        onZoomIn={onZoomIn}
        onZoomOut={onZoomOut}
        onZoomToFit={onZoomToFit}
      />
    </div>
  )
})
