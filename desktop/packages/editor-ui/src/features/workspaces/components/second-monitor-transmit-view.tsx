import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { StreamInfo } from '@editor/host-bridge'
import { VideoViewport } from '@/VideoViewport'
import { resolveViewportStream } from '@/viewport/stream'
import { getHostBridge } from '@/studio/desktop/bridge'

interface TransmitStreamIdentity {
  generation: number
  hdr: boolean
  aspect: number
}

function readStreamGeneration(info: StreamInfo): number | null {
  const candidate = (info as StreamInfo & { generation?: unknown }).generation
  return typeof candidate === 'number' && Number.isFinite(candidate) ? candidate : null
}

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
  const [streamIdentity, setStreamIdentity] = useState<TransmitStreamIdentity>({
    generation: 0,
    hdr: false,
    aspect: 16 / 9,
  })
  const [transport, setTransport] = useState<{ playing: boolean; playbackRate: number }>({
    playing: false,
    playbackRate: 1,
  })

  useEffect(() => {
    if (typeof BroadcastChannel === 'undefined') return
    const channel = new BroadcastChannel('editor-transmit-ready')
    channel.onmessage = (event) => {
      const payload = event.data as { type?: unknown; playing?: unknown; playbackRate?: unknown } | null
      if (!payload || typeof payload !== 'object' || payload.type !== 'transport') return
      const nextPlaying = payload.playing === true
      const nextRate =
        typeof payload.playbackRate === 'number' && Number.isFinite(payload.playbackRate) && payload.playbackRate > 0
          ? payload.playbackRate
          : 1
      setTransport((prev) =>
        prev.playing === nextPlaying && prev.playbackRate === nextRate
          ? prev
          : { playing: nextPlaying, playbackRate: nextRate },
      )
    }
    return () => {
      channel.close()
    }
  }, [])

  useEffect(() => {
    if (!host) return
    let active = true
    const stream = resolveViewportStream(host, undefined, 'second-monitor')

    const syncStreamInfo = () => {
      void stream
        .info()
        .then((info) => {
          if (!active) return
          const nextHdr = Boolean(info.hdr)
          const nextGen = readStreamGeneration(info)
          const width = info.projectWidth || info.width
          const height = info.projectHeight || info.height
          setStreamIdentity((prev) => {
            const resolvedGen = nextGen ?? (prev.hdr !== nextHdr ? prev.generation + 1 : prev.generation)
            const aspect = width > 0 && height > 0 ? width / height : prev.aspect
            if (prev.generation === resolvedGen && prev.hdr === nextHdr && prev.aspect === aspect) return prev
            return { generation: resolvedGen, hdr: nextHdr, aspect }
          })
        })
        .catch(() => {
          // Stream may not be open yet while project is loading.
        })
    }

    syncStreamInfo()
    const unsubState = host.secondMonitor?.onStateChange?.(() => syncStreamInfo())
    const pollId = window.setInterval(syncStreamInfo, 1000)

    return () => {
      active = false
      unsubState?.()
      window.clearInterval(pollId)
    }
  }, [host])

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

  const width = Math.min(size.width, size.height * streamIdentity.aspect)
  return (
    <div
      className="relative grid place-items-center h-screen w-screen overflow-hidden bg-black select-none"
      data-testid="second-monitor-transmit-view"
    >
      <VideoViewport
        key={`${streamIdentity.generation}-${streamIdentity.hdr ? 'hdr' : 'sdr'}`}
        host={host}
        width={Math.round(width)}
        height={Math.round(width / streamIdentity.aspect)}
        onReady={() => {
          // A paused frame may predate this subscription. Ask the owner of the stream for current transport state and a frame.
          const channel = new BroadcastChannel('editor-transmit-ready')
          channel.postMessage({ type: 'ready' })
          channel.close()
        }}
        playing={transport.playing}
        playbackRate={transport.playbackRate}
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
