import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import type { EditorExtensions } from '@editor/host-bridge'
import { i18nReady } from './i18n'
import { App } from './app'
import { setEditorExtensions } from './extensions'
import { createLogger } from '@/shared/logging/logger'
import {
  getEditorProjectIdFromPathname,
  rememberLastEditorProjectId,
} from '@/shared/projects/last-editor-project'
import './index.css'
import './studio/fonts/ui-fonts'
import { installStudio } from '@/studio/sdk/install'
import { installAgentBridges } from '@/studio/agent/install'
import { registerTimelineProjectSaver } from '@/features/timeline/stores/timeline-persistence'

const log = createLogger('App')

/**
 * Mount the full editor React application into `rootElement` with optional vertical extensions.
 * Called by `apps/standalone` (AGPL-3.0-or-later / Commercial defaults) and `v2/droneclean/desktop/app` (GPLv3 DroneClean extensions).
 */
export function mountEditor(extensions: EditorExtensions = {}, rootElement?: HTMLElement | null): void {
  setEditorExtensions(extensions)
  registerTimelineProjectSaver()

  if (import.meta.env.DEV) {
    void import('@/app/debug').then(({ initializeDebugUtils }) => initializeDebugUtils())
  }

  const initialProjectId = getEditorProjectIdFromPathname(window.location.pathname)
  if (initialProjectId) {
    rememberLastEditorProjectId(initialProjectId)
  }

  window.addEventListener('unhandledrejection', (event) => {
    log.error('Unhandled promise rejection:', event.reason)
  })
  window.addEventListener('error', (event) => {
    log.error('Uncaught error:', event.error)
  })

  const target = rootElement ?? document.getElementById('root')
  if (!target) {
    throw new Error('Root element not found')
  }

  extensions.telemetry?.install?.()

  void i18nReady.then(() => {
    createRoot(target).render(
      <StrictMode>
        <App />
      </StrictMode>,
    )
    installStudio()
    installAgentBridges()
    extensions.onStartup?.()
  })
}
