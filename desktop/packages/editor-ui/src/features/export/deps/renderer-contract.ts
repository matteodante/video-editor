/**
 * Adapter exports for renderer dependencies.
 *
 * The canvas/WebGPU render engine lives in `src/runtime/renderer/`; the export
 * feature drives it through this contract (job pipeline, codec/settings model,
 * subtitle and output-target helpers). Export modules must not reach into
 * `@/runtime/renderer/**` directly.
 */

export type {
  ClientAudioContainer,
  ClientCodec,
  ClientExportSettings,
  ClientRenderResult,
  ClientVideoContainer,
  RenderProgress,
} from '@/_legacy/runtime/renderer/client-renderer'
export {
  estimateFileSize,
  formatBytes,
  getAudioBitrateForQuality,
  getCompatibleVideoCodecs,
  getDefaultAudioCodec,
  getDefaultVideoCodec,
  getPreferredContainerForCodec,
  getSupportedCodecs,
  getVideoBitrateForQuality,
  mapExportCodecToClientCodec,
  mapToClientSettings,
  selectFallbackVideoCodec,
  validateSettings,
} from '@/_legacy/runtime/renderer/client-renderer'
export { normalizeVideoCodec, resolveVideoBitrate } from '@/_legacy/runtime/renderer/video-bitrate'
export {
  buildNativeProjectPayload,
  isExtendedSettings,
  mapRequestedClientSettings,
  resolveClientSettings,
  runRender,
} from '../utils/native-render-pipeline'
export { buildTranscriptSubtitleCues } from '@/_legacy/runtime/renderer/embedded-subtitle-export'
export { releaseTemporaryExportOutput } from '@/_legacy/runtime/renderer/export-output-target'
export { chooseExportDestination, writeBlobToDestination, containerForMimeType } from '@/studio/export-file/destination'
export type { ExportDestination } from '@/studio/export-file/destination'
