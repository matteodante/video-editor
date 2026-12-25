import { create } from 'zustand'
import type { KeyframeRef, KeyframeClipboard, AnimatableProperty } from '@/types/keyframe'
import {
  VECTOR_PROPERTY_PAIRS,
  getLegacyVectorKeyframeFrame,
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
} from '@/features/timeline/deps/keyframes-contract'
import { useClipboardStore } from '@/shared/state/clipboard'
import { useKeyframesStore } from './keyframes-store'
import { useSessionStore } from './session-store'
import { registerKeyframeSelectionReconciler } from './session-projection'
import { submitKeyframesMutation } from './actions/keyframe-actions'
import { getOpenSceneCamera, getOpenSceneLight } from './scene-cameras'
import { removeStoredKeyframes, resolveStoredKeyframes } from './stored-keyframes'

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

  /** `itemId`: only the keys of that clip, when several clips have selected ones. */
  copySelectedKeyframes: (itemId?: string) => void
  cutSelectedKeyframes: (itemId?: string) => void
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

function refsOf(refs: KeyframeRef[], itemId: string | undefined): KeyframeRef[] {
  return itemId === undefined ? refs : refs.filter((ref) => ref.itemId === itemId)
}

function snapshotKeyframes(selectedKeyframes: KeyframeRef[]): KeyframeClipboard | undefined {
  const stored = resolveStoredKeyframes(selectedKeyframes)
  if (stored.length === 0) return
  const minFrame = Math.min(...stored.map((key) => key.keyframe.frame))
  const keyframes = stored.map((key): KeyframeClipboard['keyframes'][number] => {
    const { frame, easing, easingConfig } = key.keyframe
    const common = { property: key.ref.property, frame: frame - minFrame, easing, easingConfig }
    if (key.kind === 'scalar') return { ...common, value: key.keyframe.value }
    const { value, spatial, temporalEase } = key.keyframe
    return { ...common, value: value[key.axis], vector: { value, spatial, temporalEase } }
  })

  return structuredClone({
    keyframes,
    sourceItemId: stored[0]?.ref.itemId,
    originFrame: minFrame,
    sourceRefs: stored.map((key) => key.ref),
  })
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

  copySelectedKeyframes: (itemId) => {
    const clipboard = snapshotKeyframes(refsOf(get().selectedKeyframes, itemId))
    if (!clipboard) return

    useClipboardStore.getState().clearItemsClipboard()
    useClipboardStore.getState().clearTransitionClipboard()
    set({ clipboard, pendingCut: null, isCut: false })
  },

  cutSelectedKeyframes: (itemId) => {
    const { selectedKeyframes } = get()
    const cut = refsOf(selectedKeyframes, itemId)
    const clipboard = snapshotKeyframes(cut)
    if (!clipboard) return
    set({ pendingCut: clipboard })
    const refs = clipboard.sourceRefs
    submitKeyframesMutation(
      'REMOVE_KEYFRAMES',
      new Set(refs.map((ref) => ref.itemId)),
      () => removeStoredKeyframes(refs),
      { count: refs.length },
      () => {
        if (get().pendingCut !== clipboard) return
        useClipboardStore.getState().clearItemsClipboard()
        useClipboardStore.getState().clearTransitionClipboard()
        set({
          clipboard,
          pendingCut: null,
          isCut: true,
          ...(get().selectedKeyframes === selectedKeyframes
            ? { selectedKeyframes: selectedKeyframes.filter((ref) => !cut.includes(ref)) }
            : {}),
        })
      },
    )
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
    if (!item || !(Object.hasOwn(itemById, itemId) || getOpenSceneCamera(itemId) || getOpenSceneLight(itemId))) return false
    const scalar = item.properties.find(p => p.property === property)
    if (contains(scalar?.keyframes, keyframeId)) return true
    const proxy = getVectorPropertyProxy(property)
    if (!proxy) return false
    const storedId = getStoredVectorKeyframeId(keyframeId, proxy.axis)
    const vector = item.vectorProperties?.find(p => p.property === proxy.property)
    if (contains(vector?.keyframes, storedId)) return true
    const frame = getLegacyVectorKeyframeFrame(proxy.property, storedId)
    const pair = VECTOR_PROPERTY_PAIRS.find((entry) => entry.property === proxy.property)
    if (frame === null || !pair) return false
    return item.properties.some(
      (lane) =>
        (lane.property === pair.primary || lane.property === pair.secondary) &&
        lane.keyframes.some((keyframe) => keyframe.frame === frame),
    )
  })
  if (kept.length !== selectedKeyframes.length) selectKeyframes(kept)
})
