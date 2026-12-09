export { convertTimelineToComposition } from '@/features/export/utils/timeline-to-composition'
export type { ClientExportSettings, RenderProgress } from '@/infrastructure/export/client-export-settings'

export const importCanvasRenderOrchestrator = async (): Promise<{
  renderSingleFrame: (options: Record<string, unknown>) => Promise<Blob>
  renderComposition: (options: Record<string, unknown>) => Promise<{ blob: Blob }>
}> => {
  throw new Error('Legacy browser canvas render orchestrator is retired in v2 desktop')
}
