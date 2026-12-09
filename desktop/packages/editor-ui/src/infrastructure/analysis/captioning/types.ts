export interface SceneCaptionData {
  caption?: string
  shotType?: string
  subjects?: string[]
  action?: string
  setting?: string
  lighting?: string
  timeOfDay?: string
  weather?: string
}

export interface MediaCaption {
  timeSec: number
  text: string
  sceneData?: SceneCaptionData
  thumbRelPath?: string
  embedding?: number[]
  palette?: Array<{ l: number; a: number; b: number; weight: number }>
}

export interface CaptioningProgress {
  stage: 'loading-model' | 'captioning'
  percent: number
  framesAnalyzed: number
  totalFrames: number
}

export interface CaptioningOptions {
  onProgress?: (progress: CaptioningProgress) => void
  signal?: AbortSignal
  sampleIntervalSec?: number
  saveThumbnail?: (index: number, blob: Blob) => Promise<string | undefined>
}

export interface MediaCaptioningProvider {
  id: string
  label: string
  captionVideo(video: HTMLVideoElement, options?: CaptioningOptions): Promise<MediaCaption[]>
  captionImage(imageBlob: Blob, options?: CaptioningOptions): Promise<MediaCaption[]>
}
