export {
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  renameCompoundClip,
} from './composition-lifecycle-actions'
export {
  createMotionClip,
  createPreComp,
  openItemsInMotion,
} from './composition-precomp-actions'
export { dissolvePreComp } from './composition-dissolve-actions'
export {
  closeSequenceTab,
  createCompositeComposition,
  createSequence,
  insertCompositionIntoMain,
  isCompositionUsedInRootTimeline,
  openComposition,
  openCompositionAsTab,
  repairCompositeCompositionEditorialLeak,
  revealCompositionInMain,
  type CreateCompositeCompositionOptions,
} from './composition-navigation-actions'
