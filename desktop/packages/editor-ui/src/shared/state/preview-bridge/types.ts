import type { MainPreview } from './main-preview'
import type { CaptureOptions } from '@/shared/state/playback'

interface PostEditWarmRequest {
  frame: number
  frames: number[]
  itemIds: string[]
  token: number
}

export interface PreviewBridgeState {
  mainPreview: MainPreview | null
  displayedFrame: number | null
  captureFrame: ((options?: CaptureOptions) => Promise<string | null>) | null
  captureFrameImageData: ((options?: CaptureOptions) => Promise<ImageData | null>) | null
  captureCanvasSource:
    | ((options?: CaptureOptions) => Promise<OffscreenCanvas | HTMLCanvasElement | null>)
    | null
  requestRedraw: (() => void) | null
  postEditWarmRequest: PostEditWarmRequest | null
}

export interface PreviewBridgeActions {
  setDisplayedFrame: (frame: number | null) => void
  setCaptureFrame: (fn: ((options?: CaptureOptions) => Promise<string | null>) | null) => void
  setCaptureFrameImageData: (
    fn: ((options?: CaptureOptions) => Promise<ImageData | null>) | null,
  ) => void
  setCaptureCanvasSource: (
    fn: ((options?: CaptureOptions) => Promise<OffscreenCanvas | HTMLCanvasElement | null>) | null,
  ) => void
  setRequestRedraw: (fn: (() => void) | null) => void
  requestPostEditWarm: (frame: number, itemIds: string[], frames?: number[]) => void
}
