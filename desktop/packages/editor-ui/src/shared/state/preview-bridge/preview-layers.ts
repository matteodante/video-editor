import { usePreviewBridgeStore } from './store'
import type { EditorCommand, HostBridge } from '@editor/host-bridge'

type DocumentBridge = HostBridge['document']
type Layers = () => EditorCommand[]
const providers = new WeakMap<DocumentBridge, Layers>()

// Commands and layout queries belong to the edited composition. Only the monitor
// target changes when a nested composition is shown in the final timeline.
export function monitorTarget(compositionId: string | null | undefined): string | undefined {
  const { mainPreview } = usePreviewBridgeStore.getState()
  return mainPreview?.id === compositionId ? undefined : compositionId ?? undefined
}

/** The monitor owns temporary layers, including captions absent from the stored timeline. */
export function bindPreviewLayers(document: DocumentBridge, layers: Layers) {
  providers.set(document, layers)
  return () => {
    if (providers.get(document) === layers) providers.delete(document)
  }
}

/** Direct controls replace the whole native preview, even when cancelling a gesture. */
export function previewWithLayers(
  document: DocumentBridge | undefined,
  command: EditorCommand | null,
  ...target: [compositionId?: string]
) {
  if (!document) return
  const layers = providers.get(document)?.()
  if (layers?.length && document.previewCommand) {
    document.previewCommand({
      op: 'batch', cross_scope: true, commands: command ? [command, ...layers] : layers,
    }, ...target)
  } else if (command) document.previewCommand?.(command, ...target)
  else document.clearPreviewPatch?.(...target)
}
