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

export async function sendEngineFrame(target: WebFrameMain, frame: EngineFrameHandle, released: () => void): Promise<void> {
  const handle = Buffer.from(frame.handle)
  const colorSpace = frame.pixelFormat === 'rgbaf16' ? EXTENDED_SRGB : SRGB
  const textureInfo =
    process.platform === 'darwin'
      ? { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace, handle: { ioSurface: handle } }
      : { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace, handle: { ntHandle: handle } }
  const imported = sharedTexture.importSharedTexture({ textureInfo, allReferencesReleased: released })
  try {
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
    if (viewportKey === 'second-monitor') {
      const dest = transmitTarget ?? target
      await sharedTexture.sendSharedTexture(
        { frame: dest, importedSharedTexture: imported },
        { ...baseTags, viewportKey: 'second-monitor' },
      )
      return
    }

    const sends: Promise<void>[] = [
      sharedTexture.sendSharedTexture(
        { frame: target, importedSharedTexture: imported },
        { ...baseTags, viewportKey },
      ),
    ]
    if (stream === 'video' && viewportKey === 'program' && transmitTarget && transmitTarget !== target) {
      // Zero-copy fanout of the program frame to the dedicated second-monitor transmit window:
      // failures on the secondary window are isolated so main-window playback never stalls.
      sends.push(
        sharedTexture
          .sendSharedTexture(
            { frame: transmitTarget, importedSharedTexture: imported },
            { ...baseTags, viewportKey: 'second-monitor' },
          )
          .catch(() => {}),
      )
    }
    await Promise.all(sends)
  } finally {
    imported.release()
  }
}
