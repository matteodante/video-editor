export {
  deleteCompoundClips,
  getCompoundClipDeletionImpact,
  renameCompoundClip,
  type CompoundClipDeletionImpact,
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
  findCompositionInstanceInRoot,
  insertCompositionIntoMain,
  isCompositionUsedInRootTimeline,
  openComposition,
  openCompositionAsTab,
  repairCompositeCompositionEditorialLeak,
  revealCompositionInMain,
  type CreateCompositeCompositionOptions,
} from './composition-navigation-actions'
