import {
  MicRecorder,
  MicStartTimeoutError,
  extensionForMimeType,
  enumerateAudioInputs,
  hasMicRecordingSupport,
  startMicLevelMonitor,
  type MicRecorderResult,
  type MicMonitorHandle,
} from '@/_legacy/infrastructure/audio/mic-recorder'
import { blobUrlManager } from '@/_legacy/infrastructure/browser/blob-url-manager'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { useMicRecordingStore, isMicRecordingActive } from '@/shared/state/mic-recording-store'
import { getBrandExtension } from '@/extensions'
import { createLogger } from '@/shared/logging/logger'
import { i18n } from '@/i18n'
import { askDesktopMicrophone, isMicrophoneBlockedBySystem } from '@/studio/desktop/microphone'
import { useItemsStore } from '../stores/items-store'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { addItemOnNewTrack } from '../stores/actions/item-actions'
import { createClassicTrack } from '../utils/classic-tracks'
import { buildMediaTimelineItem } from '../utils/media-timeline-item-builder'
import { importMediaLibraryService } from '../deps/media-library-service'
import { useMediaLibraryStore } from '../deps/media-library-store'

const logger = createLogger('MicRecording')

const LEVEL_THROTTLE_MS = 40

let recorder: MicRecorder | null = null
let monitor: MicMonitorHandle | null = null
let monitorToken = 0
let transportUnsub: (() => void) | null = null
let projectUnsub: (() => void) | null = null
let elapsedTimer: ReturnType<typeof setInterval> | null = null
let startGeneration = 0
let suppressTransport = false
let mutedByRecording = false
let lastLevelAt = 0

export function isMicRecordingSupported(): boolean {
  return hasMicRecordingSupport()
}

export async function refreshMicDevices(): Promise<void> {
  try {
    const devices = await enumerateAudioInputs()
    const store = useMicRecordingStore.getState()
    store.setDevices(devices)
    if (store.selectedDeviceId && !devices.some((d) => d.deviceId === store.selectedDeviceId)) {
      store.setSelectedDeviceId(null)
    }
  } catch (error) {
    logger.warn('Failed to enumerate audio inputs', error)
  }
}

export async function startMicRecording(): Promise<void> {
  const store = useMicRecordingStore.getState()
  if (store.status !== 'idle') return

  if (!hasMicRecordingSupport()) {
    store.setError(i18n.t('recording.errors.unsupported'))
    return
  }

  const projectId = useMediaLibraryStore.getState().currentProjectId
  if (!projectId) {
    store.setError(i18n.t('recording.errors.noProject'))
    return
  }

  stopMicMonitor()

  store.setError(null)
  store.setStatus('requesting')
  const token = ++startGeneration

  const access = await askDesktopMicrophone()
  if (token !== startGeneration) return
  if (isMicrophoneBlockedBySystem(access)) {
    store.setStatus('idle')
    store.setError(
      i18n.t('recording.errors.systemBlocked', {
        defaultValue:
          `${getBrandExtension().appName} cannot use the microphone. Allow it in System Settings › Privacy & Security › Microphone, then try again.`,
      }),
    )
    return
  }

  const rec = new MicRecorder()
  recorder = rec

  try {
    await rec.start({
      deviceId: store.selectedDeviceId ?? undefined,
      noiseSuppression: store.noiseSuppression,
      autoGainControl: store.autoGainControl,
      onLevel: handleLevel,
    })
  } catch (error) {
    rec.dispose()
    if (recorder === rec) recorder = null
    if (token === startGeneration) {
      store.setStatus('idle')
      store.setError(describeGetUserMediaError(error))
    }
    return
  }

  if (token !== startGeneration) {
    rec.dispose()
    if (recorder === rec) recorder = null
    return
  }

  void refreshMicDevices()

  mutedByRecording = false
  if (store.muteWhileRecording && !usePlaybackStore.getState().muted) {
    usePlaybackStore.getState().setMuted(true)
    mutedByRecording = true
  }

  const playback = usePlaybackStore.getState()
  let anchor = playback.currentFrame
  if (!playback.isPlaying) {
    const contentEnd = useItemsStore.getState().maxItemEndFrame
    if (contentEnd > 0 && anchor >= contentEnd) {
      anchor = 0
      playback.setCurrentFrame(0)
    }
    suppressTransport = true
    playback.play()
    suppressTransport = false
  }

  store.setRecordStartFrame(anchor)
  store.setElapsedMs(0)
  store.setStatus('recording')
  startElapsedTimer()
  watchTransport()
  watchProject()
}

export function pauseMicRecording(): void {
  const store = useMicRecordingStore.getState()
  if (store.status !== 'recording' || !recorder) return

  recorder.pause()
  suppressTransport = true
  usePlaybackStore.getState().pause()
  suppressTransport = false

  stopElapsedTimer()
  store.setElapsedMs(recorder.elapsedMs())
  store.setStatus('paused')
}

export function resumeMicRecording(): void {
  const store = useMicRecordingStore.getState()
  if (store.status !== 'paused' || !recorder) return

  recorder.resume()
  suppressTransport = true
  usePlaybackStore.getState().play()
  suppressTransport = false

  startElapsedTimer()
  store.setStatus('recording')
}

export async function stopMicRecording(): Promise<void> {
  const store = useMicRecordingStore.getState()
  if (!isMicRecordingActive(store.status)) return

  transportUnsub?.()
  transportUnsub = null
  projectUnsub?.()
  projectUnsub = null
  stopElapsedTimer()

  suppressTransport = true
  usePlaybackStore.getState().pause()
  suppressTransport = false
  restoreMonitorMute()

  const rec = recorder
  recorder = null
  if (!rec) {
    store.reset()
    return
  }

  const projectId = useMediaLibraryStore.getState().currentProjectId
  const anchor = store.recordStartFrame

  store.setStatus('finalizing')

  let result: MicRecorderResult
  try {
    result = await rec.stop()
  } catch (error) {
    logger.error('Failed to stop recording', error)
    rec.dispose()
    store.reset()
    store.setError(i18n.t('recording.errors.failed'))
    return
  }

  try {
    await commitRecording(result, anchor, projectId)
    store.reset()
  } catch (error) {
    logger.error('Failed to save recording', error)
    store.reset()
    store.setError(i18n.t('recording.errors.saveFailed'))
  }
}

export function cancelMicRecording(): void {
  transportUnsub?.()
  transportUnsub = null
  projectUnsub?.()
  projectUnsub = null
  stopElapsedTimer()

  suppressTransport = true
  usePlaybackStore.getState().pause()
  suppressTransport = false
  restoreMonitorMute()

  recorder?.dispose()
  recorder = null
  useMicRecordingStore.getState().reset()
}

export function cancelPendingMicRecording(): void {
  if (useMicRecordingStore.getState().status !== 'requesting') return
  startGeneration += 1
  recorder?.dispose()
  recorder = null
  useMicRecordingStore.getState().reset()
}

export async function startMicMonitor(): Promise<void> {
  if (monitor || isMicRecordingActive(useMicRecordingStore.getState().status)) return
  const store = useMicRecordingStore.getState()
  const token = ++monitorToken
  try {
    const handle = await startMicLevelMonitor({
      deviceId: store.selectedDeviceId ?? undefined,
      noiseSuppression: store.noiseSuppression,
      autoGainControl: store.autoGainControl,
      onLevel: handleLevel,
    })
    if (token !== monitorToken || isMicRecordingActive(useMicRecordingStore.getState().status)) {
      handle.stop()
      return
    }
    monitor = handle
  } catch (error) {
    logger.warn('Failed to start mic monitor', error)
  }
}

export function stopMicMonitor(): void {
  monitorToken += 1
  monitor?.stop()
  monitor = null
  useMicRecordingStore.getState().setLevel(0)
}

function handleLevel(level: number): void {
  const now = performance.now()
  if (now - lastLevelAt < LEVEL_THROTTLE_MS) return
  lastLevelAt = now
  useMicRecordingStore.getState().setLevel(level)
}

function startElapsedTimer(): void {
  stopElapsedTimer()
  elapsedTimer = setInterval(() => {
    if (recorder) {
      useMicRecordingStore.getState().setElapsedMs(recorder.elapsedMs())
    }
  }, 100)
}

function stopElapsedTimer(): void {
  if (elapsedTimer !== null) {
    clearInterval(elapsedTimer)
    elapsedTimer = null
  }
}

function watchTransport(): void {
  transportUnsub?.()
  transportUnsub = usePlaybackStore.subscribe((state, prev) => {
    if (state.isPlaying === prev.isPlaying) return
    if (suppressTransport) return
    const status = useMicRecordingStore.getState().status
    if (state.isPlaying) {
      if (status === 'paused') {
        resumeMicRecording()
      }
      return
    }
    if (status === 'recording') {
      void stopMicRecording()
    }
  })
}

function watchProject(): void {
  projectUnsub?.()
  const startProjectId = useMediaLibraryStore.getState().currentProjectId
  projectUnsub = useMediaLibraryStore.subscribe((state, prev) => {
    if (state.currentProjectId === prev.currentProjectId) return
    if (state.currentProjectId !== startProjectId) {
      cancelMicRecording()
    }
  })
}

function restoreMonitorMute(): void {
  if (!mutedByRecording) return
  mutedByRecording = false
  usePlaybackStore.getState().setMuted(false)
}

async function commitRecording(
  result: MicRecorderResult,
  anchor: number,
  projectId: string | null,
): Promise<void> {
  if (result.blob.size === 0) {
    throw new Error('Recording produced no audio')
  }
  if (!projectId) {
    throw new Error('No project selected')
  }

  const extension = extensionForMimeType(result.mimeType)
  const stamp = new Date().toISOString().replace(/[:.]/g, '-').replace('T', '_').slice(0, 19)
  const fileName = `${i18n.t('recording.fileNamePrefix')}-${stamp}.${extension}`
  const file = new File([result.blob], fileName, {
    type: result.mimeType || 'audio/webm',
    lastModified: Date.now(),
  })

  const { mediaLibraryService } = await importMediaLibraryService()
  const media = await mediaLibraryService.importRecordedAudio(file, projectId, {
    fallbackDurationMs: result.durationMs,
  })

  if (useMediaLibraryStore.getState().currentProjectId !== projectId) {
    logger.warn('Project changed during finalization; skipping timeline placement')
    return
  }

  const fps = useTimelineSettingsStore.getState().fps
  const durationSeconds = media.duration
  const durationInFrames = Math.max(1, Math.round(durationSeconds * fps))

  const syncOffsetMs = useMicRecordingStore.getState().syncOffsetMs
  const from = Math.max(0, anchor + Math.round((syncOffsetMs / 1000) * fps))

  const blobUrl = blobUrlManager.acquire(media.id, result.blob)

  const tracks = useItemsStore.getState().tracks
  const maxOrder = tracks.reduce((max, track) => Math.max(max, track.order), 0)
  const newTrack = createClassicTrack({ tracks, kind: 'audio', order: maxOrder + 1 })

  const item = buildMediaTimelineItem({
    media: { duration: durationSeconds, fps: 0 },
    mediaId: media.id,
    mediaType: 'audio',
    label: fileName,
    projectFps: fps,
    blobUrl,
    canvasWidth: 0,
    canvasHeight: 0,
    placement: { trackId: newTrack.id, from, durationInFrames },
    originId: crypto.randomUUID(),
  })

  addItemOnNewTrack(item, [...tracks, newTrack])
  useMediaLibraryStore.getState().prependMediaItem(media)
  useSelectionStore.getState().selectItems([item.id])
}

function describeGetUserMediaError(error: unknown): string {
  if (error instanceof MicStartTimeoutError) {
    return i18n.t('recording.errors.startTimeout', {
      defaultValue:
        'The microphone did not start. Check that it is connected and allowed (System Settings › Privacy & Security › Microphone), then try again.',
    })
  }
  const name = error instanceof DOMException ? error.name : ''
  switch (name) {
    case 'NotAllowedError':
    case 'SecurityError':
      return i18n.t('recording.errors.permissionDenied')
    case 'NotFoundError':
    case 'OverconstrainedError':
      return i18n.t('recording.errors.noDevice')
    case 'NotReadableError':
      return i18n.t('recording.errors.deviceBusy')
    default:
      return i18n.t('recording.errors.startFailed')
  }
}
