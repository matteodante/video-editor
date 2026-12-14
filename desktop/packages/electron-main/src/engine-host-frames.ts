import type { UtilityProcess } from 'electron'
import {
  isViewportKey,
  type MediaViewerKey,
  type ViewportAttachment,
  type ViewportKey,
} from '@editor/host-bridge'
import {
  absNow,
  type EngineHostOptions,
  type EnginePlaybackInfo,
  type MainAddon,
  type NativeSurfaceTable,
  type ViewerRecord,
} from './engine-host-env'
import { sendEngineFrame } from './frames'

interface InFlightSlotEntry {
  openGen: number
  slot: number
  generation: number
  n: number
  request: number
  sentAt: number
  release: () => void
}

export interface ProgramFrameState {
  viewportTables: Map<ViewportKey, { table: NativeSurfaceTable; attachment: ViewportAttachment }>
  inFlightSlots: Map<string, InFlightSlotEntry>
  scopeSlotsOut: Map<string, () => void>
  drainWaiters: Set<() => void>
  framesDelivered: number
  framesDroppedStaleReq: number
  framesDroppedStaleGen: number
  framesDroppedNoTarget: number
  lastFrameN: number | null
  lastFrameRequest: number | null
  lastFrameRevision: number | null
  lastFrameAt: number | null
}

export interface FrameDeliveryHostView {
  readonly options: EngineHostOptions
  readonly child: UtilityProcess | null
  readonly workerReady: boolean
  readonly workerEpoch: number
  readonly activeOpenGeneration: number
  readonly activeInfo: EnginePlaybackInfo | null
  readonly openInFlight: boolean
  readonly lastRequest: number
  readonly lastSeekFrame: number
  framesSendErrors: number
  post(msg: Record<string, unknown>): void
}

export function createProgramFrameState(): ProgramFrameState {
  return {
    viewportTables: new Map(),
    inFlightSlots: new Map(),
    scopeSlotsOut: new Map(),
    drainWaiters: new Set(),
    framesDelivered: 0,
    framesDroppedStaleReq: 0,
    framesDroppedStaleGen: 0,
    framesDroppedNoTarget: 0,
    lastFrameN: null,
    lastFrameRequest: null,
    lastFrameRevision: null,
    lastFrameAt: null,
  }
}

export function notifySlotsDrained(state: ProgramFrameState): void {
  if (state.inFlightSlots.size > 0 || state.scopeSlotsOut.size > 0) return
  if (state.drainWaiters.size === 0) return
  const waiters = [...state.drainWaiters]
  state.drainWaiters.clear()
  for (const resolve of waiters) resolve()
}

export function waitForInFlightSlotsDrain(state: ProgramFrameState, timeoutMs: number): Promise<void> {
  if (state.inFlightSlots.size === 0 && state.scopeSlotsOut.size === 0) {
    return Promise.resolve()
  }
  return new Promise<void>((resolve) => {
    let settled = false
    const finish = () => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      state.drainWaiters.delete(finish)
      resolve()
    }
    const timer = setTimeout(finish, timeoutMs)
    state.drainWaiters.add(finish)
  })
}

export function clearViewportTables(state: ProgramFrameState): void {
  for (const entry of state.viewportTables.values()) {
    entry.table.clear()
  }
  state.viewportTables.clear()
}

export function setViewportTable(
  state: ProgramFrameState,
  SurfaceTableCtor: MainAddon['SurfaceTable'],
  childPid: number,
  attachment: ViewportAttachment,
): void {
  const table = new SurfaceTableCtor([...attachment.surfaceIds], childPid)
  const prev = state.viewportTables.get(attachment.viewportKey)
  if (prev) prev.table.clear()
  state.viewportTables.set(attachment.viewportKey, { table, attachment })
}

function isImportedSharedTextureError(err: unknown): boolean {
  return (
    typeof err === 'object' &&
    err !== null &&
    'sharedTextureImported' in err &&
    (err as { sharedTextureImported?: unknown }).sharedTextureImported === true
  )
}

function releaseMessageFor(
  viewportKey: ViewportKey,
  openGen: number,
  slot: number,
  generation: number,
): Record<string, unknown> {
  if (viewportKey === 'program') {
    return { type: 'release', openGeneration: openGen, slot, generation }
  }
  if (viewportKey === 'scopes') {
    return { type: 'releaseScope', openGeneration: openGen, slot, generation }
  }
  return { type: 'releaseViewport', viewportKey, openGeneration: openGen, slot, generation }
}

export function deliverProgramFrame(
  host: FrameDeliveryHostView,
  state: ProgramFrameState,
  msg: Record<string, unknown>,
): void {
  const rawKey = String(msg.viewportKey ?? 'program')
  const viewportKey: ViewportKey = isViewportKey(rawKey) ? rawKey : 'program'
  const openGen = Number(msg.openGeneration)
  const slot = Number(msg.slot)
  const generation = Number(msg.generation)
  const request = Number(msg.request)
  const n = Number(msg.n)
  const entry = state.viewportTables.get(viewportKey)
  if (openGen !== host.activeOpenGeneration || !entry || !host.activeInfo) {
    state.framesDroppedStaleGen += 1
    if (openGen > host.activeOpenGeneration && host.child && host.workerReady) {
      host.post(releaseMessageFor(viewportKey, openGen, slot, generation))
    }
    host.options.onDiag?.('engine', 'frame.drop', {
      reason: 'staleGen',
      viewportKey,
      n,
      slot,
      request,
      msgOpenGen: openGen,
      activeOpenGen: host.activeOpenGeneration,
    })
    return
  }
  if (viewportKey === 'program' && Number.isFinite(request) && host.lastRequest > 0 && request < host.lastRequest) {
    state.framesDroppedStaleReq += 1
    host.post(releaseMessageFor(viewportKey, openGen, slot, generation))
    return
  }
  const target = host.options.getTargetFrame()
  if (!target) {
    state.framesDroppedNoTarget += 1
    host.options.onDiag?.('engine', 'frame.drop', { reason: 'noTarget', viewportKey, n, slot, request }, 'warn')
    host.post(releaseMessageFor(viewportKey, openGen, slot, generation))
    return
  }
  const receivedAt = absNow()
  const sentAt = Number(msg.sentAt ?? receivedAt)
  const readyAt = Number(msg.ready ?? receivedAt)
  const ipcHopMs = Math.max(0, receivedAt - sentAt)
  const readyToMainMs = Math.max(0, receivedAt - readyAt)
  const revision = Number(msg.revision)
  if (ipcHopMs > 50 || readyToMainMs > 100) {
    host.options.onDiag?.(
      'engine',
      'frame.slow',
      {
        viewportKey,
        n,
        slot,
        request,
        revision,
        ipcHopMs: Math.round(ipcHopMs),
        readyToMainMs: Math.round(readyToMainMs),
      },
      'warn',
    )
  }
  if (viewportKey === 'program') {
    host.options.onFrameDelivered?.({
      n,
      request,
      revision,
      at: receivedAt,
      ready: readyAt,
      ipcHopMs,
    })
  }
  let handle: Buffer
  try {
    handle = entry.table.handleFor(slot)
  } catch {
    host.options.onDiag?.('engine', 'frame.drop', { reason: 'handleForErr', viewportKey, n, slot, request }, 'error')
    host.post(releaseMessageFor(viewportKey, openGen, slot, generation))
    return
  }
  if (viewportKey === 'program') {
    state.framesDelivered += 1
    state.lastFrameN = n
    state.lastFrameRequest = request
    state.lastFrameRevision = revision
    state.lastFrameAt = receivedAt
  }
  const workerEpoch = host.workerEpoch
  const slotKey = `${workerEpoch}:${openGen}:${viewportKey}:${slot}:${generation}`
  let releaseSent = false
  const worker = host.child
  const sendRelease = () => {
    if (releaseSent) return
    releaseSent = true
    if (state.inFlightSlots.get(slotKey)?.release === sendRelease) state.inFlightSlots.delete(slotKey)
    if (host.workerEpoch === workerEpoch && host.child === worker) {
      host.post(releaseMessageFor(viewportKey, openGen, slot, generation))
    }
    notifySlotsDrained(state)
  }
  state.inFlightSlots.set(slotKey, { openGen, slot, generation, n, request, sentAt: receivedAt, release: sendRelease })
  const pixelFormat = entry.attachment.pixelFormat === 'rgbaf16' ? 'rgbaf16' : 'bgra'
  sendEngineFrame(
    target,
    {
      viewportKey,
      n,
      tick: Number(msg.tick),
      revision,
      request,
      fromCache: Boolean(msg.fromCache),
      handle: Uint8Array.from(handle),
      width: entry.attachment.width,
      height: entry.attachment.height,
      pixelFormat,
    },
    sendRelease,
  ).catch((err) => {
    host.framesSendErrors += 1
    host.options.onDiag?.('engine', 'frame.drop', { reason: 'sendErr', viewportKey, n, slot, request }, 'error')
    host.options.onSendError?.()
    if (!isImportedSharedTextureError(err)) {
      sendRelease()
    }
  })
}

export function deliverScopeFrame(
  host: FrameDeliveryHostView,
  state: ProgramFrameState,
  msg: Record<string, unknown>,
): void {
  const openGen = Number(msg.openGeneration)
  const entry = state.viewportTables.get('scopes')
  const slot = Number(msg.slot)
  const generation = Number(msg.generation)
  if (openGen !== host.activeOpenGeneration || !entry) {
    if (openGen > host.activeOpenGeneration && host.child && host.workerReady) {
      host.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
    }
    return
  }
  const target = host.options.getTargetFrame()
  if (!target) {
    host.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
    return
  }
  let handle: Buffer
  try {
    handle = entry.table.handleFor(slot)
  } catch {
    host.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
    return
  }
  const workerEpoch = host.workerEpoch
  const slotKey = `${workerEpoch}:${openGen}:scopes:${slot}:${generation}`
  let releaseSent = false
  const worker = host.child
  const sendReleaseScope = () => {
    if (releaseSent) return
    releaseSent = true
    if (state.scopeSlotsOut.get(slotKey) === sendReleaseScope) state.scopeSlotsOut.delete(slotKey)
    if (host.workerEpoch === workerEpoch && host.child === worker) {
      host.post({ type: 'releaseScope', openGeneration: openGen, slot, generation })
    }
    notifySlotsDrained(state)
  }
  state.scopeSlotsOut.set(slotKey, sendReleaseScope)
  sendEngineFrame(
    target,
    {
      viewportKey: 'scopes',
      stream: 'scopes',
      mode: String(msg.mode ?? 'parade'),
      n: 0,
      tick: 0,
      revision: 0,
      request: 0,
      handle: Uint8Array.from(handle),
      width: entry.attachment.width,
      height: entry.attachment.height,
      pixelFormat: 'bgra',
    },
    sendReleaseScope,
  ).catch((err) => {
    if (!isImportedSharedTextureError(err)) {
      sendReleaseScope()
    }
  })
}

export function buildMainDiagnostics(
  host: FrameDeliveryHostView,
  state: ProgramFrameState,
  viewersMap: Map<MediaViewerKey, ViewerRecord>,
  viewerSlotsOut: Map<string, { viewportKey: MediaViewerKey; release: () => void }>,
): Record<string, unknown> {
  const now = absNow()
  const stuckSlots: Array<{ slot: number; n: number; request: number; ageMs: number }> = []
  for (const entry of state.inFlightSlots.values()) {
    const ageMs = Math.round(now - entry.sentAt)
    if (ageMs > 1500) {
      stuckSlots.push({ slot: entry.slot, n: entry.n, request: entry.request, ageMs })
      if (stuckSlots.length >= 8) break
    }
  }
  const main: Record<string, unknown> = {
    activeOpenGeneration: host.activeOpenGeneration,
    openInFlight: host.openInFlight,
    lastRequest: host.lastRequest,
    lastSeekFrame: host.lastSeekFrame,
    inFlightCount: state.inFlightSlots.size,
    stuckSlots,
    lastFrameN: state.lastFrameN,
    lastFrameRequest: state.lastFrameRequest,
    lastFrameRevision: state.lastFrameRevision,
    lastFrameAgeMs: state.lastFrameAt !== null ? Math.round(now - state.lastFrameAt) : null,
    framesDelivered: state.framesDelivered,
    framesDroppedStaleReq: state.framesDroppedStaleReq,
    framesDroppedStaleGen: state.framesDroppedStaleGen,
    framesDroppedNoTarget: state.framesDroppedNoTarget,
    framesSendErrors: host.framesSendErrors,
  }
  state.framesDelivered = 0
  state.framesDroppedStaleReq = 0
  state.framesDroppedStaleGen = 0
  state.framesDroppedNoTarget = 0
  host.framesSendErrors = 0
  const viewers: Record<string, unknown> = {}
  for (const [key, record] of viewersMap) {
    let inFlight = 0
    for (const out of viewerSlotsOut.values()) if (out.viewportKey === key) inFlight += 1
    viewers[key] = {
      generation: record.generation,
      mediaId: record.spec.mediaId,
      openMs: record.info?.openMs ?? null,
      framesDelivered: record.framesDelivered,
      framesTotal: record.framesTotal,
      framesDroppedStale: record.framesDroppedStale,
      framesDroppedStaleGen: record.framesDroppedStaleGen,
      inFlight,
      position: record.position,
    }
    record.framesDelivered = 0
    record.framesDroppedStale = 0
    record.framesDroppedStaleGen = 0
  }
  main.viewers = viewers
  return main
}
