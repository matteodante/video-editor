import { useCallback, useEffect, useRef, type Dispatch, type RefObject, type SetStateAction } from 'react'
import type { TFunction } from 'i18next'
import type { getTransitionBlockedRanges } from '@/features/timeline/deps/keyframes'
import { usePlaybackStore } from '@/shared/state/playback'
import * as timelineActions from '../stores/actions'
import {
  buildSetItemKeyframesCommands,
  serializeItemKeyframesForSession,
} from '../stores/actions/shared'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useKeyframeSelectionStore } from '../stores/keyframe-selection-store'
import { easeStoredKeyframes } from '../stores/stored-keyframes'
import {
  getActiveSessionCompositionId,
  useSessionStore,
  type SessionTransactionHandle,
} from '../stores/session-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import {
  applyKeyframeMoveEntry,
  applyScalarKeyframeMove,
  applyVectorBezierHandleMove,
  clampFrameToBlockedRanges,
  getBezierEditorEasing,
  promoteLegacyVectorEntryForMove,
  type KeyframeMoveEntry,
  type PendingVectorMove,
} from './keyframe-graph-panel-model'
import type { KeyframeOwner } from './keyframe-owner'
import { pasteKeyframes } from './paste-keyframes'
import type {
  AnimatableProperty,
  BezierControlPoints,
  EasingConfig,
  EasingType,
  ItemKeyframes,
  Keyframe,
  KeyframeRef,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'
import type { CanvasSettings, ResolvedTransform } from '@/types/transform'
interface UseKeyframeDragCommandsParams {
  /** The shown owner first, then the other selected clips: a paste goes to all of them. */
  owners: KeyframeOwner[]
  owner: KeyframeOwner | null
  /** The selected keys of all the owners. */
  actionRefs: KeyframeRef[]
  selectedItemKeyframes: ItemKeyframes | null
  selectedEditorKeyframes: Array<{ ref: KeyframeRef; keyframe: Keyframe }>
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  allAvailableProperties: AnimatableProperty[]
  transitionBlockedRanges: ReturnType<typeof getTransitionBlockedRanges>
  vectorBaseTransform: ResolvedTransform | null
  currentFrame: number
  canvas: CanvasSettings
  t: TFunction
  _updateKeyframe: (
    itemId: string,
    property: AnimatableProperty,
    keyframeId: string,
    updates: Partial<Omit<Keyframe, 'id'>>,
  ) => void
  ensureVectorKeyframeForLiveEdit: (ref: KeyframeRef) => {
    property: VectorAnimatableProperty
    axis: 'x' | 'y'
    keyframe: VectorKeyframe
  } | null
  selectKeyframe: (ref: KeyframeRef) => void
  selectKeyframes: (refs: KeyframeRef[]) => void
  clearKeyframeSelection: () => void
  copySelectedKeyframes: (itemId?: string) => void
  cutSelectedKeyframes: (itemId?: string) => void
  setSelectedProperty: Dispatch<SetStateAction<AnimatableProperty | null>>
  promotedVectorDragIdsRef: RefObject<Map<string, string>>
  valueScrubCreatedKeyframesRef: RefObject<Map<AnimatableProperty, string>>
}

export function useKeyframeDragCommands({
  owners,
  owner,
  actionRefs,
  selectedItemKeyframes,
  selectedEditorKeyframes,
  keyframesByProperty,
  allAvailableProperties,
  transitionBlockedRanges,
  vectorBaseTransform,
  currentFrame,
  canvas,
  t,
  _updateKeyframe,
  ensureVectorKeyframeForLiveEdit,
  selectKeyframe,
  selectKeyframes,
  clearKeyframeSelection,
  copySelectedKeyframes,
  cutSelectedKeyframes,
  setSelectedProperty,
  promotedVectorDragIdsRef,
  valueScrubCreatedKeyframesRef,
}: UseKeyframeDragCommandsParams) {
  const dragTxRef = useRef<SessionTransactionHandle | null>(null)
  const dragSelectionSnapshotRef = useRef<KeyframeRef[] | null>(null)
  const dragBeforeKeyframesRef = useRef<Map<string, string> | null>(null)

  const handleDragStart = useCallback(() => {
    if (dragTxRef.current?.isActive()) return
    valueScrubCreatedKeyframesRef.current.clear()
    promotedVectorDragIdsRef.current.clear()
    const beforeMap = new Map<string, string>()
    for (const entry of useKeyframesStore.getState().keyframes) {
      beforeMap.set(entry.itemId, serializeItemKeyframesForSession(entry))
    }
    dragBeforeKeyframesRef.current = beforeMap
    dragTxRef.current = useSessionStore.getState().openTransaction('keyframe-graph-drag')
    dragSelectionSnapshotRef.current = [...useKeyframeSelectionStore.getState().selectedKeyframes]
  }, [promotedVectorDragIdsRef, valueScrubCreatedKeyframesRef])

  const handleDragEnd = useCallback(() => {
    const tx = dragTxRef.current
    if (tx) {
      dragTxRef.current = null
      const beforeMap = dragBeforeKeyframesRef.current ?? new Map<string, string>()
      const afterById = useKeyframesStore.getState().keyframesByItemId
      const candidateIds = new Set<string>([...beforeMap.keys(), ...Object.keys(afterById)])
      const changedIds: string[] = []
      for (const id of candidateIds) {
        const beforeJson = beforeMap.get(id) ?? null
        const afterEntry = afterById[id]
        const afterJson = afterEntry ? serializeItemKeyframesForSession(afterEntry) : null
        if (beforeJson !== afterJson) changedIds.push(id)
      }
      if (changedIds.length > 0 && tx.isActive()) {
        const compId = getActiveSessionCompositionId()
        useSessionStore
          .getState()
          .submitTypedCommand(
            buildSetItemKeyframesCommands(changedIds, compId),
            { type: 'MOVE_KEYFRAME_GRAPH', payload: {} },
          )
      }
      const { committed } = tx.commit({ type: 'MOVE_KEYFRAME_GRAPH', payload: {} })
      if (committed) {
        useTimelineSettingsStore.getState().markDirty()
      }
      dragBeforeKeyframesRef.current = null
      valueScrubCreatedKeyframesRef.current.clear()
      promotedVectorDragIdsRef.current.clear()
    }
    dragSelectionSnapshotRef.current = null
  }, [promotedVectorDragIdsRef, valueScrubCreatedKeyframesRef])

  const handleDragCancel = useCallback(() => {
    const beforeSelection = dragSelectionSnapshotRef.current
    const tx = dragTxRef.current
    dragTxRef.current = null
    tx?.rollback()
    if (beforeSelection) selectKeyframes(beforeSelection)
    dragBeforeKeyframesRef.current = null
    dragSelectionSnapshotRef.current = null
    valueScrubCreatedKeyframesRef.current.clear()
    promotedVectorDragIdsRef.current.clear()
  }, [promotedVectorDragIdsRef, selectKeyframes, valueScrubCreatedKeyframesRef])

  useEffect(
    () => () => {
      const tx = dragTxRef.current
      dragTxRef.current = null
      tx?.rollback()
    },
    [],
  )

  const handleKeyframeMove = useCallback(
    (ref: KeyframeRef, newFrame: number, newValue: number) => {
      const vector = ensureVectorKeyframeForLiveEdit(ref)
      if (vector) {
        const clampedFrame = clampFrameToBlockedRanges(
          Math.max(0, Math.round(newFrame)),
          vector.keyframe.frame,
          transitionBlockedRanges,
        )
        useKeyframesStore
          .getState()
          ._updateVectorKeyframe(ref.itemId, vector.property, vector.keyframe.id, {
            frame: clampedFrame,
            value: { ...vector.keyframe.value, [vector.axis]: newValue },
          })
        return
      }

      const existingKeyframe = selectedItemKeyframes?.properties
        .find((property) => property.property === ref.property)
        ?.keyframes.find((keyframe) => keyframe.id === ref.keyframeId)
      const initialFrame = existingKeyframe?.frame ?? newFrame
      const clampedFrame = clampFrameToBlockedRanges(
        Math.max(0, Math.round(newFrame)),
        initialFrame,
        transitionBlockedRanges,
      )

      _updateKeyframe(ref.itemId, ref.property, ref.keyframeId, {
        frame: clampedFrame,
        value: newValue,
      })
    },
    [
      _updateKeyframe,
      ensureVectorKeyframeForLiveEdit,
      selectedItemKeyframes,
      transitionBlockedRanges,
    ],
  )

  const handleKeyframesMove = useCallback(
    (entries: KeyframeMoveEntry[]) => {
      if (!owner || entries.length === 0) return
      if (!vectorBaseTransform) {
        const lanes = useKeyframesStore.getState().keyframesByItemId[owner.id]
        for (const entry of entries) {
          applyScalarKeyframeMove(entry, lanes, transitionBlockedRanges, _updateKeyframe)
        }
        return
      }

      const storedIdByDragKey = new Map(promotedVectorDragIdsRef.current)
      let remappedSelection = useKeyframeSelectionStore.getState().selectedKeyframes
      let selectionChanged = false

      for (const entry of entries) {
        const identityRemap = promoteLegacyVectorEntryForMove({
          entry,
          itemId: owner.id,
          itemKeyframes: selectedItemKeyframes,
          baseTransform: vectorBaseTransform,
          keyframesByProperty,
          selectedKeyframes: remappedSelection,
          storedIdByDragKey,
          promotedDragIds: promotedVectorDragIdsRef.current,
        })
        if (!identityRemap) continue
        remappedSelection = identityRemap.selectedKeyframes
        selectionChanged = true
      }

      if (selectionChanged) selectKeyframes(remappedSelection)

      const vectorUpdates = new Map<string, PendingVectorMove>()
      const currentItemKeyframes =
        useKeyframesStore.getState().keyframesByItemId[owner.id]

      for (const entry of entries) {
        applyKeyframeMoveEntry({
          entry,
          itemKeyframes: currentItemKeyframes,
          selectedItemKeyframes,
          blockedRanges: transitionBlockedRanges,
          storedIdByDragKey,
          pendingMoves: vectorUpdates,
          updateKeyframe: _updateKeyframe,
        })
      }

      for (const update of vectorUpdates.values()) {
        useKeyframesStore
          .getState()
          ._updateVectorKeyframe(owner.id, update.property, update.keyframeId, {
            frame: update.frame,
            value: update.value,
          })
      }
    },
    [
      _updateKeyframe,
      keyframesByProperty,
      promotedVectorDragIdsRef,
      selectKeyframes,
      selectedItemKeyframes,
      owner,
      transitionBlockedRanges,
      vectorBaseTransform,
    ],
  )

  const handleBezierHandleMove = useCallback(
    (ref: KeyframeRef, bezier: BezierControlPoints) => {
      const vector = ensureVectorKeyframeForLiveEdit(ref)
      if (vector) {
        applyVectorBezierHandleMove({
          itemId: ref.itemId,
          property: vector.property,
          keyframe: vector.keyframe,
          bezier,
        })
        return
      }

      const existingKeyframe = selectedItemKeyframes?.properties
        .find((property) => property.property === ref.property)
        ?.keyframes.find((keyframe) => keyframe.id === ref.keyframeId)
      const nextEasing = existingKeyframe?.easing

      _updateKeyframe(ref.itemId, ref.property, ref.keyframeId, {
        easing: getBezierEditorEasing(nextEasing),
        easingConfig: {
          type: 'cubic-bezier',
          bezier,
        },
      })
    },
    [_updateKeyframe, ensureVectorKeyframeForLiveEdit, selectedItemKeyframes],
  )

  const handleSegmentEasingChange = useCallback(
    (
      refs: KeyframeRef[],
      updates: { easing: EasingType; easingConfig?: EasingConfig },
      options?: { commit?: boolean },
    ) => {
      if (options?.commit === false) easeStoredKeyframes(refs, updates.easing, updates.easingConfig)
      else timelineActions.easeKeyframes(refs, updates.easing, updates.easingConfig)
    },
    [],
  )

  const handleSelectionChange = useCallback(
    (keyframeIds: Set<string>, options?: { preserveExternalSelection?: boolean }) => {
      if (!owner) return

      const refs = options?.preserveExternalSelection
        ? actionRefs.filter((ref) => ref.itemId !== owner.id)
        : []
      for (const id of keyframeIds) {
        for (const property of allAvailableProperties) {
          if (keyframesByProperty[property]?.some((keyframe) => keyframe.id === id)) {
            refs.push({
              itemId: owner.id,
              property,
              keyframeId: id,
            })
            break
          }
        }
      }

      if (refs.length === 0) {
        clearKeyframeSelection()
      } else if (refs.length === 1 && refs[0]) {
        selectKeyframe(refs[0])
      } else if (refs.length > 1) {
        selectKeyframes(refs)
      }
    },
    [
      owner,
      actionRefs,
      allAvailableProperties,
      keyframesByProperty,
      clearKeyframeSelection,
      selectKeyframe,
      selectKeyframes,
    ],
  )

  const handlePropertyChange = useCallback((property: AnimatableProperty | null) => {
    setSelectedProperty(property)
  }, [setSelectedProperty])

  const handleCopyKeyframes = useCallback(() => {
    if (owner && selectedEditorKeyframes.length > 0) copySelectedKeyframes(owner.id)
  }, [copySelectedKeyframes, owner, selectedEditorKeyframes.length])

  const handleCutKeyframes = useCallback(() => {
    if (owner && selectedEditorKeyframes.length > 0) cutSelectedKeyframes(owner.id)
  }, [cutSelectedKeyframes, owner, selectedEditorKeyframes.length])

  const handleSelectedKeyframeEasingChange = useCallback(
    (value: string) => timelineActions.easeKeyframes(actionRefs, value as EasingType),
    [actionRefs],
  )

  const handlePasteKeyframes = useCallback(
    () => void pasteKeyframes({ owners, anchor: 'playhead', currentFrame, canvas, t }),
    [canvas, currentFrame, owners, t],
  )
  const handlePasteKeyframesAtOffset = useCallback(
    () => void pasteKeyframes({ owners, anchor: 'offset', currentFrame, canvas, t }),
    [canvas, currentFrame, owners, t],
  )

  const handleRemoveKeyframes = useCallback(
    (refs: KeyframeRef[]) => {
      // The editor knows the shown clip only: its whole selection stands for the other clips' too.
      const ids = new Set(refs.map((ref) => ref.keyframeId))
      const isSelection =
        refs.length === selectedEditorKeyframes.length &&
        selectedEditorKeyframes.every(({ ref }) => ids.has(ref.keyframeId))
      timelineActions.removeKeyframes(isSelection ? actionRefs : refs)
    },
    [actionRefs, selectedEditorKeyframes],
  )

  const handleNavigateToKeyframe = useCallback(
    (clipRelativeFrame: number) => {
      if (!owner) return
      const absoluteFrame = owner.from + clipRelativeFrame
      usePlaybackStore.getState().setCurrentFrame(absoluteFrame)
    },
    [owner],
  )

  return {
    handleDragStart,
    handleDragEnd,
    handleDragCancel,
    handleKeyframeMove,
    handleKeyframesMove,
    handleBezierHandleMove,
    handleSegmentEasingChange,
    handleSelectionChange,
    handlePropertyChange,
    handleCopyKeyframes,
    handleCutKeyframes,
    handleSelectedKeyframeEasingChange,
    handlePasteKeyframes,
    handlePasteKeyframesAtOffset,
    handleRemoveKeyframes,
    handleNavigateToKeyframe,
  }
}
