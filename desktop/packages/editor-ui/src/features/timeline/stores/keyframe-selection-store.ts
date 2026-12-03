import { create } from 'zustand'
import type {
  KeyframeRef,
  KeyframeClipboard,
  AnimatableProperty,
  Keyframe,
  VectorAnimatableProperty,
  ItemKeyframes,
} from '@/types/keyframe'
import { useKeyframesStore } from './keyframes-store'
import { removeKeyframes, removeVectorKeyframe } from './actions/keyframe-actions'

interface KeyframeSelectionState {
  selectedKeyframes: KeyframeRef[]
  clipboard: KeyframeClipboard | null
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

function getVectorSelectionMapping(property: AnimatableProperty): {
  property: VectorAnimatableProperty
  axis: 'x' | 'y'
} | null {
  if (property === 'x') return { property: 'position', axis: 'x' }
  if (property === 'y') return { property: 'position', axis: 'y' }
  if (property === 'width') return { property: 'scale', axis: 'x' }
  if (property === 'height') return { property: 'scale', axis: 'y' }
  if (property === 'anchorX') return { property: 'anchor', axis: 'x' }
  if (property === 'anchorY') return { property: 'anchor', axis: 'y' }
  return null
}

function getStoredVectorId(keyframeId: string, axis: 'x' | 'y'): string {
  return axis === 'y' && keyframeId.endsWith(':y') ? keyframeId.slice(0, -2) : keyframeId
}

function resolveSelectedKeyframe(
  itemKeyframes: ItemKeyframes,
  ref: KeyframeRef,
): Keyframe | undefined {
  const scalarKeyframe = itemKeyframes.properties
    .find((property) => property.property === ref.property)
    ?.keyframes.find((keyframe) => keyframe.id === ref.keyframeId)
  if (scalarKeyframe) return scalarKeyframe

  const vector = getVectorSelectionMapping(ref.property)
  if (!vector) return undefined
  const vectorKeyframe = itemKeyframes.vectorProperties
    ?.find((candidate) => candidate.property === vector.property)
    ?.keyframes.find((candidate) => candidate.id === getStoredVectorId(ref.keyframeId, vector.axis))
  if (!vectorKeyframe) return undefined
  return {
    id: ref.keyframeId,
    frame: vectorKeyframe.frame,
    value: vectorKeyframe.value[vector.axis],
    easing: vectorKeyframe.easing,
    easingConfig: vectorKeyframe.easingConfig,
  }
}

export const useKeyframeSelectionStore = create<
  KeyframeSelectionState & KeyframeSelectionActions
>()((set, get) => ({
  selectedKeyframes: [],
  clipboard: null,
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
      const vector = getVectorSelectionMapping(property)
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
    const { selectedKeyframes } = get()
    if (selectedKeyframes.length === 0) return

    const keyframesState = useKeyframesStore.getState()

    const keyframeData: Array<{
      ref: KeyframeRef
      keyframe: Keyframe
    }> = []
    let minFrame = Infinity

    for (const ref of selectedKeyframes) {
      const itemKeyframes = keyframesState.getKeyframesForItem(ref.itemId)
      if (!itemKeyframes) continue

      const keyframe = resolveSelectedKeyframe(itemKeyframes, ref)
      if (!keyframe) continue

      keyframeData.push({ ref, keyframe })
      minFrame = Math.min(minFrame, keyframe.frame)
    }

    if (keyframeData.length === 0) return

    const clipboard: KeyframeClipboard = {
      keyframes: keyframeData.map(({ ref, keyframe }) => ({
        property: ref.property,
        frame: keyframe.frame - minFrame,
        value: keyframe.value,
        easing: keyframe.easing,
        easingConfig: keyframe.easingConfig,
      })),
      sourceItemId: selectedKeyframes[0]?.itemId,
      originFrame: minFrame,
      sourceRefs: keyframeData.map(({ ref }) => ({ ...ref })),
    }

    set({ clipboard, isCut: false })
  },

  cutSelectedKeyframes: () => {
    const state = get()
    if (state.selectedKeyframes.length === 0) return

    state.copySelectedKeyframes()
    const scalarRefs: KeyframeRef[] = []
    const removedVectorKeys = new Set<string>()
    const keyframesState = useKeyframesStore.getState()
    for (const ref of state.selectedKeyframes) {
      const vector = getVectorSelectionMapping(ref.property)
      const storedId = vector ? getStoredVectorId(ref.keyframeId, vector.axis) : ''
      const hasVectorKeyframe = vector
        ? keyframesState
            .getKeyframesForItem(ref.itemId)
            ?.vectorProperties?.find((candidate) => candidate.property === vector.property)
            ?.keyframes.some((candidate) => candidate.id === storedId)
        : false
      if (vector && hasVectorKeyframe) {
        const key = `${ref.itemId}:${vector.property}:${storedId}`
        if (!removedVectorKeys.has(key)) {
          removeVectorKeyframe(ref.itemId, vector.property, storedId)
          removedVectorKeys.add(key)
        }
      } else {
        scalarRefs.push(ref)
      }
    }
    if (scalarRefs.length > 0) removeKeyframes(scalarRefs)
    set({ selectedKeyframes: [], isCut: true })
  },

  clearClipboard: () =>
    set({
      clipboard: null,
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
