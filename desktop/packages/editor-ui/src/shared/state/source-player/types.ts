export interface SourcePlayerMethods {
  toggle: () => void
  pause: () => void
  isPlaying: () => boolean
  shuttleForward: () => void
  shuttleReverse: () => void
  seek: (frame: number) => void
  frameBack: (frames: number) => void
  frameForward: (frames: number) => void
  getDurationInFrames: () => number
}

export interface SourceMarkPair {
  in: number | null
  out: number | null
}

export interface SourceWindow {
  start: number
  end: number
}

export interface SourcePlayerState {
  hoveredPanel: 'source' | null
  playerMethods: SourcePlayerMethods | null
  currentMediaId: string | null
  currentSourceFrame: number
  previewSourceFrame: number | null
  inPoint: number | null
  outPoint: number | null
  marksByKey: Record<string, SourceMarkPair>
  activeSubclipId: string | null
  activeWindow: SourceWindow | null
  pendingSeekFrame: number | null
  pendingPlay: boolean
  setHoveredPanel: (panel: 'source' | null) => void
  setPlayerMethods: (methods: SourcePlayerMethods | null) => void
  setCurrentMediaId: (id: string | null) => void
  releaseCurrentMediaId: (id: string) => void
  setCurrentSourceFrame: (frame: number) => void
  setPreviewSourceFrame: (frame: number | null) => void
  setInPoint: (frame: number | null) => void
  setOutPoint: (frame: number | null) => void
  clearInOutPoints: () => void
  setActiveSubclip: (id: string | null, window: SourceWindow | null) => void
  setMarksByKey: (marks: Record<string, SourceMarkPair>) => void
  setPendingSeekFrame: (frame: number | null) => void
  setPendingPlay: (play: boolean) => void
}

export function getSourceMarksKey(
  state: Pick<SourcePlayerState, 'currentMediaId' | 'activeSubclipId'>,
): string | null {
  return state.activeSubclipId ?? state.currentMediaId
}

export function getSourceWindow(
  state: Pick<SourcePlayerState, 'activeWindow'>,
  fileFrameCount: number,
): SourceWindow {
  return state.activeWindow ?? { start: 0, end: fileFrameCount }
}
