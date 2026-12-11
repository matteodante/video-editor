import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { VideoViewport } from '@/VideoViewport'
import { getHostBridge } from '@/studio/desktop/bridge'

/**
 * Clean, zero-chrome video transmit surface rendered inside the dedicated second-monitor
 * Electron BrowserWindow, subscribed to the `second-monitor` keyed SurfaceTable stream.
 */
export function SecondMonitorTransmitView() {
  const { t } = useTranslation()
  const host = getHostBridge()
  const [size, setSize] = useState(() => ({
    width: typeof window !== 'undefined' ? Math.max(1, window.innerWidth) : 1920,
    height: typeof window !== 'undefined' ? Math.max(1, window.innerHeight) : 1080,
  }))
  const [showHint, setShowHint] = useState(false)

  useEffect(() => {
    const onResize = () => {
      setSize({
        width: Math.max(1, window.innerWidth),
        height: Math.max(1, window.innerHeight),
      })
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        void host?.secondMonitor?.close()
      }
    }
    let hideTimer: ReturnType<typeof setTimeout> | null = null
    const onMouseMove = () => {
      setShowHint(true)
      if (hideTimer !== null) clearTimeout(hideTimer)
      hideTimer = setTimeout(() => setShowHint(false), 2000)
    }

    window.addEventListener('resize', onResize)
    window.addEventListener('keydown', onKeyDown)
    window.addEventListener('mousemove', onMouseMove)
    return () => {
      window.removeEventListener('resize', onResize)
      window.removeEventListener('keydown', onKeyDown)
      window.removeEventListener('mousemove', onMouseMove)
      if (hideTimer !== null) clearTimeout(hideTimer)
    }
  }, [host])

  if (!host) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-black text-sm text-zinc-400">
        {t('workspaces.transmit.waitingStream')}
      </div>
    )
  }

  return (
    <div
      className="relative h-screen w-screen overflow-hidden bg-black select-none"
      data-testid="second-monitor-transmit-view"
    >
      <VideoViewport
        host={host}
        width={size.width}
        height={size.height}
        playing
        streamKey="second-monitor"
      />
      {showHint && (
        <div className="pointer-events-none fixed right-4 bottom-4 rounded bg-black/70 px-2.5 py-1 text-xs text-zinc-200">
          {t('workspaces.transmit.escHint')}
        </div>
      )}
    </div>
  )
}
