import { create } from 'zustand'
import type {
  KeyframeRef,
  KeyframeClipboard,
  AnimatableProperty,
  ItemKeyframes,
} from '@/types/keyframe'
import {
  findStoredVectorKeyframe,
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
} from '@/features/timeline/deps/keyframes-contract'
import { useClipboardStore } from '@/shared/state/clipboard'
import { useKeyframesStore } from './keyframes-store'
import { useSessionStore } from './session-store'
import { registerKeyframeSelectionReconciler } from './session-projection'
import { submitKeyframesMutation } from './actions/keyframe-actions'

interface KeyframeSelectionState {
  selectedKeyframes: KeyframeRef[]
  clipboard: KeyframeClipboard | null
  pendingCut: KeyframeClipboard | null
  isCut: boolean
}

interface KeyframeSelectionActions {
  selectKeyframe: (ref: KeyframeRef) => void
  selectKeyframes: (refs: KeyframeRef[]) => void
  addToSelection: (ref: KeyframeRef) => void
  addMultipleToSelection: (refs: KeyframeRef[]) => void
  removeFromSelection: (ref: KeyframeRef) => void
  toggleSelection: (ref: KeyframeRef) => void
  clearSelection: () => void
  selectAllForProperty: (itemId: string, property: AnimatableProperty) => void
  selectAllForItem: (itemId: string) => void

  copySelectedKeyframes: () => void
  cutSelectedKeyframes: () => void
  clearClipboard: () => void

  isKeyframeSelected: (ref: KeyframeRef) => boolean
  getSelectedKeyframesForItem: (itemId: string) => KeyframeRef[]
  getSelectedKeyframesForProperty: (itemId: string, property: AnimatableProperty) => KeyframeRef[]
  hasSelection: () => boolean
  hasClipboard: () => boolean
}

function refsEqual(a: KeyframeRef, b: KeyframeRef): boolean {
  return a.itemId === b.itemId && a.property === b.property && a.keyframeId === b.keyframeId
}

function refInArray(ref: KeyframeRef, arr: KeyframeRef[]): boolean {
  return arr.some((r) => refsEqual(r, ref))
}

function resolveSelectedKeyframe(
  itemKeyframes: ItemKeyframes,
  ref: KeyframeRef,
): KeyframeClipboard['keyframes'][number] | undefined {
  const scalarKeyframe = itemKeyframes.properties
    .find((property) => property.property === ref.property)
    ?.keyframes.find((keyframe) => keyframe.id === ref.keyframeId)
  if (scalarKeyframe) {
    const { frame, value, easing, easingConfig } = scalarKeyframe
    return { property: ref.property, frame, value, easing, easingConfig }
  }

  const vector = getVectorPropertyProxy(ref.property)
  if (!vector) return undefined
  const storedId = getStoredVectorKeyframeId(ref.keyframeId, vector.axis)
  const vectorKeyframe = findStoredVectorKeyframe(itemKeyframes, vector.property, storedId)
  if (!vectorKeyframe) return undefined
  const { frame, value, easing, easingConfig, spatial, temporalEase } = vectorKeyframe
  return {
    property: ref.property,
    frame,
    value: value[vector.axis],
    easing,
    easingConfig,
    vector: { value, spatial, temporalEase },
  }
}

function snapshotKeyframes(selectedKeyframes: KeyframeRef[]): KeyframeClipboard | undefined {
  if (selectedKeyframes.length === 0) return

  const keyframesState = useKeyframesStore.getState()

  const keyframes: KeyframeClipboard['keyframes'] = []
  const sourceRefs: KeyframeRef[] = []
  const storedVectors = new Set<string>()
  let minFrame = Infinity

  for (const ref of selectedKeyframes) {
    const itemKeyframes = keyframesState.getKeyframesForItem(ref.itemId)
    if (!itemKeyframes) continue

    const keyframe = resolveSelectedKeyframe(itemKeyframes, ref)
    if (!keyframe) continue

    if (keyframe.vector) {
      const proxy = getVectorPropertyProxy(ref.property)!
      const key = `${ref.itemId}:${proxy.property}:${getStoredVectorKeyframeId(ref.keyframeId, proxy.axis)}`
      if (storedVectors.has(key)) continue
      storedVectors.add(key)
    }
    keyframes.push(keyframe)
    sourceRefs.push({ ...ref })
    minFrame = Math.min(minFrame, keyframe.frame)
  }

  if (keyframes.length === 0) return

  const clipboard: KeyframeClipboard = {
    keyframes: keyframes.map((key) => ({ ...key, frame: key.frame - minFrame })),
    sourceItemId: sourceRefs[0]?.itemId,
    originFrame: minFrame,
    sourceRefs,
  }
  return structuredClone(clipboard)
}

export const useKeyframeSelectionStore = create<
  KeyframeSelectionState & KeyframeSelectionActions
>()((set, get) => ({
  selectedKeyframes: [],
  clipboard: null,
  pendingCut: null,
  isCut: false,

  selectKeyframe: (ref) =>
    set({
      selectedKeyframes: [ref],
    }),

  selectKeyframes: (refs) =>
    set({
      selectedKeyframes: refs,
    }),

  addToSelection: (ref) =>
    set((state) => {
      if (refInArray(ref, state.selectedKeyframes)) {
        return state
      }
      return {
        selectedKeyframes: [...state.selectedKeyframes, ref],
      }
    }),

  addMultipleToSelection: (refs) =>
    set((state) => {
      const newRefs = refs.filter((r) => !refInArray(r, state.selectedKeyframes))
      if (newRefs.length === 0) return state
      return {
        selectedKeyframes: [...state.selectedKeyframes, ...newRefs],
      }
    }),

  removeFromSelection: (ref) =>
    set((state) => ({
      selectedKeyframes: state.selectedKeyframes.filter((r) => !refsEqual(r, ref)),
    })),

  toggleSelection: (ref) =>
    set((state) => {
      const isSelected = refInArray(ref, state.selectedKeyframes)
      if (isSelected) {
        return {
          selectedKeyframes: state.selectedKeyframes.filter((r) => !refsEqual(r, ref)),
        }
      }
      return {
        selectedKeyframes: [...state.selectedKeyframes, ref],
      }
    }),

  clearSelection: () =>
    set({
      selectedKeyframes: [],
    }),

  selectAllForProperty: (itemId, property) => {
    const keyframesState = useKeyframesStore.getState()
    const itemKeyframes = keyframesState.getKeyframesForItem(itemId)
    if (!itemKeyframes) return

    const propKeyframes = itemKeyframes.properties.find((p) => p.property === property)
    if (!propKeyframes) {
      const vector = getVectorPropertyProxy(property)
      const vectorProperty = vector
        ? itemKeyframes.vectorProperties?.find(
            (candidate) => candidate.property === vector.property,
          )
        : undefined
      if (!vector || !vectorProperty) return
      set({
        selectedKeyframes: vectorProperty.keyframes.map((keyframe) => ({
          itemId,
          property,
          keyframeId: vector.axis === 'y' ? `${keyframe.id}:y` : keyframe.id,
        })),
      })
      return
    }

    const refs: KeyframeRef[] = propKeyframes.keyframes.map((kf) => ({
      itemId,
      property,
      keyframeId: kf.id,
    }))

    set({ selectedKeyframes: refs })
  },

  selectAllForItem: (itemId) => {
    const keyframesState = useKeyframesStore.getState()
    const itemKeyframes = keyframesState.getKeyframesForItem(itemId)
    if (!itemKeyframes) return

    const refs: KeyframeRef[] = []
    for (const propKf of itemKeyframes.properties) {
      for (const kf of propKf.keyframes) {
        refs.push({
          itemId,
          property: propKf.property,
          keyframeId: kf.id,
        })
      }
    }
    for (const vectorProperty of itemKeyframes.vectorProperties ?? []) {
      const property =
        vectorProperty.property === 'position'
          ? 'x'
          : vectorProperty.property === 'scale'
            ? 'width'
            : 'anchorX'
      for (const keyframe of vectorProperty.keyframes) {
        refs.push({ itemId, property, keyframeId: keyframe.id })
      }
    }

    set({ selectedKeyframes: refs })
  },

  copySelectedKeyframes: () => {
    const clipboard = snapshotKeyframes(get().selectedKeyframes)
    if (!clipboard) return

    useClipboardStore.getState().clearItemsClipboard()
    useClipboardStore.getState().clearTransitionClipboard()
    set({ clipboard, pendingCut: null, isCut: false })
  },

  cutSelectedKeyframes: () => {
    const state = get()
    const clipboard = snapshotKeyframes(state.selectedKeyframes)
    if (!clipboard) return
    set({ pendingCut: clipboard })
    const refs = clipboard.sourceRefs
    submitKeyframesMutation('REMOVE_KEYFRAMES', new Set(refs.map((ref) => ref.itemId)), () => {
      const store = useKeyframesStore.getState()
      const scalarRefs: KeyframeRef[] = []
      for (const [index, ref] of refs.entries()) {
        if (!clipboard.keyframes[index]?.vector) {
          scalarRefs.push(ref)
          continue
        }
        const proxy = getVectorPropertyProxy(ref.property)!
        store._removeVectorKeyframe(
          ref.itemId,
          proxy.property,
          getStoredVectorKeyframeId(ref.keyframeId, proxy.axis),
        )
      }
      store._removeKeyframes(scalarRefs)
    }, { count: refs.length }, () => {
      if (get().pendingCut !== clipboard) return
      useClipboardStore.getState().clearItemsClipboard()
      useClipboardStore.getState().clearTransitionClipboard()
      set({
        clipboard, pendingCut: null, isCut: true,
        ...(get().selectedKeyframes === state.selectedKeyframes ? { selectedKeyframes: [] } : {}),
      })
    })
    void useSessionStore.getState().flush().then(() => {
      if (get().pendingCut === clipboard) set({ pendingCut: null })
    })
  },

  clearClipboard: () =>
    set({
      clipboard: null,
      pendingCut: null,
      isCut: false,
    }),

  isKeyframeSelected: (ref) => {
    return refInArray(ref, get().selectedKeyframes)
  },

  getSelectedKeyframesForItem: (itemId) => {
    return get().selectedKeyframes.filter((r) => r.itemId === itemId)
  },

  getSelectedKeyframesForProperty: (itemId, property) => {
    return get().selectedKeyframes.filter((r) => r.itemId === itemId && r.property === property)
  },

  hasSelection: () => {
    return get().selectedKeyframes.length > 0
  },

  hasClipboard: () => {
    return get().clipboard !== null && get().clipboard!.keyframes.length > 0
  },
}))

registerKeyframeSelectionReconciler((itemById) => {
  const { selectedKeyframes, selectKeyframes } = useKeyframeSelectionStore.getState()
  if (!selectedKeyframes.length) return
  const { keyframesByItemId } = useKeyframesStore.getState()
  // Index only selected lanes, once per lane even after a large marquee selection.
  const idsByLane = new Map<object, Set<string>>()
  function contains(keys: readonly { id: string }[] | undefined, id: string) {
    if (!keys) return false
    let ids = idsByLane.get(keys)
    if (!ids) {
      ids = new Set(keys.map(k => k.id))
      idsByLane.set(keys, ids)
    }
    return ids.has(id)
  }
  const kept = selectedKeyframes.filter(({ itemId, property, keyframeId }) => {
    const item = keyframesByItemId[itemId]
    if (!item || !Object.hasOwn(itemById, itemId)) return false
    const scalar = item.properties.find(p => p.property === property)
    if (contains(scalar?.keyframes, keyframeId)) return true
    const proxy = getVectorPropertyProxy(property)
    if (!proxy) return false
    const vector = item.vectorProperties?.find(p => p.property === proxy.property)
    return contains(vector?.keyframes, getStoredVectorKeyframeId(keyframeId, proxy.axis))
  })
  if (kept.length !== selectedKeyframes.length) selectKeyframes(kept)
})
