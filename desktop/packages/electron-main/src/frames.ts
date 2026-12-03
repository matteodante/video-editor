/**
 * ElectronHostBridge, the main-process half of the frame stream: an engine frame (a native shared-texture handle from
 * the engine's `FramePresenter`) imported with `sharedTexture` and sent to the page's viewport. The engine's slot is
 * given back when Electron reports that every reference to it is gone. No pixel crosses IPC: only the handle.
 */
import { sharedTexture, type WebFrameMain } from 'electron'

export interface EngineFrameHandle {
  /** Which shared-texture stream this frame belongs to (defaults to `'video'`). */
  stream?: 'video' | 'scopes'
  /** Active scope mode identifier when `stream === 'scopes'`. */
  mode?: string
  /** The output frame's index. */
  n: number
  /** The tick of the play it is due at. */
  tick: number
  /** The document's revision it was drawn at. */
  revision: number
  /** The number of the request that made it (the page's own count, passed to the engine with the request). */
  request: number
  /** True when served directly from the native RAM Preview cache. */
  fromCache?: boolean
  /** The native handle, as the engine's presenter gives it (on macOS the `IOSurfaceRef` value). */
  handle: Uint8Array
  width: number
  height: number
  /** `importSharedTexture`'s `pixelFormat` (`bgra`, `rgbaf16`). */
  pixelFormat: 'bgra' | 'rgbaf16'
}

/** The colour the engine's presented frames are in: code values shown as sRGB (D17's display-referred reading). */
const SRGB = { primaries: 'bt709', transfer: 'srgb', matrix: 'rgb', range: 'full' } as const

/**
 * Imports `frame` and sends it to `target`'s viewport; `released` runs once Electron has let go of the texture (then
 * the engine may draw into it again). Resolves when the frame has been sent.
 */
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
