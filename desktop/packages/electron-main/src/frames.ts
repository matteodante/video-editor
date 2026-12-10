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

export async function sendEngineFrame(target: WebFrameMain, frame: EngineFrameHandle, released: () => void): Promise<void> {
  const handle = Buffer.from(frame.handle)
  const colorSpace = frame.pixelFormat === 'rgbaf16' ? EXTENDED_SRGB : SRGB
  const textureInfo =
    process.platform === 'darwin'
      ? { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace, handle: { ioSurface: handle } }
      : { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace, handle: { ntHandle: handle } }
  const imported = sharedTexture.importSharedTexture({ textureInfo, allReferencesReleased: released })
  try {
    await sharedTexture.sendSharedTexture(
      { frame: target, importedSharedTexture: imported },
      {
        viewportKey: frame.viewportKey ?? (frame.stream === 'scopes' ? 'scopes' : 'program'),
        stream: frame.stream ?? 'video',
        mode: frame.mode ?? '',
        n: frame.n,
        tick: frame.tick,
        revision: frame.revision,
        request: frame.request,
        fromCache: Boolean(frame.fromCache),
      },
    )
  } finally {
    imported.release()
  }
}
