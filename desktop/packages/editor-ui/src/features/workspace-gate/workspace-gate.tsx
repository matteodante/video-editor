/**
 * WorkspaceGate (native disk workspace).
 *
 * Resolves `window.editorHost.workspace.getState()` before storage-protected
 * routes (`/projects*`, `/editor*`) render.
 */

import { useCallback, useEffect, useState } from 'react'
import { createLogger } from '@/shared/logging/logger'
import { requireWorkspaceHost } from '@/studio/desktop/bridge'
import {
  setWorkspaceCachePath,
  setWorkspaceRoot,
} from '@/_legacy/infrastructure/storage/workspace-fs/root'
import { WorkspaceGateSplash } from './workspace-gate-splash'
import { usePathname } from './use-pathname'

function isStorageProtectedPath(pathname: string): boolean {
  return pathname.startsWith('/projects') || pathname.startsWith('/editor')
}

const logger = createLogger('WorkspaceGate')

type GateStatus =
  | { kind: 'initializing' }
  | { kind: 'pick' }
  | { kind: 'ready' }

export function WorkspaceGate({ children }: { children: React.ReactNode }) {
  const [status, setStatus] = useState<GateStatus>({ kind: 'initializing' })
  const [error, setError] = useState<string | null>(null)
  const pathname = usePathname()
  const needsWorkspace = isStorageProtectedPath(pathname)

  const openWorkspace = useCallback(async (dirPath: string, cachePath: string) => {
    setWorkspaceRoot(dirPath)
    setWorkspaceCachePath(cachePath)
    try {
      const { bootstrapWorkspace } = await import(
        '@/_legacy/infrastructure/storage/workspace-fs/bootstrap'
      )
      await bootstrapWorkspace(dirPath)
    } catch (bootError) {
      logger.warn('bootstrapWorkspace failed', bootError)
    }
    setTimeout(() => {
      void import('./deps/trash-auto-purge').then(({ autoPurgeExpiredTrash }) =>
        autoPurgeExpiredTrash(),
      )
    }, 0)
    setStatus({ kind: 'ready' })
    window.dispatchEvent(new Event('freecut:ensure-toaster'))
  }, [])

  useEffect(() => {
    if (!needsWorkspace) return
    let cancelled = false
    void (async () => {
      const state = await requireWorkspaceHost().getState()
      if (cancelled) return
      if (!state.activePath) {
        setStatus({ kind: 'pick' })
        return
      }
      await openWorkspace(state.activePath, state.cachePath)
    })().catch((initError) => {
      logger.error('Gate initialization failed', initError)
      if (!cancelled) {
        setError(initError instanceof Error ? initError.message : String(initError))
        setStatus({ kind: 'pick' })
      }
    })
    return () => {
      cancelled = true
    }
  }, [needsWorkspace, openWorkspace])

  const handlePick = useCallback(async () => {
    setError(null)
    try {
      const next = await requireWorkspaceHost().chooseDirectory()
      if (!next.activePath) return
      await openWorkspace(next.activePath, next.cachePath)
    } catch (pickError) {
      logger.error('Choose workspace failed', pickError)
      setError(pickError instanceof Error ? pickError.message : String(pickError))
    }
  }, [openWorkspace])

  if (!needsWorkspace || status.kind === 'ready') {
    return <>{children}</>
  }

  return (
    <WorkspaceGateSplash
      status={status}
      error={error}
      onPickFolder={handlePick}
      onReconnect={handlePick}
    />
  )
}
