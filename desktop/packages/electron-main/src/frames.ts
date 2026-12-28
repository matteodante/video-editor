import { sharedTexture, type WebFrameMain } from 'electron'
import type { ViewportKey } from '@editor/host-bridge'

export interface EngineFrameHandle {
  viewportKey?: ViewportKey
  /** `viewer` marks a media viewer's frame, which shares its key with a viewport the program may attach. */
  stream?: 'video' | 'scopes' | 'viewer'
  mode?: string
  n: number
  tick: number
  revision: number
  request: number
  fromCache?: boolean
  handle: Uint8Array
  width: number
  height: number
  pixelFormat: 'bgra' | 'rgbaf16'
}

const SRGB = { primaries: 'bt709', transfer: 'srgb', matrix: 'rgb', range: 'full' } as const
/** Extended sRGB: BT.709 primaries, the sRGB curve mirrored below 0 and continued above 1 (SDR white at 1.0). */
const EXTENDED_SRGB = { primaries: 'bt709', transfer: 'srgb-hdr', matrix: 'rgb', range: 'full' } as const

let secondMonitorFrameTargetGetter: (() => WebFrameMain | null) | null = null

/** Registers (or clears) the dedicated second-monitor transmit window's main frame for zero-copy frame fanout. */
export function setSecondMonitorFrameTarget(getter: (() => WebFrameMain | null) | null): void {
  secondMonitorFrameTargetGetter = getter
}

function resolveSecondMonitorTarget(): WebFrameMain | null {
  try {
    return secondMonitorFrameTargetGetter?.() ?? null
  } catch {
    return null
  }
}

class SharedTextureDeliveryError extends Error {
  readonly sharedTextureImported = true

  constructor(cause: unknown) {
    const message = cause instanceof Error ? cause.message : String(cause)
    super(`shared texture delivery failed: ${message}`)
    this.name = 'SharedTextureDeliveryError'
    this.cause = cause
  }
}

function invokeSendSharedTexture(
  frame: WebFrameMain,
  importedSharedTexture: ReturnType<typeof sharedTexture.importSharedTexture>,
  tags: Record<string, unknown>,
): Promise<void> {
  try {
    return sharedTexture.sendSharedTexture({ frame, importedSharedTexture }, tags)
  } catch (err) {
    return Promise.reject(err)
  }
}

export async function sendEngineFrame(target: WebFrameMain, frame: EngineFrameHandle, released: () => void): Promise<void> {
  let releasedOnce = false
  const releaseOnce = () => {
    if (releasedOnce) return
    releasedOnce = true
    released()
  }

  const viewportKey = frame.viewportKey ?? (frame.stream === 'scopes' ? 'scopes' : 'program')
  const stream = frame.stream ?? 'video'
  const baseTags = {
    stream,
    mode: frame.mode ?? '',
    n: frame.n,
    tick: frame.tick,
    revision: frame.revision,
    request: frame.request,
    fromCache: Boolean(frame.fromCache),
  }

  const transmitTarget = resolveSecondMonitorTarget()
  const deliveries: Array<{ frame: WebFrameMain; tags: Record<string, unknown> }> =
    viewportKey === 'second-monitor'
      ? [{ frame: transmitTarget ?? target, tags: { ...baseTags, viewportKey: 'second-monitor' } }]
      : [
          { frame: target, tags: { ...baseTags, viewportKey } },
          ...(stream === 'video' && viewportKey === 'program' && transmitTarget && transmitTarget !== target
            ? [{ frame: transmitTarget, tags: { ...baseTags, viewportKey: 'second-monitor' } }]
            : []),
        ]

  const handle = Buffer.from(frame.handle)
  const colorSpace = frame.pixelFormat === 'rgbaf16' ? EXTENDED_SRGB : SRGB
  const textureInfo =
    process.platform === 'darwin'
      ? { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace, handle: { ioSurface: handle } }
      : { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace, handle: { ntHandle: handle } }

  // Import one independent handle per target window so Electron's `sendSharedTexture`
  // (`setReleaseSyncToken` + `allReferencesReleased`) never clobbers another viewer's release lifecycle.
  let remaining = deliveries.length
  const makeDeliveryRelease = () => {
    let done = false
    return () => {
      if (done) return
      done = true
      remaining -= 1
      if (remaining <= 0) releaseOnce()
    }
  }

  interface ImportedDelivery {
    frame: WebFrameMain
    tags: Record<string, unknown>
    imported: ReturnType<typeof sharedTexture.importSharedTexture> | null
    releaseDelivery: () => void
    importError?: unknown
  }

  const importedDeliveries: ImportedDelivery[] = []
  for (let i = 0; i < deliveries.length; i++) {
    const delivery = deliveries[i]!
    const releaseDelivery = makeDeliveryRelease()
    try {
      const imported = sharedTexture.importSharedTexture({
        textureInfo,
        allReferencesReleased: releaseDelivery,
      })
      importedDeliveries.push({ ...delivery, imported, releaseDelivery })
    } catch (importError) {
      releaseDelivery()
      if (i === 0) {
        for (let j = i + 1; j < deliveries.length; j++) {
          makeDeliveryRelease()()
        }
        throw new SharedTextureDeliveryError(importError)
      }
      importedDeliveries.push({ ...delivery, imported: null, releaseDelivery, importError })
    }
  }

  let primaryRejected = false
  let primaryRejection: unknown = null
  const deliveredFlags: boolean[] = importedDeliveries.map(() => false)

  try {
    const results = await Promise.allSettled(
      importedDeliveries.map((delivery) =>
        delivery.imported
          ? invokeSendSharedTexture(delivery.frame, delivery.imported, delivery.tags)
          : Promise.reject(delivery.importError),
      ),
    )

    results.forEach((result, idx) => {
      if (result.status === 'fulfilled') {
        deliveredFlags[idx] = true
      }
    })
    const primaryResult = results[0]
    if (primaryResult?.status === 'rejected') {
      primaryRejected = true
      primaryRejection = primaryResult.reason
    }
  } finally {
    let releaseThrow: unknown = null
    let hasReleaseThrow = false
    importedDeliveries.forEach((delivery, idx) => {
      if (!delivery.imported) return
      try {
        delivery.imported.release()
      } catch (releaseErr) {
        if (!deliveredFlags[idx]) {
          delivery.releaseDelivery()
        }
        if (idx === 0 && !primaryRejected && !hasReleaseThrow) {
          hasReleaseThrow = true
          releaseThrow = releaseErr
        }
      }
    })
    if (hasReleaseThrow) {
      throw new SharedTextureDeliveryError(releaseThrow)
    }
  }

  if (primaryRejected) {
    throw new SharedTextureDeliveryError(primaryRejection)
  }
}
