import { useState, useCallback, useEffect, useRef } from 'react'
import type { ExportJobRequest } from '@editor/host-bridge'
import type { ExportSettings, ExtendedExportSettings } from '@/types/export'
import type { RenderProgress, ClientRenderResult, ClientCodec } from '../deps/renderer'
import {
  mapToClientSettings,
  getSupportedCodecs,
  formatBytes,
  estimateFileSize,
  getVideoBitrateForQuality,
} from '../deps/renderer'
import {
  buildNativeProjectPayload,
  isExtendedSettings,
  mapRequestedClientSettings,
  resolveClientSettings,
  runRender,
} from '../deps/renderer'
import { getSideWork } from '@/infrastructure/side-work'
import type { NativeMasterFormat } from '@/studio/export/presets'
import {
  resolveDeliveryOutputExtension,
  type ExportAlphaMode,
} from '../utils/alpha-delivery'
import { trySmartCopyExport } from '../utils/smart-copy'
import { buildRenderSnapshot } from '../utils/build-render-job'
import { getSegmentWindow } from '../utils/export-range'
import { convertTimelineToComposition } from '../utils/timeline-to-composition'
import { prepareSubtitleExport } from '../utils/export-subtitles'
import { serializeSrt } from '@/shared/utils/subtitles'
import {
  chooseExportDestination,
  containerForMimeType,
  writeBlobToDestination,
  type ExportDestination,
} from '../deps/renderer'
import {
  settleTimelineSnapshot,
  useTimelineSettingsStore,
} from '@/features/export/deps/timeline'
import {
  getActiveExportSequenceId,
  getExportableSequence,
} from '@/features/export/deps/timeline-compositions'
import { useProjectStore } from '@/features/export/deps/projects'
import { DEFAULT_PROJECT_HEIGHT, DEFAULT_PROJECT_WIDTH } from '@/shared/projects/defaults'
import { resolveMediaUrls } from '@/features/export/deps/media-library'
import { sanitizeWorkspaceFileName } from '@/infrastructure/storage/workspace-fs/paths'
import { createLogger, createOperationId } from '@/shared/logging/logger'
import { getEditorExtensions } from '@/extensions'

const log = createLogger('Export')

const NATIVE_CONTAINERS: Record<NativeMasterFormat, 'mp4' | 'mov'> = {
  'hevc-main10': 'mp4',
  'prores-422-hq': 'mov',
}

export interface StartExportOptions {
  nativeFormat?: NativeMasterFormat
  /** Export the colour-managed project as HDR (10-bit HEVC in MP4); never a smart copy. */
  hdr?: ExportJobRequest['hdr']
  /** Optional Rust delivery codec override (ProRes 4444, WebM VP9 Alpha, OpenEXR, PNG sequence, DNxHR, AV1). */
  deliveryCodec?: string
  /** Optional alpha preservation mode (`none`, `straight`, `premultiplied`). */
  alphaMode?: ExportAlphaMode
  /** Optional audio codec override (`aac`, `pcm_s16le`, `pcm_s24le`, `opus`, `none`). */
  audioCodec?: string
  /** Explicit sequence to export (`null` for Main Timeline; defaults to the active sequence tab). */
  sequenceId?: string | null
}

export type ClientRenderStatus =
  | 'idle'
  | 'preparing'
  | 'rendering'
  | 'encoding'
  | 'finalizing'
  | 'completed'
  | 'failed'
  | 'cancelled'

interface UseClientRenderReturn {
  isExporting: boolean
  progress: number
  progressMessage?: string
  renderedFrames?: number
  totalFrames?: number
  status: ClientRenderStatus
  error: string | null
  result: ClientRenderResult | null
  savedTo: string | null
  savedPath: string | null

  startExport: (
    settings: ExportSettings | ExtendedExportSettings,
    options?: StartExportOptions,
  ) => Promise<'finished' | 'declined'>
  cancelExport: () => void
  downloadVideo: () => void
  resetState: () => void

  getSupportedCodecs: (options?: {
    resolution?: { width: number; height: number }
    quality?: ExportSettings['quality']
    bitrate?: number
  }) => Promise<ClientCodec[]>
  estimateFileSize: (settings: ExportSettings, durationSeconds: number) => string
}

/** The file name offered for an export: the project's, made safe for every file system. */
function exportBaseName(): string {
  return sanitizeWorkspaceFileName(useProjectStore.getState().currentProject?.name ?? '', 'export')
}

export function useClientRender(): UseClientRenderReturn {
  const [isExporting, setIsExporting] = useState(false)
  const [progress, setProgress] = useState(0)
  const [progressMessage, setProgressMessage] = useState<string>()
  const [renderedFrames, setRenderedFrames] = useState<number>()
  const [totalFrames, setTotalFrames] = useState<number>()
  const [status, setStatus] = useState<ClientRenderStatus>('idle')
  const [error, setError] = useState<string | null>(null)
  const [result, setResult] = useState<ClientRenderResult | null>(null)
  const [savedTo, setSavedTo] = useState<string | null>(null)
  const [savedPath, setSavedPath] = useState<string | null>(null)
  const resultRef = useRef<ClientRenderResult | null>(null)

  const abortControllerRef = useRef<AbortController | null>(null)

  useEffect(() => {
    if (!isExporting) return
    return getSideWork().hold('client-export')
  }, [isExporting])

  const handleProgress = useCallback((progressData: RenderProgress) => {
    setProgress(progressData.progress)
    setProgressMessage(progressData.message)
    setRenderedFrames(progressData.currentFrame)
    setTotalFrames(progressData.totalFrames)

    switch (progressData.phase) {
      case 'preparing':
        setStatus('preparing')
        break
      case 'rendering':
        setStatus('rendering')
        break
      case 'encoding':
        setStatus('encoding')
        break
      case 'finalizing':
        setStatus('finalizing')
        break
    }
  }, [])

  const startExport = useCallback(
    async (
      settings: ExportSettings | ExtendedExportSettings,
      options?: StartExportOptions,
    ): Promise<'finished' | 'declined'> => {
      const nativeFormat = options?.nativeFormat
      const hdr = options?.hdr
      const deliveryCodec = options?.deliveryCodec
      const alphaMode = options?.alphaMode
      const explicitAudioCodec = options?.audioCodec
      const opId = createOperationId()
      const event = log.startEvent('render', opId)
      let destination: ExportDestination | null = null

      const chooseDestination = async (
        container: string,
        native?: true,
      ): Promise<ExportDestination | 'unsupported' | 'declined'> => {
        const choice = await chooseExportDestination({
          container,
          baseName: exportBaseName(),
          ...(native ? { native } : {}),
        })
        return choice.status === 'chosen' ? choice.destination : choice.status
      }

      const abandon = (): 'declined' => {
        log.event('render', { opId, outcome: 'declined' })
        setStatus('idle')
        return 'declined'
      }

      try {
        resultRef.current = null
        setIsExporting(true)
        setProgress(0)
        setProgressMessage(undefined)
        setError(null)
        setResult(null)
        setSavedTo(null)
        setSavedPath(null)
        setStatus('preparing')

        abortControllerRef.current = new AbortController()

        await settleTimelineSnapshot()

        const seq = getExportableSequence(
          options?.sequenceId !== undefined ? options.sequenceId : getActiveExportSequenceId(),
        )
        const {
          tracks,
          items,
          transitions,
          keyframes,
          inPoint,
          outPoint,
          fps,
          busAudioEq,
          masterBusDb,
          backgroundColor,
          width: projectWidth,
          height: projectHeight,
        } = seq
        const currentProject = useProjectStore.getState().currentProject

        const requested = mapRequestedClientSettings(settings, fps)
        const { exportMode, renderWholeProject } = requested
        const effectiveInPoint = renderWholeProject ? null : inPoint
        const effectiveOutPoint = renderWholeProject ? null : outPoint
        const signal = abortControllerRef.current.signal

        const smartCopy =
          nativeFormat !== undefined || hdr !== undefined || deliveryCodec !== undefined
            ? null
            : await trySmartCopyExport(
                {
                  settings: requested.clientSettings,
                  tracks,
                  items,
                  transitions,
                  keyframes,
                  fps,
                  width: projectWidth,
                  height: projectHeight,
                  inPoint: effectiveInPoint,
                  outPoint: effectiveOutPoint,
                  busAudioEq,
                  masterBusDb,
                  colorManaged: Boolean(currentProject?.metadata?.colorManagement),
                },
                signal,
                handleProgress,
              )

        if (smartCopy?.result) {
          let copied = smartCopy.result
          const copyDestination = await chooseDestination(
            containerForMimeType(copied.mimeType) ?? requested.clientSettings.container,
          )
          if (copyDestination === 'declined') return abandon()
          if (copyDestination !== 'unsupported') {
            destination = copyDestination
            const fileSize = await writeBlobToDestination(destination, copied.blob, signal)
            await destination.commit()
            setSavedTo(destination.label)
            setSavedPath(destination.nativePath)
            copied = { ...copied, blob: new Blob([], { type: copied.mimeType }), fileSize, directOutput: true }
          }
          resultRef.current = copied
          setResult(copied)
          setStatus('completed')
          setProgress(100)
          getEditorExtensions().telemetry?.trackExportFinished?.(
            'dialog',
            'smart-copy',
            getEditorExtensions().telemetry?.exportedFormat?.(settings),
            copied.duration,
          )
          event.set('renderPath', 'smart-copy')
          event.success({
            fileSize: copied.fileSize,
            fileSizeFormatted: formatBytes(copied.fileSize),
            duration: copied.duration,
          })
          return 'finished'
        }

        const resolved =
          nativeFormat === undefined && deliveryCodec === undefined
            ? await resolveClientSettings(settings, fps)
            : { ...requested, codecFallback: undefined }
        const { codecFallback } = resolved
        let clientSettings = resolved.clientSettings
        if (codecFallback) event.set('codecFallback', codecFallback)

        const composition = convertTimelineToComposition(
          tracks,
          items,
          transitions,
          fps,
          projectWidth,
          projectHeight,
          effectiveInPoint,
          effectiveOutPoint,
          keyframes,
          backgroundColor,
          busAudioEq,
          masterBusDb,
        )
        const subtitles = prepareSubtitleExport(clientSettings.subtitleMode, composition)
        const frames = getSegmentWindow(seq, renderWholeProject)
        const nativePayload = buildNativeProjectPayload({
          snapshot: seq.id === null
            ? undefined
            : buildRenderSnapshot(seq, Boolean(currentProject?.metadata?.colorManagement)),
          inPoint: frames.start,
          outPoint: frames.end,
          omitSubtitles: subtitles.omitFromVideo,
        })

        let native: { format: NativeMasterFormat; path: string; bitrate: number } | undefined
        if (nativeFormat !== undefined) {
          const chosenNative = await chooseDestination(NATIVE_CONTAINERS[nativeFormat], true)
          if (chosenNative === 'declined') return abandon()
          if (chosenNative === 'unsupported' || chosenNative.nativePath === null) {
            if (chosenNative !== 'unsupported') await chosenNative.discard()
            throw new Error('A 10-bit export needs the desktop app: its FFmpeg decodes and encodes the frames')
          }
          destination = chosenNative
          native = {
            format: nativeFormat,
            path: chosenNative.nativePath,
            bitrate: Math.round(settings.videoBitrate ?? 100_000_000),
          }
        } else if (deliveryCodec !== undefined) {
          const chosenDelivery = await chooseDestination(
            resolveDeliveryOutputExtension(deliveryCodec),
            true,
          )
          if (chosenDelivery === 'declined') return abandon()
          if (chosenDelivery === 'unsupported' || chosenDelivery.nativePath === null) {
            if (chosenDelivery !== 'unsupported') await chosenDelivery.discard()
            throw new Error('Alpha, DNxHR, AV1, and image sequence exports require the desktop app')
          }
          destination = chosenDelivery
        } else {
          const chosen = await chooseDestination(clientSettings.container)
          if (chosen === 'declined') return abandon()
          if (chosen !== 'unsupported') {
            destination = chosen
            clientSettings = { ...clientSettings, destination: chosen.output }
          }
        }

        const extended = isExtendedSettings(settings)
        event.merge({
          mode: exportMode,
          fps,
          tracks: tracks.length,
          items: items.length,
          inPoint: effectiveInPoint,
          outPoint: effectiveOutPoint,
          renderWholeProject,
          keyframes: keyframes?.length ?? 0,
          projectResolution: `${projectWidth}x${projectHeight}`,
          videoContainer: extended ? settings.videoContainer : undefined,
          audioContainer: extended ? settings.audioContainer : undefined,
          subtitleMode: clientSettings.subtitleMode,
          projectId: currentProject?.id,
          codec: clientSettings.codec,
          container: clientSettings.container,
          resolution: `${clientSettings.resolution.width}x${clientSettings.resolution.height}`,
        })

        const totalCompositionItems = composition.tracks.reduce(
          (sum, t) => sum + (t.items?.length ?? 0),
          0,
        )
        const compositionDuration = composition.durationInFrames ?? 0

        event.merge({
          compositionDuration: compositionDuration,
          compositionDurationSec: compositionDuration / fps,
          compositionTracks: composition.tracks.length,
          compositionItems: totalCompositionItems,
        })

        const resolvedTracks = await resolveMediaUrls(composition.tracks, { useProxy: false })
        composition.tracks = resolvedTracks

        let totalResolvedItems = 0
        let itemsWithSrc = 0
        let itemsMissingSrc = 0
        for (const track of resolvedTracks) {
          for (const item of track.items ?? []) {
            totalResolvedItems++
            if ('src' in item && item.src) {
              itemsWithSrc++
            } else if (
              item.type === 'video' ||
              item.type === 'audio' ||
              item.type === 'image' ||
              item.type === 'lottie'
            ) {
              itemsMissingSrc++
              log.warn('Media item missing src after resolve', {
                opId,
                itemId: item.id,
                type: item.type,
                mediaId: item.mediaId,
              })
            }
          }
        }

        event.merge({
          resolvedItems: totalResolvedItems,
          itemsWithSrc,
          itemsMissingSrc,
        })

        const {
          result: renderResult,
          renderPath,
          fallbackReason,
        } = await runRender({
          clientSettings,
          exportMode,
          composition,
          signal,
          onProgress: handleProgress,
          nativePayload,
          ...(destination?.nativePath ? { outPath: destination.nativePath } : {}),
          ...(native ? { native } : {}),
          ...(hdr ? { hdr } : {}),
          ...(deliveryCodec ? { deliveryCodec } : {}),
          ...(alphaMode ? { alphaMode } : {}),
          ...(explicitAudioCodec ? { audioCodec: explicitAudioCodec } : {}),
        })
        if (fallbackReason) event.set('workerFallbackReason', fallbackReason)

        let finalResult = renderResult
        const sidecarCues = subtitles.sidecarCues
        if (sidecarCues !== null) {
          // Without a chosen file there is no engine to write it (a browser download): the file comes with the video.
          if (!destination) {
            finalResult = {
              ...renderResult,
              subtitleSidecar: { filename: 'subtitles.srt', content: serializeSrt(sidecarCues) },
            }
          }
          event.set('subtitleSidecarCues', sidecarCues.length)
        }
        if (destination) {
          const savedSize = await destination.commit(sidecarCues === null ? undefined : { cues: sidecarCues })
          setSavedTo(destination.label)
          setSavedPath(destination.nativePath)
          if (native || renderResult.directOutput) {
            finalResult = {
              ...finalResult,
              fileSize: savedSize ?? renderResult.fileSize,
              directOutput: true,
            }
          }
        }

        resultRef.current = finalResult
        setResult(finalResult)
        setStatus('completed')
        setProgress(100)

        getEditorExtensions().telemetry?.trackExportFinished?.(
          'dialog',
          native ? 'native' : 'browser',
          getEditorExtensions().telemetry?.exportedFormat?.(settings),
          renderResult.duration,
        )
        event.set('renderPath', renderPath)
        event.success({
          fileSize: finalResult.fileSize,
          fileSizeFormatted: formatBytes(finalResult.fileSize),
          duration: renderResult.duration,
        })
        return 'finished'
      } catch (err) {
        await destination?.discard()
        if (err instanceof DOMException && err.name === 'AbortError') {
          event.set('outcome', 'cancelled')
          event.set('duration_ms', Date.now())
          log.event('render', { opId, outcome: 'cancelled' })
          setStatus('cancelled')
        } else {
          event.failure(err)
          const message = err instanceof Error ? err.message : 'Failed to export'
          setError(message)
          setStatus('failed')
        }
        return 'finished'
      } finally {
        setIsExporting(false)
        abortControllerRef.current = null
      }
    },
    [handleProgress],
  )

  const cancelExport = useCallback(() => {
    if (abortControllerRef.current) {
      abortControllerRef.current.abort()
      setStatus('cancelled')
      setIsExporting(false)
    }
  }, [])

  const downloadVideo = useCallback(() => {
    if (!result || result.directOutput) return

    const url = URL.createObjectURL(result.blob)
    const a = document.createElement('a')
    a.href = url

    let extension = 'mp4'
    const mime = result.mimeType.toLowerCase()
    if (mime.includes('webm')) extension = 'webm'
    else if (mime.includes('matroska')) extension = 'mkv'
    else if (mime.includes('quicktime') || mime.includes('mov')) extension = 'mov'
    else if (mime.includes('audio/mpeg') || mime.includes('mp3')) extension = 'mp3'
    else if (mime.includes('audio/wav') || mime.includes('wave')) extension = 'wav'
    else if (mime.includes('audio/aac') || mime.includes('adts')) extension = 'aac'

    const baseName = exportBaseName()
    a.download = `${baseName}.${extension}`
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)

    requestIdleCallback(() => URL.revokeObjectURL(url))

    const sidecar = result.subtitleSidecar
    if (sidecar) {
      const sidecarExt = sidecar.filename.split('.').pop() ?? 'srt'
      const sidecarBlob = new Blob([sidecar.content], { type: 'text/plain;charset=utf-8' })
      const sidecarUrl = URL.createObjectURL(sidecarBlob)
      const sidecarLink = document.createElement('a')
      sidecarLink.href = sidecarUrl
      sidecarLink.download = `${baseName}.${sidecarExt}`
      document.body.appendChild(sidecarLink)
      sidecarLink.click()
      document.body.removeChild(sidecarLink)
      requestIdleCallback(() => URL.revokeObjectURL(sidecarUrl))
    }
  }, [result])

  const resetState = useCallback(() => {
    abortControllerRef.current?.abort()
    abortControllerRef.current = null
    setIsExporting(false)
    setProgress(0)
    setProgressMessage(undefined)
    setRenderedFrames(undefined)
    setTotalFrames(undefined)
    setStatus('idle')
    setError(null)
    setSavedTo(null)
    setSavedPath(null)
    resultRef.current = null
    setResult(null)
  }, [])

  useEffect(
    () => () => {
      resultRef.current = null
    },
    [],
  )

  const getSupportedCodecsForResolution = useCallback(
    async (options?: {
      resolution?: { width: number; height: number }
      quality?: ExportSettings['quality']
      bitrate?: number
    }) => {
      const currentProject = useProjectStore.getState().currentProject
      const width =
        options?.resolution?.width ?? currentProject?.metadata?.width ?? DEFAULT_PROJECT_WIDTH
      const height =
        options?.resolution?.height ?? currentProject?.metadata?.height ?? DEFAULT_PROJECT_HEIGHT
      const bitrate =
        options?.bitrate ??
        (options?.quality ? getVideoBitrateForQuality(options.quality) : undefined)

      const codecs = await getSupportedCodecs({ width, height, bitrate })
      return codecs
    },
    [],
  )

  const estimateFileSizeForSettings = useCallback(
    (settings: ExportSettings, durationSeconds: number) => {
      const fps = useTimelineSettingsStore.getState().fps
      const clientSettings = mapToClientSettings(settings, fps)
      const bytes = estimateFileSize(clientSettings, durationSeconds)
      return formatBytes(bytes)
    },
    [],
  )

  return {
    isExporting,
    progress,
    progressMessage,
    renderedFrames,
    totalFrames,
    status,
    error,
    result,
    savedTo,
    savedPath,
    startExport,
    cancelExport,
    downloadVideo,
    resetState,
    getSupportedCodecs: getSupportedCodecsForResolution,
    estimateFileSize: estimateFileSizeForSettings,
  }
}
