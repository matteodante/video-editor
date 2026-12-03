export {
  getAllProjects,
  getProject,
  createProject,
  updateProject,
  deleteProject,
  getDBStats,
} from '@/_legacy/infrastructure/storage/workspace-fs/projects'

export {
  getAllMedia,
  getAllMediaMetadata,
  getMedia,
  createMedia,
  updateMedia,
  deleteMedia,
  validateMediaHandle,
  type MediaHandleValidation,
} from '@/_legacy/infrastructure/storage/workspace-fs/media'

export {
  saveThumbnail,
  getThumbnailByMediaId,
  getThumbnailsByMediaIds,
  deleteThumbnailsByMediaId,
  saveProjectThumbnail,
  loadProjectThumbnail,
} from '@/_legacy/infrastructure/storage/workspace-fs/thumbnails'

export {
  incrementContentRef,
  decrementContentRef,
  deleteContent,
} from '@/_legacy/infrastructure/storage/workspace-fs/content'

export {
  associateMediaWithProject,
  removeMediaFromProject,
  removeMediaBatchFromProject,
  getProjectMediaIds,
  getProjectsUsingMedia,
  getMediaForProject,
} from '@/_legacy/infrastructure/storage/workspace-fs/project-media'

export {
  getWaveform,
  getWaveformRecord,
  getWaveformMeta,
  getWaveformBins,
  saveWaveformMeta,
  saveWaveformBin,
  deleteWaveform,
} from '@/_legacy/infrastructure/storage/workspace-fs/waveforms'

export {
  saveGifFrames,
  getGifFrames,
  deleteGifFrames,
  clearAllGifFrames,
} from '@/_legacy/infrastructure/storage/workspace-fs/gif-frames'

export {
  getDecodedPreviewAudio,
  saveDecodedPreviewAudio,
  deleteDecodedPreviewAudio,
} from '@/_legacy/infrastructure/storage/workspace-fs/decoded-preview-audio'

export {
  getTranscript,
  getTranscriptMediaIds,
  saveTranscript,
  deleteTranscript,
} from '@/_legacy/infrastructure/storage/workspace-fs/transcripts'

export {
  getCaptionsByContentHash,
  saveCaptions,
  adoptCaptionsFromCache,
  deleteCaptions,
  saveCaptionThumbnail,
  getCaptionThumbnailBlob,
  probeCaptionThumbnail,
  deleteCaptionThumbnails,
  saveCaptionEmbeddings,
  getCaptionEmbeddings,
  getCaptionsEmbeddingsMeta,
  deleteCaptionEmbeddings,
  saveCaptionImageEmbeddings,
  getCaptionImageEmbeddings,
} from '@/_legacy/infrastructure/storage/workspace-fs/captions'

export {
  hasMediaSource,
  readMediaSource,
  writeMediaSource,
} from '@/_legacy/infrastructure/storage/workspace-fs/media-source'

export {
  mirrorBlobToWorkspace,
  mirrorJsonToWorkspace,
  readWorkspaceBlob,
  removeWorkspaceCacheEntry,
} from '@/_legacy/infrastructure/storage/workspace-fs/cache-mirror'

export { proxyDir, proxyFilePath, proxyMetaPath } from '@/_legacy/infrastructure/storage/workspace-fs/paths'

export {
  getEmbeddedSubtitleSidecar,
  saveEmbeddedSubtitleSidecar,
} from '@/_legacy/infrastructure/storage/workspace-fs/embedded-subtitles'

export { deleteScenes } from '@/_legacy/infrastructure/storage/workspace-fs/scenes'

export { readAiOutput } from '@/_legacy/infrastructure/storage/workspace-fs/ai-outputs'

export {
  sweepWorkspaceOrphans,
  type OrphanSweepReport,
  type OrphanSweepOptions,
} from '@/_legacy/infrastructure/storage/workspace-fs/orphan-sweep'

export {
  saveExportFile,
  listExportFiles,
  readExportFile,
  deleteExportFile,
  workspaceFolderName,
  type ExportFileEntry,
} from '@/_legacy/infrastructure/storage/workspace-fs/exports'

export {
  loadRenderQueue,
  saveRenderQueue,
} from '@/_legacy/infrastructure/storage/workspace-fs/render-queue'

export {
  softDeleteProject,
  restoreProject,
  listTrashedProjects,
  getTrashedProjectMediaIds,
  sweepTrashOlderThan,
  DEFAULT_TRASH_TTL_MS,
  type TrashedProjectEntry,
} from '@/_legacy/infrastructure/storage/workspace-fs/trash'

export {
  readUserEffectPresets,
  saveUserEffectPresets,
  type UserEffectPreset,
} from '@/_legacy/infrastructure/storage/workspace-fs/effect-presets'

export {
  readAnimationPresets,
  saveAnimationPresets,
  sanitizeAnimationPresets,
  type AnimationPreset,
  type AnimationPresetProperty,
  type AnimationPresetVectorProperty,
} from '@/_legacy/infrastructure/storage/workspace-fs/animation-presets'
