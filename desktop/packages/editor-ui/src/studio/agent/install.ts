import { installAgentExport } from './export'
import { installAgentFrame } from './frame'
import { installAgentMedia } from './media'

export function installAgentBridges(): void {
  installAgentMedia()
  installAgentFrame()
  installAgentExport()
}
