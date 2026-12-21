import { useEffect, useMemo, useState } from 'react'
import type { MediaPipelineBridge } from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { isColorGradeEntry } from '@/shared/state/grade-clipboard'
import { getResolvedPlaybackFrame, usePlaybackStore } from '@/shared/state/playback'
import { usePreviewCacheStore } from '@/shared/state/preview-cache'
import { getHostBridge } from '@/studio/desktop/bridge'
import type { ItemEffect } from '@/types/effects'
import type { TimelineItem } from '@/types/timeline'
import { useGizmoStore } from '../stores/gizmo-store'
import { useProjectStore } from '../deps/projects-contract'
import {
  useCompositionNavigationStore,
  useSessionStore,
  type CanonicalProjectDoc,
} from '../deps/timeline-store'

type FrameRenderer = NonNullable<MediaPipelineBridge['renderProjectFrame']>
type BuildDocument = () => CanonicalProjectDoc | null

function bypassGrade(stack: ItemEffect[]) {
  return stack.map((entry) => entry.enabled && isColorGradeEntry(entry)
    ? { ...entry, enabled: false }
    : entry)
}

function beforeItem(item: TimelineItem & { livePreview?: { effects?: ItemEffect[] } }) {
  const { effects, livePreview } = item
  if (!effects && !livePreview?.effects) return item
  return {
    ...item,
    ...(effects && { effects: bypassGrade(effects) }),
    ...(livePreview?.effects && {
      livePreview: { ...livePreview, effects: bypassGrade(livePreview.effects) },
    }),
  }
}

/** Render a separate still. A preview patch would change the playing stream and invalidate its cache. */
export function createGradeFrameRenderer(
  render: FrameRenderer,
  buildDocument: BuildDocument,
  onError: (error: unknown) => void,
) {
  let pending = Promise.resolve()
  return (frame: number, show: (src: string) => void) => {
    let cancelled = false
    // Wait for scrubbing to settle. Never queue a second native render while the first is running.
    const timer = setTimeout(() => {
      pending = pending.then(async () => {
        if (cancelled) return
        const doc = buildDocument()
        if (!doc) return
        const timeline = {
          ...doc.timeline,
          items: doc.timeline.items.map(beforeItem),
          compositions: doc.timeline.compositions?.map((comp) => ({
            ...comp,
            items: comp.items?.map(beforeItem),
          })),
        }
        const src = await render(JSON.stringify({ ...doc, timeline }), frame, doc.media)
        if (!cancelled) show(src)
      }).catch((error: unknown) => {
        if (!cancelled) onError(error)
      })
    }, 100)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }
}

function comparisonFailed(error: unknown) {
  useGizmoStore.getState().setColorGradeComparisonMode('off')
  const message = error instanceof Error ? error.message : String(error)
  toast.error(i18n.t('preview.previewRender.prerender.error', { message }))
}

function ComparisonStill({
  render, buildDocument, split,
}: { render: FrameRenderer; buildDocument: BuildDocument; split: boolean }) {
  const position = useGizmoStore((s) => s.colorGradeSplitPosition)
  const frame = usePlaybackStore((s) => getResolvedPlaybackFrame({ ...s, displayedFrame: null }))
  const projectId = useProjectStore((s) => s.currentProject?.id)
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const revision = useSessionStore((s) => s.revision)
  const key = JSON.stringify([projectId, compositionId, revision, frame])
  const [still, setStill] = useState<{ key: string; src: string } | null>(null)
  const request = useMemo(
    () => createGradeFrameRenderer(render, buildDocument, comparisonFailed),
    [render, buildDocument],
  )

  useEffect(() => request(frame, (src) => setStill({ key, src })), [request, key, frame])
  if (still?.key !== key) return null
  return (
    <img
      data-testid="grade-comparison-frame"
      className="absolute inset-0 h-full w-full pointer-events-none"
      alt=""
      draggable={false}
      src={still.src}
      style={{ clipPath: split ? `inset(0 ${100 * (1 - position)}% 0 0)` : undefined }}
    />
  )
}

export function GradeComparisonFrame({ buildDocument }: { buildDocument: BuildDocument }) {
  const mode = useGizmoStore((s) => s.colorGradeComparisonMode)
  const playing = usePlaybackStore((s) => s.isPlaying)
  const rendering = usePreviewCacheStore((s) => s.active)
  const render = getHostBridge()?.media?.renderProjectFrame
  if (mode === 'off' || playing || rendering || !render) return null
  return <ComparisonStill render={render} buildDocument={buildDocument} split={mode === 'split'} />
}
