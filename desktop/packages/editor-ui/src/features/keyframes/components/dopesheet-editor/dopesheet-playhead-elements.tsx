import type { ReactNode, RefObject } from 'react'
import { DopesheetPlayheadOverlay } from './dopesheet-playhead-overlays'

export interface DopesheetPlayheadElementsProps {
  showPlayhead: boolean
  skim: boolean
  left: number
  playheadFrame?: number
  currentFrame: number
  itemFrom: number
  totalFrames: number
  clampToItemBounds: boolean
  localScrubActiveRef: RefObject<boolean>
  localScrubHandoffFrameRef: RefObject<number | null>
  frameToX: (frame: number) => number
  globalFrameToX?: (globalFrame: number) => number
  positionSyncTargetRef?: RefObject<HTMLDivElement | null>
  maxLeft: number
  fps: number
  isRulerScrubbing: boolean
}

export interface DopesheetPlayheadElements {
  sheet: ReactNode
  split: ReactNode
  skim: ReactNode
}

export function buildDopesheetPlayheadElements({
  showPlayhead,
  skim,
  playheadFrame,
  ...overlay
}: DopesheetPlayheadElementsProps): DopesheetPlayheadElements {
  const shared = { ...overlay, followPreviewFrame: !skim }
  return {
    sheet: showPlayhead ? (
      <DopesheetPlayheadOverlay variant="sheet" playheadFrame={playheadFrame} {...shared} />
    ) : null,
    split: showPlayhead ? (
      <DopesheetPlayheadOverlay variant="split" playheadFrame={playheadFrame} {...shared} />
    ) : null,
    skim: skim ? <DopesheetPlayheadOverlay variant="skim" {...shared} /> : null,
  }
}
