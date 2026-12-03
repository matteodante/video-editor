import React, { useEffect, useMemo, useRef, useState } from 'react'
import { AbsoluteFill, useSequenceContext } from '@/_legacy/runtime/composition-runtime/deps/player'
import { useVideoConfig } from '../../hooks/use-player-compat'
import {
  LottieRenderer,
  mapTimelineFrameToLottieFrame,
} from '@/_legacy/infrastructure/lottie/lottie-frame-provider'
import { resolveLottieRenderSpec } from '@/_legacy/infrastructure/lottie/lottie-text'
import type { LottieItem } from '@/types/timeline'

interface LottiePlayerProps {
  item: LottieItem
}

export const LottiePlayer: React.FC<LottiePlayerProps> = ({ item }) => {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const rendererRef = useRef<LottieRenderer | null>(null)
  const [loaded, setLoaded] = useState(false)
  const [failed, setFailed] = useState(false)

  const sequenceContext = useSequenceContext()
  const localFrame = sequenceContext?.localFrame ?? 0
  const { fps } = useVideoConfig()

  const overridesKey = useMemo(
    () =>
      JSON.stringify({
        a: item.animationId ?? null,
        m: item.themeId ?? null,
        t: item.textOverrides ?? null,
        c: item.colorOverrides ?? null,
        s: item.slotOverrides ?? null,
      }),
    [item.animationId, item.themeId, item.textOverrides, item.colorOverrides, item.slotOverrides],
  )

  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas || !item.src) return

    setLoaded(false)
    setFailed(false)

    let cancelled = false
    let renderer: LottieRenderer | null = null

    void (async () => {
      const spec = await resolveLottieRenderSpec(item.src, item)
      if (cancelled) return
      renderer = new LottieRenderer({
        canvas,
        autoResize: true,
        themeData: spec.themeData ?? undefined,
        slots: spec.slots ?? undefined,
        ...(spec.data ? { data: spec.data } : { src: item.src }),
      })
      rendererRef.current = renderer
      await renderer.ready
      if (cancelled) return
      if (renderer.isLoaded) setLoaded(true)
      else setFailed(true)
    })()

    return () => {
      cancelled = true
      renderer?.destroy()
      rendererRef.current = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- overridesKey stands in for item.textOverrides
  }, [item.src, overridesKey])

  useEffect(() => {
    const renderer = rendererRef.current
    if (!renderer || !loaded) return
    const lottieFrame = mapTimelineFrameToLottieFrame({
      localFrame,
      projectFps: fps,
      speed: item.speed ?? 1,
      totalFrames: item.totalFrames,
      frameRate: item.frameRate,
      loop: item.loop ?? true,
      reversed: item.reversed,
      loopMode: item.loopMode,
      segmentStart: item.segmentStart,
      segmentEnd: item.segmentEnd,
    })
    renderer.renderFrame(lottieFrame)
  }, [
    localFrame,
    loaded,
    fps,
    item.speed,
    item.totalFrames,
    item.frameRate,
    item.loop,
    item.reversed,
    item.loopMode,
    item.segmentStart,
    item.segmentEnd,
  ])

  if (failed) {
    return (
      <AbsoluteFill
        style={{
          backgroundColor: '#1a1a1a',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
        }}
      >
        <span style={{ color: '#ff6b6b', fontSize: 14 }}>Lottie load failed</span>
      </AbsoluteFill>
    )
  }

  return (
    <AbsoluteFill>
      <canvas ref={canvasRef} style={{ width: '100%', height: '100%', display: 'block' }} />
    </AbsoluteFill>
  )
}
