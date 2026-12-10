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

export async function sendEngineFrame(target: WebFrameMain, frame: EngineFrameHandle, released: () => void): Promise<void> {
  const handle = Buffer.from(frame.handle)
  const textureInfo =
    process.platform === 'darwin'
      ? { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace: SRGB, handle: { ioSurface: handle } }
      : { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, colorSpace: SRGB, handle: { ntHandle: handle } }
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
