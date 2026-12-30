import { ColorScopesPanel } from './color-scopes-panel'

export function ColorScopesMonitor({ onClose }: { onClose: () => void }) {
  return <ColorScopesPanel open embedded embeddedLayout="stack" onClose={onClose} />
}
