import { useCallback, useRef, type Dispatch, type RefObject, type SetStateAction } from 'react'
import { flushSync } from 'react-dom'
import { arePreviewFramesEqual } from './dopesheet-helpers'
import type { DragState, KeyframeMeta } from './dopesheet-types'

export interface UseSheetPreviewDomOptions {
  committedKeyframeSelectionRef: RefObject<Set<string>>
  keyframeMetaByIdRef: RefObject<Map<string, KeyframeMeta>>
  dragStateRef: RefObject<DragState | null>
  getRenderedKeyframeX?: (frame: number) => number | null
  setSheetPreviewFrames: Dispatch<SetStateAction<Record<string, number> | null>>
  setSheetPreviewDuplicateKeyframeIds: Dispatch<SetStateAction<string[] | null>>
}

export interface UseSheetPreviewDomReturn {
  setKeyframeButtonRef: (keyframeId: string, node: HTMLButtonElement | null) => void
  handleMarqueeSelectionPreviewChange: (nextSelection: Set<string> | null) => void
  scheduleDragPreviewFrames: (nextPreviewFrames: Record<string, number> | null) => void
}

function resolveDuplicatePreviewIds(
  dragState: DragState | null,
  nextPreviewFrames: Record<string, number> | null,
): string[] | null {
  if (!dragState?.duplicateOnCommit || !nextPreviewFrames) return null
  return dragState.selectedKeyframeIds
}

function resolvePreviewFrame(
  keyframeId: string,
  previewFrames: Record<string, number> | null,
  keyframeMetaById: Map<string, KeyframeMeta>,
): number | undefined {
  const previewFrame = previewFrames?.[keyframeId]
  return previewFrame ?? keyframeMetaById.get(keyframeId)?.keyframe.frame
}

function writeDragPreviewPositions(
  keyframeButtonRefs: Map<string, HTMLButtonElement>,
  keyframeMetaById: Map<string, KeyframeMeta>,
  previousPreviewFrames: Record<string, number> | null,
  nextPreviewFrames: Record<string, number> | null,
  getRenderedKeyframeX: (frame: number) => number | null,
): void {
  const keyframeIds = new Set([
    ...Object.keys(previousPreviewFrames ?? {}),
    ...Object.keys(nextPreviewFrames ?? {}),
  ])

  for (const keyframeId of keyframeIds) {
    const button = keyframeButtonRefs.get(keyframeId)
    if (!button) continue

    const frame = resolvePreviewFrame(keyframeId, nextPreviewFrames, keyframeMetaById)
    if (frame === undefined) continue

    const renderedX = getRenderedKeyframeX(frame)
    if (renderedX === null) {
      button.style.visibility = 'hidden'
      continue
    }

    button.style.left = `${renderedX}px`
    button.style.visibility = 'visible'
  }
}

export function useSheetPreviewDom({
  committedKeyframeSelectionRef,
  keyframeMetaByIdRef,
  dragStateRef,
  getRenderedKeyframeX,
  setSheetPreviewFrames,
  setSheetPreviewDuplicateKeyframeIds,
}: UseSheetPreviewDomOptions): UseSheetPreviewDomReturn {
  const keyframeButtonRefs = useRef(new Map<string, HTMLButtonElement>())
  const marqueePreviewSelectionRef = useRef<Set<string> | null>(null)
  const marqueePreviewTouchedIdsRef = useRef(new Set<string>())
  const appliedDragPreviewFramesRef = useRef<Record<string, number> | null>(null)

const setKeyframeButtonRef = useCallback((keyframeId: string, node: HTMLButtonElement | null) => {
  if (node) {
    keyframeButtonRefs.current.set(keyframeId, node)
    const previewSelection = marqueePreviewSelectionRef.current
    if (previewSelection) {
      const previewSelected = previewSelection.has(keyframeId)
      if (previewSelected !== committedKeyframeSelectionRef.current.has(keyframeId)) {
        node.dataset.marqueeSelected = String(previewSelected)
        marqueePreviewTouchedIdsRef.current.add(keyframeId)
      }
    }
  } else {
    keyframeButtonRefs.current.delete(keyframeId)
  }
}, [committedKeyframeSelectionRef])
const handleMarqueeSelectionPreviewChange = useCallback((nextSelection: Set<string> | null) => {
  const touchedIds = new Set(marqueePreviewTouchedIdsRef.current)
  for (const keyframeId of committedKeyframeSelectionRef.current) touchedIds.add(keyframeId)
  if (nextSelection) {
    for (const keyframeId of nextSelection) touchedIds.add(keyframeId)
  }

  const nextTouchedIds = new Set<string>()
  for (const keyframeId of touchedIds) {
    const button = keyframeButtonRefs.current.get(keyframeId)
    if (!button) continue
    if (!nextSelection) {
      delete button.dataset.marqueeSelected
      continue
    }

    const previewSelected = nextSelection.has(keyframeId)
    const committedSelected = committedKeyframeSelectionRef.current.has(keyframeId)
    if (previewSelected === committedSelected) {
      delete button.dataset.marqueeSelected
    } else {
      button.dataset.marqueeSelected = String(previewSelected)
      nextTouchedIds.add(keyframeId)
    }
  }

  marqueePreviewSelectionRef.current = nextSelection
  marqueePreviewTouchedIdsRef.current = nextTouchedIds
}, [committedKeyframeSelectionRef])
const applyDragPreviewFrames = useCallback(
  (nextPreviewFrames: Record<string, number> | null) => {
    const previousPreviewFrames = appliedDragPreviewFramesRef.current
    if (arePreviewFramesEqual(previousPreviewFrames, nextPreviewFrames)) {
      return
    }

    const duplicatePreviewIds = resolveDuplicatePreviewIds(
      dragStateRef.current,
      nextPreviewFrames,
    )

    flushSync(() => {
      setSheetPreviewFrames(nextPreviewFrames)
      setSheetPreviewDuplicateKeyframeIds(duplicatePreviewIds)
    })

    // On the linked timeline the layout effect just positioned each button at
    // the live zoom. The settled viewport can still refer to the previous zoom.
    if (duplicatePreviewIds || !getRenderedKeyframeX) {
      appliedDragPreviewFramesRef.current = nextPreviewFrames
      return
    }

    writeDragPreviewPositions(
      keyframeButtonRefs.current,
      keyframeMetaByIdRef.current,
      previousPreviewFrames,
      nextPreviewFrames,
      getRenderedKeyframeX,
    )

    appliedDragPreviewFramesRef.current = nextPreviewFrames
  },
  [
    dragStateRef,
    getRenderedKeyframeX,
    keyframeMetaByIdRef,
    setSheetPreviewDuplicateKeyframeIds,
    setSheetPreviewFrames,
  ],
)
const scheduleDragPreviewFrames = useCallback(
  (nextPreviewFrames: Record<string, number> | null) => {
    applyDragPreviewFrames(nextPreviewFrames)
  },
  [applyDragPreviewFrames],
)
  return { setKeyframeButtonRef, handleMarqueeSelectionPreviewChange, scheduleDragPreviewFrames }
}
