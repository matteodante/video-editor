import { memo, useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Check, ChevronDown, Monitor, MonitorOff, RefreshCw } from 'lucide-react'
import type { SecondMonitorState, TransmitDisplayInfo } from '@editor/host-bridge'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Separator } from '@/components/ui/separator'
import { getHostBridge } from '@/studio/desktop/bridge'
import { usePreviewBridgeStore } from '@/shared/state/preview-bridge'
import { usePreviewCacheStore } from '@/shared/state/preview-cache'
import { usePlaybackStore } from '@/shared/state/playback'
import { useWorkspacesStore } from '../store'
import { cn } from '@/shared/ui/cn'

export const SecondMonitorControl = memo(function SecondMonitorControl() {
  const { t } = useTranslation()
  const bridge = getHostBridge()?.secondMonitor ?? null
  const [state, setState] = useState<SecondMonitorState>({
    open: false,
    displayId: null,
    fullscreen: false,
    displays: [],
  })
  const [openMenu, setOpenMenu] = useState(false)
  const [busy, setBusy] = useState(false)
  const externalOnly = useWorkspacesStore((s) => s.externalOnly)
  const setExternalOnly = useWorkspacesStore((s) => s.setExternalOnly)

  useEffect(() => {
    if (!state.open) setExternalOnly(false)
  }, [state.open, setExternalOnly])

  const refreshState = useCallback(async () => {
    if (!bridge) return
    try {
      const next = await bridge.getState()
      setState(next)
    } catch {
      // Ignore if shell is tearing down.
    }
  }, [bridge])

  useEffect(() => {
    if (!bridge) return
    void refreshState()
    const channel = new BroadcastChannel('editor-transmit-ready')
    let deferredRedraw = false

    const postTransport = () => {
      const pb = usePlaybackStore.getState()
      channel.postMessage({
        type: 'transport',
        playing: pb.isPlaying && pb.playbackRate > 0,
        playbackRate: pb.playbackRate > 0 ? pb.playbackRate : 1,
      })
    }

    const requestRedrawOrDefer = () => {
      if (usePlaybackStore.getState().isPlaying) {
        deferredRedraw = false
        return
      }
      if (usePreviewCacheStore.getState().active) {
        deferredRedraw = true
        return
      }
      deferredRedraw = false
      usePreviewBridgeStore.getState().requestRedraw?.()
    }

    channel.onmessage = (event) => {
      const data = event.data as { type?: unknown } | string | null
      const isReady = data === 'ready' || (typeof data === 'object' && data !== null && data.type === 'ready')
      if (!isReady) return
      postTransport()
      requestRedrawOrDefer()
    }

    let prevPlaying = usePlaybackStore.getState().isPlaying
    let prevRate = usePlaybackStore.getState().playbackRate
    const unsubPlayback = usePlaybackStore.subscribe((pb) => {
      if (pb.isPlaying !== prevPlaying || pb.playbackRate !== prevRate) {
        prevPlaying = pb.isPlaying
        prevRate = pb.playbackRate
        if (pb.isPlaying) deferredRedraw = false
        postTransport()
      }
    })
    const unsubCache = usePreviewCacheStore.subscribe((cache) => {
      if (!cache.active && deferredRedraw) {
        deferredRedraw = false
        if (!usePlaybackStore.getState().isPlaying) {
          usePreviewBridgeStore.getState().requestRedraw?.()
        }
      }
    })
    const unsubscribe = bridge.onStateChange(setState)
    return () => {
      unsubscribe()
      unsubPlayback()
      unsubCache()
      channel.close()
    }
  }, [bridge, refreshState])

  if (!bridge) {
    return null
  }

  const handleToggle = async () => {
    setBusy(true)
    try {
      const next = await bridge.toggle()
      setState(next)
    } finally {
      setBusy(false)
    }
  }

  const handleSelectDisplay = async (display: TransmitDisplayInfo, fullscreen: boolean) => {
    setBusy(true)
    try {
      const next = await bridge.open({ displayId: display.id, fullscreen })
      setState(next)
      setOpenMenu(false)
    } finally {
      setBusy(false)
    }
  }

  const handleCloseTransmit = async () => {
    setBusy(true)
    try {
      const next = await bridge.close()
      setState(next)
      setOpenMenu(false)
    } finally {
      setBusy(false)
    }
  }

  const singleDisplay = state.displays.length <= 1

  return (
    <div className="flex items-center">
      <Button
        type="button"
        variant={state.open ? 'secondary' : 'outline'}
        size="icon"
        disabled={busy}
        onClick={() => void handleToggle()}
        data-testid="second-monitor-toggle-btn"
        aria-pressed={state.open}
        aria-label={t('workspaces.transmit.toggleAria')}
        data-tooltip={
          state.open ? t('workspaces.transmit.stopTooltip') : t('workspaces.transmit.startTooltip')
        }
        data-tooltip-side="bottom"
        className={cn(
          'relative h-7 w-7 rounded-r-none border-r-0',
          state.open && 'border-primary/50 bg-primary/15 text-primary',
        )}
      >
        <Monitor className="h-3.5 w-3.5" />
        {state.open && (
          <span
            className="absolute right-1 top-1 h-1.5 w-1.5 rounded-full bg-emerald-500"
            aria-hidden="true"
          />
        )}
      </Button>

      <Popover
        open={openMenu}
        onOpenChange={(next) => {
          setOpenMenu(next)
          if (next) void refreshState()
        }}
      >
        <PopoverTrigger asChild>
          <Button
            type="button"
            variant={state.open ? 'secondary' : 'outline'}
            size="icon"
            disabled={busy}
            className={cn(
              'h-7 w-5 rounded-l-none px-0',
              state.open && 'border-primary/50 bg-primary/15 text-primary',
            )}
            data-testid="second-monitor-picker-trigger"
            aria-label={t('workspaces.transmit.selectDisplayAria')}
            data-tooltip={t('workspaces.transmit.selectDisplayAria')}
            data-tooltip-side="bottom"
          >
            <ChevronDown className="h-3 w-3" />
          </Button>
        </PopoverTrigger>

        <PopoverContent align="end" sideOffset={8} className="max-h-[var(--radix-popover-content-available-height)] w-72 overflow-y-auto p-2.5">
          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold">{t('workspaces.transmit.menuTitle')}</span>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="h-6 w-6"
                onClick={() => void refreshState()}
                aria-label={t('workspaces.transmit.refreshDisplays')}
              >
                <RefreshCw className="h-3 w-3" />
              </Button>
            </div>

            {singleDisplay && (
              <p className="text-[11px] text-muted-foreground">
                {t('workspaces.transmit.singleDisplayHint')}
              </p>
            )}

            <div className="space-y-1">
              {state.displays.map((display) => {
                const isSelected = state.open && state.displayId === display.id
                return (
                  <div
                    key={display.id}
                    className="flex flex-col gap-1 rounded-md border border-border/60 p-1.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-xs font-medium">{display.label}</span>
                      {display.primary && (
                        <span className="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">
                          {t('workspaces.transmit.primaryBadge')}
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-1">
                      <Button
                        type="button"
                        size="sm"
                        variant={isSelected && state.fullscreen ? 'default' : 'secondary'}
                        className="h-6 flex-1 gap-1 text-[11px]"
                        disabled={busy}
                        data-testid={`transmit-display-fullscreen-${display.id}`}
                        onClick={() => void handleSelectDisplay(display, true)}
                      >
                        {isSelected && state.fullscreen && <Check className="h-3 w-3" />}
                        {t('workspaces.transmit.fullscreen')}
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant={isSelected && !state.fullscreen ? 'default' : 'outline'}
                        className="h-6 flex-1 gap-1 text-[11px]"
                        disabled={busy}
                        data-testid={`transmit-display-windowed-${display.id}`}
                        onClick={() => void handleSelectDisplay(display, false)}
                      >
                        {isSelected && !state.fullscreen && <Check className="h-3 w-3" />}
                        {t('workspaces.transmit.windowed')}
                      </Button>
                    </div>
                  </div>
                )
              })}
            </div>

            {state.open && (
              <>
                <Separator />
                <label className="flex cursor-pointer items-center gap-2 px-2 py-1 text-xs">
                  <input
                    type="checkbox"
                    checked={externalOnly}
                    disabled={busy}
                    data-testid="transmit-external-only"
                    className="accent-primary"
                    onChange={(event) => setExternalOnly(event.currentTarget.checked)}
                  />
                  {t('workspaces.transmit.externalOnly')}
                </label>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-7 w-full justify-start gap-2 text-xs text-destructive hover:text-destructive"
                  onClick={() => void handleCloseTransmit()}
                  data-testid="transmit-stop-btn"
                >
                  <MonitorOff className="h-3.5 w-3.5" />
                  {t('workspaces.transmit.stop')}
                </Button>
              </>
            )}
          </div>
        </PopoverContent>
      </Popover>
    </div>
  )
})
