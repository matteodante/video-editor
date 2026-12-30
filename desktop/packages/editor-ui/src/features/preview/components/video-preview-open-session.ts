import { bindPreviewLayers } from '@/shared/state/preview-bridge/preview-layers'
import type { EditorCommand, HostBridge, StreamInfo } from '@editor/host-bridge'
import {
  buildMinimalSessionPatch,
  useSessionStore,
  type CanonicalProjectDoc,
} from '@/features/preview/deps/timeline-store'
import type { TimelineItem } from '@/types/timeline'
import { createCaptionPreviewCommands, type LivePreviewCommandResult } from './video-preview-live-command'

const now = () => performance.timeOrigin + performance.now()
const MAX_OPEN_RETRIES = 5

export interface PreviewBox {
  width: number
  height: number
  scale: number
  projectWidth: number
  projectHeight: number
  projectFps: number
  quality: number
  compositionId?: string | null
  hdr?: boolean
}

export interface OpenedPreviewState {
  host: HostBridge
  box: PreviewBox
}

export type PreviewDiagEmit = (
  event: string,
  data?: Record<string, unknown>,
  level?: 'info' | 'warn' | 'error',
) => void

export interface PreviewOpenSessionParams {
  host: HostBridge
  box: PreviewBox
  openEngine: NonNullable<HostBridge['engine']>['open']
  openedRef: { current: OpenedPreviewState | null }
  openInFlightRef: { current: Promise<void> | null }
  buildDocument: () => CanonicalProjectDoc | null
  buildPreviewCommand?: () => LivePreviewCommandResult | null
  isTimelineLoading: () => boolean
  getActiveGizmoItemId: () => string | undefined
  isInteractiveDrag?: () => boolean
  getStreamInfoOnOpen: (info: StreamInfo & { generation: number }) => void
  onBeforeOpen?: () => void
  onRedraw: () => void
  onPreviewCommand?: () => void
  log: (line: string) => void
  record: (kind: string, value: unknown) => void
  emit?: PreviewDiagEmit
}

export function createPreviewOpenSession(params: PreviewOpenSessionParams) {
  const {
    host,
    box,
    openEngine,
    openedRef,
    openInFlightRef,
    buildDocument,
    buildPreviewCommand,
    isTimelineLoading,
    getActiveGizmoItemId,
    isInteractiveDrag,
    getStreamInfoOnOpen,
    onBeforeOpen,
    onRedraw,
    onPreviewCommand,
    log,
    record,
    emit,
  } = params

  let closed = false
  let scheduled = false
  let rafId: number | null = null
  let pendingAfterOpen = false
  let waitedForOpen: Promise<void> | null = null
  let retryTimer: ReturnType<typeof setTimeout> | null = null
  let openRetryCount = 0
  let pointerSeq = 0
  let latestMedia: Record<string, string> = {}
  let revision = 0
  let dragged: string | null = null
  let draggedAt: unknown = null
  let firstAt: unknown = null

  let lastSyncedDoc: CanonicalProjectDoc | null = null
  let lastPreviewCommandJson: string | null = null
  let wasInteractiveDrag = false
  const getCaptions = createCaptionPreviewCommands()
  const releaseLayers = bindPreviewLayers(host.document, () => getCaptions(useSessionStore.getState().lastCommittedDoc))
  let captionRevision: number | undefined

  const isOpenedForBox = () => openedRef.current?.host === host && openedRef.current?.box === box

  const open = (text: string, rev: number, _doc: CanonicalProjectDoc) => {
    onBeforeOpen?.()
    emit?.('open.start', {
      revision: rev,
      width: box.width,
      height: box.height,
      scale: box.scale,
      quality: box.quality,
      mediaCount: Object.keys(latestMedia).length,
    })
    const requestPromise = openEngine(
      text,
      rev,
      box.width,
      box.height,
      box.scale,
      box.quality,
      latestMedia,
      undefined,
      box.compositionId ?? undefined,
      box.hdr ? true : undefined,
    ).then(
      (info) => {
        if (openInFlightRef.current === requestPromise) {
          openInFlightRef.current = null
        }
        if (closed) return
        const sizeMismatched =
          (typeof info.projectWidth === 'number' && info.projectWidth !== box.projectWidth) ||
          (typeof info.projectHeight === 'number' && info.projectHeight !== box.projectHeight)
        if (sizeMismatched && openRetryCount < MAX_OPEN_RETRIES) {
          openedRef.current = null
          lastSyncedDoc = null
          const delayMs = openRetryCount === 0 ? 16 : Math.min(200, 32 * 2 ** (openRetryCount - 1))
          openRetryCount += 1
          emit?.(
            'open.size_mismatch',
            {
              generation: info.generation,
              openedWidth: info.projectWidth,
              openedHeight: info.projectHeight,
              expectedWidth: box.projectWidth,
              expectedHeight: box.projectHeight,
              attempt: openRetryCount,
            },
            'warn',
          )
          if (retryTimer !== null) clearTimeout(retryTimer)
          retryTimer = setTimeout(() => {
            retryTimer = null
            if (!closed) schedule()
          }, delayMs)
          return
        }
        openedRef.current = { host, box }
        openRetryCount = 0
        emit?.('open.ok', {
          generation: info.generation,
          frames: info.frames,
          width: info.width,
          height: info.height,
          rateNum: info.rate.num,
          rateDen: info.rate.den,
          preroll: info.preroll,
        })
        getStreamInfoOnOpen(info)
        if (pendingAfterOpen || getCaptions(useSessionStore.getState().lastCommittedDoc).length) {
          pendingAfterOpen = false
          schedule()
        }
      },
      (error: unknown) => {
        if (openInFlightRef.current === requestPromise) {
          openInFlightRef.current = null
        }
        if (closed) return
        const message = error instanceof Error ? error.message : String(error)
        log(`open failed: ${message}`)
        emit?.('open.error', { message, retry: openRetryCount }, 'error')
        openedRef.current = null
        lastSyncedDoc = null
        if (openRetryCount < MAX_OPEN_RETRIES) {
          const delayMs = openRetryCount === 0 ? 16 : Math.min(500, 50 * 2 ** (openRetryCount - 1))
          openRetryCount += 1
          emit?.('open.retry', { attempt: openRetryCount, delayMs }, 'warn')
          if (retryTimer !== null) clearTimeout(retryTimer)
          retryTimer = setTimeout(() => {
            retryTimer = null
            if (!closed) schedule()
          }, delayMs)
        }
      },
    )
    openInFlightRef.current = requestPromise
  }

  const push = () => {
    scheduled = false
    if (closed) return
    if (isTimelineLoading()) return
    if (openInFlightRef.current) {
      pendingAfterOpen = true
      const inFlight = openInFlightRef.current
      if (waitedForOpen !== inFlight) {
        waitedForOpen = inFlight
        void inFlight.finally(() => {
          if (!closed && pendingAfterOpen) {
            pendingAfterOpen = false
            schedule()
          }
        })
      }
      return
    }
    const sessionState = useSessionStore.getState()
    const interactiveDrag = Boolean(isInteractiveDrag?.()) || sessionState.transactionDepth > 0
    if (
      isOpenedForBox() &&
      host.session &&
      sessionState.sessionOpen
    ) {
      // Each native command starts from the committed session. Include the
      // temporary subtitles in the same command, including on open and undo.
      const captions = getCaptions(sessionState.lastCommittedDoc)
      if (captions.length && host.document.previewCommand && sessionState.transactionDepth === 0) {
        if (sessionState.hasPendingBridgeTasks) return
        const live = interactiveDrag ? buildPreviewCommand?.() : null
        const command: EditorCommand = {
          op: 'batch', cross_scope: true, commands: live ? [live.command, ...captions] : captions,
        }
        const serialized = JSON.stringify(command)
        if (captionRevision === sessionState.revision && serialized === lastPreviewCommandJson) return
        captionRevision = sessionState.revision
        lastSyncedDoc = sessionState.lastCommittedDoc
        lastPreviewCommandJson = serialized
        wasInteractiveDrag = true
        host.document.previewCommand(command, box.compositionId ?? undefined)
        onPreviewCommand?.()
        return
      }
      if (!interactiveDrag && wasInteractiveDrag) {
        if (sessionState.hasPendingBridgeTasks) return
        wasInteractiveDrag = false
        lastPreviewCommandJson = null
        lastSyncedDoc = sessionState.lastCommittedDoc ?? null
        if (host.document.clearPreviewPatch) {
          host.document.clearPreviewPatch(box.compositionId ?? undefined)
          onRedraw()
          return
        }
      }
      if (
        interactiveDrag &&
        sessionState.transactionDepth === 0 &&
        host.document.previewCommand &&
        buildPreviewCommand
      ) {
        const built = buildPreviewCommand()
        if (built) {
          wasInteractiveDrag = true
          const active = getActiveGizmoItemId()
          if (active) dragged = active
          if (built.draggedAt) draggedAt = built.draggedAt
          const serialized = JSON.stringify(built.command)
          if (serialized === lastPreviewCommandJson) return
          lastPreviewCommandJson = serialized
          revision += 1
          host.document.previewCommand(built.command, box.compositionId ?? undefined)
          record('push', {
            revision,
            at: now(),
            kind: 'previewCommand',
            pointer: pointerSeq,
            dragged: draggedAt,
            first: firstAt,
          })
          onPreviewCommand?.()
          return
        }
      }
    }

    const file = buildDocument()
    if (!file) return
    latestMedia = ((file as { media?: Record<string, string> }).media) ?? {}
    const active = getActiveGizmoItemId()
    if (active) dragged = active
    const item = dragged ? (file.timeline.items as TimelineItem[]).find((i) => i.id === dragged) : undefined
    const at = (i: TimelineItem | undefined) => {
      const live = (i as (TimelineItem & { livePreview?: { transform?: { x?: number; y?: number } } }) | undefined)?.livePreview?.transform
      return i ? { x: live?.x ?? i.transform?.x, y: live?.y ?? i.transform?.y } : null
    }
    draggedAt = item ? { id: item.id, ...at(item) } : null
    const first = at((file.timeline.items as TimelineItem[]).find((i) => i.id === 'v0'))
    firstAt = first ? { x: first.x ?? 0, y: first.y ?? 0 } : null
    if (!isOpenedForBox()) {
      lastSyncedDoc = null
      lastPreviewCommandJson = null
    }
    const committedDoc = sessionState.lastCommittedDoc
    if (!interactiveDrag && wasInteractiveDrag) {
      if (sessionState.hasPendingBridgeTasks) return
      wasInteractiveDrag = false
      lastPreviewCommandJson = null
      lastSyncedDoc = file
      if (isOpenedForBox() && host.document.clearPreviewPatch) {
        host.document.clearPreviewPatch(box.compositionId ?? undefined)
        onRedraw()
        return
      }
    }
    if (
      lastSyncedDoc !== null &&
      host.session &&
      sessionState.sessionOpen &&
      !interactiveDrag
    ) {
      lastSyncedDoc = file
      return
    }
    if (interactiveDrag) {
      wasInteractiveDrag = true
    }

    const patchBase = lastSyncedDoc ?? (interactiveDrag ? committedDoc : null)
    const patch = patchBase ? buildMinimalSessionPatch(patchBase, file) : null
    if (lastSyncedDoc && patch && patch.ops.length === 0) return

    const before = revision
    revision += 1
    if (patch && isOpenedForBox()) {
      // A transaction patch replaces the last command, even if Escape leaves
      // the session revision unchanged. Resend the committed overlay afterwards.
      lastPreviewCommandJson = null
      host.document.patch(JSON.stringify(patch), revision, latestMedia)
      record('push', { revision, at: now(), kind: 'patch', pointer: pointerSeq, dragged: draggedAt, first: firstAt })
    } else if (!isOpenedForBox()) {
      if (host.session && sessionState.sessionOpen && sessionState.hasPendingBridgeTasks) {
        return
      }
      open(JSON.stringify(file), revision, file)
      record('push', { revision, at: now(), kind: 'snapshot', pointer: pointerSeq, dragged: draggedAt, first: firstAt })
    } else if (!host.session || !sessionState.sessionOpen) {
      host.document.snapshot(JSON.stringify(file), revision, latestMedia)
      record('push', { revision, at: now(), kind: 'snapshot', pointer: pointerSeq, dragged: draggedAt, first: firstAt })
    }
    lastSyncedDoc = file
    if (revision !== before && before !== 0 && isOpenedForBox()) onRedraw()
  }

  const schedule = () => {
    if (scheduled || closed) return
    scheduled = true
    if (
      (isInteractiveDrag?.() || useSessionStore.getState().transactionDepth > 0) &&
      typeof requestAnimationFrame === 'function'
    ) {
      rafId = requestAnimationFrame(() => {
        rafId = null
        push()
      })
    } else {
      queueMicrotask(push)
    }
  }

  const notePointer = (event: MouseEvent) => {
    pointerSeq += 1
    record('pointer', { seq: pointerSeq, at: performance.timeOrigin + event.timeStamp, x: event.clientX, y: event.clientY })
  }

  const dispose = () => {
    closed = true
    releaseLayers()
    if (rafId !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(rafId)
      rafId = null
    }
    if (retryTimer !== null) {
      clearTimeout(retryTimer)
      retryTimer = null
    }
  }

  return {
    push,
    schedule,
    notePointer,
    dispose,
    getDragged: () => dragged,
    getDraggedAt: () => draggedAt,
  }
}
