import { syncPlaybackWithSession } from './engine-worker-playback'
import type { WorkerContext, WorkerReply } from './engine-worker-types'

function readCompositionDepths(
  session: NonNullable<WorkerContext['state']['session']>,
  projectJson: string,
): Record<string, { undoDepth: number; redoDepth: number }> | undefined {
  if (typeof session.historyDepths === 'function') {
    const raw = session.historyDepths()
    if (raw && typeof raw === 'object') {
      const normalized: Record<string, { undoDepth: number; redoDepth: number }> = {}
      for (const [cid, depth] of Object.entries(raw)) {
        normalized[cid] = {
          undoDepth: Number(depth?.undoDepth ?? 0),
          redoDepth: Number(depth?.redoDepth ?? 0),
        }
      }
      return normalized
    }
  }
  if (typeof session.undoDepth !== 'function' && typeof session.redoDepth !== 'function') {
    return undefined
  }
  try {
    const parsed = JSON.parse(projectJson) as {
      timeline?: { compositions?: Array<{ id?: unknown }> }
    }
    const comps = parsed?.timeline?.compositions
    if (!Array.isArray(comps)) return undefined
    const out: Record<string, { undoDepth: number; redoDepth: number }> = {}
    for (const comp of comps) {
      if (typeof comp?.id !== 'string' || comp.id.length === 0) continue
      out[comp.id] = {
        undoDepth: typeof session.undoDepth === 'function' ? session.undoDepth(comp.id) : 0,
        redoDepth: typeof session.redoDepth === 'function' ? session.redoDepth(comp.id) : 0,
      }
    }
    return out
  } catch {
    return undefined
  }
}

function readRecoveryNotice(
  session: NonNullable<WorkerContext['state']['session']>,
): { partialRecovery: boolean; reason?: string; quarantinedPath?: string } | undefined {
  if (typeof session.lastRecoveryNotice !== 'function') return undefined
  const raw = session.lastRecoveryNotice()
  if (!raw) return undefined
  return {
    partialRecovery: Boolean(raw.partialRecovery),
    ...(typeof raw.reason === 'string' && raw.reason.length > 0 ? { reason: raw.reason } : {}),
    ...(typeof raw.quarantinedPath === 'string' && raw.quarantinedPath.length > 0
      ? { quarantinedPath: raw.quarantinedPath }
      : {}),
  }
}

export function handleSessionMessage(
  ctx: WorkerContext,
  msg: Record<string, unknown>,
  reply: WorkerReply,
): boolean {
  const { addon, port, state } = ctx
  switch (msg.type) {
    case 'applyCommand': {
      const extraMedia = msg.media as Record<string, string> | undefined
      let deltaJson: string
      let playbackNeedsReopen = false
      if (state.session) {
        deltaJson = state.session.applyCommand(
          String(msg.commandJson ?? ''),
          typeof msg.baseRevision === 'number' ? msg.baseRevision : undefined,
          extraMedia,
        )
        playbackNeedsReopen = syncPlaybackWithSession(ctx, extraMedia).needsReopen
      } else if (state.playback && typeof state.playback.applyCommand === 'function') {
        deltaJson = state.playback.applyCommand(
          String(msg.commandJson ?? ''),
          typeof msg.baseRevision === 'number' ? msg.baseRevision : undefined,
          extraMedia,
        )
      } else {
        throw new Error('applyCommand: the engine session is not open')
      }
      const delta = JSON.parse(deltaJson) as Record<string, unknown>
      if (playbackNeedsReopen) delta.playbackNeedsReopen = true
      const sessionEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : undefined
      port.postMessage({ type: 'sessionDelta', openGeneration: state.generation, sessionEpoch, delta })
      reply({ type: 'applyCommandResult', delta })
      return true
    }
    case 'undo': {
      const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
      let deltaJson: string
      let playbackNeedsReopen = false
      if (state.session) {
        deltaJson = state.session.undo(compId)
        playbackNeedsReopen = syncPlaybackWithSession(ctx).needsReopen
      } else if (state.playback && typeof state.playback.undo === 'function') {
        deltaJson = state.playback.undo(compId)
      } else {
        throw new Error('undo: the engine session is not open')
      }
      const delta = JSON.parse(deltaJson) as Record<string, unknown>
      if (playbackNeedsReopen) delta.playbackNeedsReopen = true
      const sessionEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : undefined
      port.postMessage({ type: 'sessionDelta', openGeneration: state.generation, sessionEpoch, delta })
      reply({ type: 'undoResult', delta })
      return true
    }
    case 'redo': {
      const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
      let deltaJson: string
      let playbackNeedsReopen = false
      if (state.session) {
        deltaJson = state.session.redo(compId)
        playbackNeedsReopen = syncPlaybackWithSession(ctx).needsReopen
      } else if (state.playback && typeof state.playback.redo === 'function') {
        deltaJson = state.playback.redo(compId)
      } else {
        throw new Error('redo: the engine session is not open')
      }
      const delta = JSON.parse(deltaJson) as Record<string, unknown>
      if (playbackNeedsReopen) delta.playbackNeedsReopen = true
      const sessionEpoch = typeof msg.sessionEpoch === 'number' ? msg.sessionEpoch : undefined
      port.postMessage({ type: 'sessionDelta', openGeneration: state.generation, sessionEpoch, delta })
      reply({ type: 'redoResult', delta })
      return true
    }
    case 'revision':
      reply({
        type: 'revisionResult',
        revision: state.session
          ? state.session.revision()
          : state.playback && typeof state.playback.revision === 'function'
            ? state.playback.revision()
            : 0,
      })
      return true
    case 'projectJson': {
      if (state.session) {
        reply({ type: 'projectJsonResult', projectJson: state.session.projectJson() })
      } else if (state.playback && typeof state.playback.projectJson === 'function') {
        reply({ type: 'projectJsonResult', projectJson: state.playback.projectJson() })
      } else {
        throw new Error('projectJson: the engine session is not open')
      }
      return true
    }
    case 'sessionSnapshot': {
      const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
      if (state.session) {
        const projectJson = state.session.projectJson()
        const compositionDepths = readCompositionDepths(state.session, projectJson)
        reply({
          type: 'sessionSnapshotResult',
          revision: state.session.revision(),
          projectJson,
          undoDepth: typeof state.session.undoDepth === 'function' ? state.session.undoDepth(compId) : 0,
          redoDepth: typeof state.session.redoDepth === 'function' ? state.session.redoDepth(compId) : 0,
          ...(compositionDepths !== undefined ? { compositionDepths } : {}),
        })
      } else if (state.playback && typeof state.playback.projectJson === 'function') {
        reply({
          type: 'sessionSnapshotResult',
          revision: typeof state.playback.revision === 'function' ? state.playback.revision() : 0,
          projectJson: state.playback.projectJson(),
          undoDepth: 0,
          redoDepth: 0,
        })
      } else {
        throw new Error('sessionSnapshot: the engine session is not open')
      }
      return true
    }
    case 'queryExpression': {
      if (!state.session || typeof state.session.queryExpression !== 'function') {
        throw new Error('queryExpression: the engine session is not open')
      }
      reply({ type: 'queryExpressionResult', answer: state.session.queryExpression(String(msg.request ?? '')) })
      return true
    }
    case 'setItemExtensionOverlay': {
      if (!state.session || typeof state.session.setItemExtensionOverlay !== 'function') {
        throw new Error('setItemExtensionOverlay: the engine session is not open')
      }
      const compId = typeof msg.compositionId === 'string' ? msg.compositionId : undefined
      const itemId = String(msg.itemId ?? '')
      const key = String(msg.key ?? '')
      const valueJson = typeof msg.valueJson === 'string' ? msg.valueJson : undefined
      state.session.setItemExtensionOverlay(compId, itemId, key, valueJson)
      reply({ type: 'setItemExtensionOverlayResult' })
      return true
    }
    case 'saveProject': {
      const destination = String(msg.destination ?? '')
      const uiMetadataJson =
        typeof msg.uiMetadataJson === 'string' ? msg.uiMetadataJson : undefined
      const expectedBaseRevision =
        typeof msg.expectedBaseRevision === 'number' ? msg.expectedBaseRevision : undefined
      let rev: number
      let projectJson: string | undefined
      if (state.session) {
        rev = state.session.saveProject(destination, uiMetadataJson, expectedBaseRevision)
        if (typeof state.session.projectJson === 'function') {
          projectJson = state.session.projectJson()
        }
      } else if (state.playback && typeof state.playback.saveProject === 'function') {
        rev = state.playback.saveProject(destination)
        if (typeof state.playback.projectJson === 'function') {
          projectJson = state.playback.projectJson()
        }
      } else {
        throw new Error('saveProject: the engine session is not open')
      }
      reply({
        type: 'saveProjectResult',
        revision: rev,
        ...(projectJson !== undefined ? { projectJson } : {}),
      })
      return true
    }
    case 'openWithJournal': {
      const nextJ = String(msg.journalPath ?? '')
      const projJson = String(msg.projectJson ?? '')
      const extraMedia = msg.media as Record<string, string> | undefined
      let rev: number
      let recoveryNotice:
        | { partialRecovery: boolean; reason?: string; quarantinedPath?: string }
        | undefined
      if (typeof addon.EngineSession === 'function') {
        state.session ??= new addon.EngineSession()
        rev = state.session.openWithJournal(projJson, nextJ, extraMedia)
        recoveryNotice = readRecoveryNotice(state.session)
        if (syncPlaybackWithSession(ctx, extraMedia).needsReopen) {
          port.postMessage({
            type: 'sessionDelta',
            openGeneration: state.generation,
            delta: {
              revision: rev,
              command: 'openWithJournal',
              compositionId: state.activeCompositionId,
              changes: ['metadata'],
              affectedItemIds: [],
              affectedFrameRanges: [],
              playbackNeedsReopen: true,
            },
          })
        }
      } else if (state.playback && typeof state.playback.openWithJournal === 'function') {
        rev = state.playback.openWithJournal(projJson, nextJ, extraMedia)
      } else {
        throw new Error('openWithJournal: the engine session is not open')
      }
      reply({
        type: 'openWithJournalResult',
        revision: rev,
        ...(recoveryNotice ? { recoveryNotice } : {}),
      })
      return true
    }
    case 'checkJournal': {
      if (typeof addon.checkJournal !== 'function') {
        throw new Error('checkJournal is not supported by this native addon')
      }
      const status = addon.checkJournal(String(msg.journalPath ?? ''))
      reply({ type: 'checkJournalResult', status })
      return true
    }
    case 'recoverJournalSnapshot': {
      if (typeof addon.recoverJournalSnapshot !== 'function') {
        throw new Error('recoverJournalSnapshot is not supported by this native addon')
      }
      const projectJson = addon.recoverJournalSnapshot(String(msg.journalPath ?? ''))
      reply({ type: 'recoverJournalSnapshotResult', projectJson })
      return true
    }
    case 'recoverJournal': {
      const nextJ = String(msg.journalPath ?? '')
      const extraMedia = msg.media as Record<string, string> | undefined
      let rev: number
      let projectJson = ''
      let undoDepth = 0
      let redoDepth = 0
      let compositionDepths:
        | Record<string, { undoDepth: number; redoDepth: number }>
        | undefined
      let recoveryNotice:
        | { partialRecovery: boolean; reason?: string; quarantinedPath?: string }
        | undefined
      if (typeof addon.EngineSession === 'function') {
        state.session ??= new addon.EngineSession()
        rev = state.session.recoverJournal(nextJ, extraMedia)
        projectJson = state.session.projectJson()
        undoDepth = typeof state.session.undoDepth === 'function' ? state.session.undoDepth() : 0
        redoDepth = typeof state.session.redoDepth === 'function' ? state.session.redoDepth() : 0
        compositionDepths = readCompositionDepths(state.session, projectJson)
        recoveryNotice = readRecoveryNotice(state.session)
        if (syncPlaybackWithSession(ctx, extraMedia).needsReopen) {
          port.postMessage({
            type: 'sessionDelta',
            openGeneration: state.generation,
            delta: {
              revision: rev,
              command: 'recoverJournal',
              compositionId: state.activeCompositionId,
              changes: ['metadata'],
              affectedItemIds: [],
              affectedFrameRanges: [],
              playbackNeedsReopen: true,
            },
          })
        }
      } else if (state.playback && typeof state.playback.recoverJournal === 'function') {
        rev = state.playback.recoverJournal(nextJ, extraMedia)
        if (typeof state.playback.projectJson === 'function') {
          projectJson = state.playback.projectJson()
        }
      } else {
        throw new Error('recoverJournal: the engine session is not open')
      }
      reply({
        type: 'recoverJournalResult',
        revision: rev,
        projectJson,
        undoDepth,
        redoDepth,
        ...(compositionDepths !== undefined ? { compositionDepths } : {}),
        ...(recoveryNotice ? { recoveryNotice } : {}),
      })
      return true
    }
    case 'discardJournal': {
      const journalPath = String(msg.journalPath ?? '')
      const removed = state.session
        ? state.session.discardJournal(journalPath)
        : state.playback && typeof state.playback.discardJournal === 'function'
          ? state.playback.discardJournal(journalPath)
          : typeof addon.discardJournal === 'function'
            ? addon.discardJournal(journalPath)
            : false
      reply({ type: 'discardJournalResult', removed })
      return true
    }
    case 'writeProjectJsonChecked': {
      if (typeof addon.writeProjectJsonChecked !== 'function') {
        throw new Error('writeProjectJsonChecked is not supported by this native addon')
      }
      const destination = String(msg.destination ?? '')
      const projectJson = String(msg.projectJson ?? '')
      const expectedBaseRevision =
        typeof msg.expectedBaseRevision === 'number' ? msg.expectedBaseRevision : undefined
      const revision = addon.writeProjectJsonChecked(
        destination,
        projectJson,
        expectedBaseRevision,
      )
      reply({ type: 'writeProjectJsonCheckedResult', revision })
      return true
    }
    case 'sessionClose': {
      if (state.session) {
        state.session.close()
        state.session = null
      }
      // Preserve activeCompositionId only during live in-place reload (when playback is still
      // open); clear it when playback is closed so it cannot leak across projects.
      if (state.playback === null) {
        state.activeCompositionId = null
      }
      reply({ type: 'sessionClosed' })
      return true
    }
    default:
      return false
  }
}
