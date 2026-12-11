export type {
  DroppableMediaType,
  DroppedSourceRange,
  SubComposition,
} from '@/features/timeline/contracts/preview'
export {
  addItem,
  addItemOnNewTrack,
  addItemWithLinkedAudio,
  applyAutoKeyframeOperations,
  buildDroppedMediaTimelineItem,
  buildSubCompositionInput,
  buildSubCompositionPreviewSignature,
  commitMaskEdit,
  createClassicTrack,
  createOverlayLayerTrack,
  createScrubThrottleState,
  createTimelineTemplateItem,
  findBestCanvasDropPlacement,
  getDefaultGeneratedLayerDurationInFrames,
  getDroppedMediaDurationInFrames,
  readDroppedSourceRange,
  getSynchronizedLinkedItems,
  getTrackKind,
  isTimelineTemplateDragData,
  performInsertEdit,
  performOverwriteEdit,
  resolveEffectiveTrackStates,
  resolveSourceEditTrackTargets,
  setItemEffects,
  setTracks,
  shouldCommitScrubFrame,
  timelineToSourceFrames,
  updateEffect,
  updateItem,
  updateItemTransform,
  updateItemsTransformMap,
  updateVectorKeyframe,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useKeyframesStore,
  useMediaDependencyStore,
  useRippleEditPreviewStore,
  useRollingEditPreviewStore,
  useSlideEditPreviewStore,
  useSlipEditPreviewStore,
  useTimelineSettingsStore,
  useTimelineViewportStore,
  useTransitionsStore,
  useWaveform,
} from '@/features/timeline/contracts/preview'

export {
  buildMinimalSessionPatch,
  buildCanonicalProjectSnapshot,
  uiKeyframesToCanonical21,
  type CanonicalProjectDoc,
} from '@/features/timeline/stores/session-projection'
export { useSessionStore } from '@/features/timeline/stores/session-store'
export { refusedItemId } from '@/features/timeline/stores/session-refusal'
export { buildTimelineFromStores } from '@/features/timeline/stores/timeline-persistence'
export { useMarkersStore } from '@/features/timeline/stores/markers-store'
export const importFilmstripCache = () => import('@/features/timeline/services/filmstrip-cache')
