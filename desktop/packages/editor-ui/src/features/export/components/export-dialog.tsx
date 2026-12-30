import { useState, useEffect, useMemo, useRef, useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { Dialog, DialogContent } from '@/components/ui/dialog'
import { toast } from 'sonner'
import type { ExportSettings, ExtendedExportSettings, CompositionInputProps, SubtitleExportMode } from '@/types/export'
import { useClientRender } from '../hooks/use-client-render'
import { useExportDialogView } from '../hooks/use-export-dialog-view'
import { useActiveMaster, useNativePresetCapabilities } from '@/studio/export/use-native-preset-capabilities'
import { buildRenderJob, buildSegmentJobs, rangesFromFixedDuration, rangesFromMarkers } from '../utils/build-render-job'
import { useRenderQueueStore, type RenderJob } from '../stores/render-queue-store'
import {
  getActiveExportSequenceId, getEffectiveCompositionsForExport, getExportableSequence,
  listExportableSequences, type ExportableSequence,
} from '@/features/export/deps/timeline-compositions'
import { settleTimelineSnapshot } from '@/features/export/deps/timeline'
import { useProjectStore } from '@/features/export/deps/projects'
import { framesToSeconds } from '@/shared/utils/time-utils'
import { assessExportPreflight, type ExportPreflightResult } from '../utils/export-preflight'
import {
  getDefaultVideoCodec, estimateFileSize, mapToClientSettings, resolveVideoBitrate,
  type ClientCodec, type ClientVideoContainer,
} from '../deps/renderer'
import { ExportDialogHeading } from './export-dialog-heading'
import { ExportSettingsView } from './export-settings-view'
import { ExportProgressView } from './export-progress-view'
import { ExportCompleteView } from './export-complete-view'
import { ExportNoticeView } from './export-notice-view'
import { useBrokenMediaIds, useMediaMetadataById } from '../deps/media-library'
import { useHdrCapabilities } from '../deps/settings'
import { assessSmartCopyEligibility, type SmartCopyAssessment } from '../utils/smart-copy'
import {
  HDR_CODEC, HDR_CONTAINER, carriesHdr, dynamicRangeOptions, onlyAvailable, type ExportDynamicRange,
} from '../utils/export-dynamic-range'
import { detectTranscriptSubtitles, SUBTITLE_EXPORT_MODES } from '../utils/export-subtitles'
import {
  findDominantVideoMediaId, getExportRange, getQueueRange, getSegmentWindow, getTimelineDurationFrames, hasInOutRange,
} from '../utils/export-range'
import {
  areExportActionsDisabled, doesPreflightBlockExport, resolveFallbackCodec, resolveSupportedContainer,
} from '../utils/export-capabilities'
import {
  EXPORT_PRESETS, findActivePresetId, getResolutionOptions, getVideoCodecOptions,
  getVideoContainerOptions, scaledResolution, type ExportPresetChoice,
} from '../utils/export-options'
import {
  getPilotPresets, isPilotPresetId, resolvePilotPreset, shouldUseNoEditList, type PresetContext,
} from '@/studio/export/presets'
import {
  DELIVERY_PRESETS, codecSupportsAlpha, getDeliveryPreset, isDeliveryPresetId, matchingDeliveryPreset,
  type DeliveryPresetId, type ExportAlphaMode,
} from '../utils/alpha-delivery'
import { getNativeRenderQueueBridge } from '../utils/native-render-queue-bridge'
import { dedupeRenderJobsFileNames, prepareNativeQueueSpecs } from '../utils/render-queue-enqueue'

export interface ExportDialogProps {
  open: boolean
  onClose: () => void
  onOpenRenderQueue?: () => void
}

function getDefaultCodecForFormat(format: 'mp4' | 'webm'): ExportSettings['codec'] {
  return getDefaultVideoCodec(format)
}

export function buildExportPresetChoices(
  presetContext: PresetContext,
  nativeEncoder: boolean,
): ExportPresetChoice[] {
  const pilot = getPilotPresets(presetContext)
  const hasSmallFile = pilot.some((p) => p.id === 'small-file')
  return [
    ...pilot,
    ...(nativeEncoder ? DELIVERY_PRESETS.map(({ id, labelKey }) => ({ id, labelKey })) : []),
    ...(hasSmallFile ? EXPORT_PRESETS.filter((p) => p.id !== 'small') : EXPORT_PRESETS),
  ]
}

export function resolveSmartDefaultExport(params: {
  sourceCodec?: string
  items: ReadonlyArray<{ type: string; inputColor?: string }>
  presetContext: PresetContext
  width: number
  height: number
}): { container: ClientVideoContainer; settings: ExportSettings } {
  const codec = (params.sourceCodec ?? '').toLowerCase()
  const isProRes = /prores|^ap(ch|cn|cs|co|4h|4x)/.test(codec)
  const isHevc = /hevc|h265|hvc1|hev1/.test(codec)
  const hasLogInput = params.items.some(
    (item) => item.type === 'video' && Boolean(item.inputColor) && item.inputColor !== 'none',
  )
  const preferredPilot = isProRes
    ? resolvePilotPreset('master-prores', params.presetContext) ??
      resolvePilotPreset('master-hevc-10bit', params.presetContext)
    : isHevc || hasLogInput
      ? resolvePilotPreset('master-hevc-10bit', params.presetContext)
      : null
  if (preferredPilot) {
    return {
      container: preferredPilot.container,
      settings: { ...preferredPilot.settings, resolution: { width: params.width, height: params.height } },
    }
  }
  return {
    container: 'mp4',
    settings: {
      codec: isHevc || hasLogInput ? 'h265' : getDefaultCodecForFormat('mp4'),
      quality: isHevc || hasLogInput ? 'high' : 'medium',
      resolution: { width: params.width, height: params.height },
      rateControl: 'auto',
      smartCopy: true,
    },
  }
}

export function ExportDialog({ open, onClose, onOpenRenderQueue }: ExportDialogProps) {
  const { t } = useTranslation()
  const [selectedSequenceId, setSelectedSequenceId] = useState<string | null>(() =>
    getActiveExportSequenceId(),
  )
  const [sequenceOptions, setSequenceOptions] = useState<
    Array<{ id: string | null; name: string }>
  >([])
  const [exportable, setExportable] = useState<ExportableSequence>(() =>
    getExportableSequence(getActiveExportSequenceId()),
  )
  const [openSyncToken, setOpenSyncToken] = useState(0)
  const syncedOpenTokenRef = useRef(0)
  useEffect(() => {
    if (!open) return
    const id = getActiveExportSequenceId()
    setSelectedSequenceId(id)
    setSequenceOptions(listExportableSequences())
    setExportable(getExportableSequence(id))
    setOpenSyncToken((token) => token + 1)
  }, [open])
  const handleSelectSequence = useCallback((id: string | null) => {
    setSelectedSequenceId(id)
    setExportable(getExportableSequence(id))
  }, [])

  const projectWidth = exportable.width
  const projectHeight = exportable.height
  const fps = exportable.fps
  const tracks = exportable.tracks
  const items = exportable.items
  const transitions = exportable.transitions
  const keyframes = exportable.keyframes
  const inPoint = exportable.inPoint
  const outPoint = exportable.outPoint
  const colorManaged = useProjectStore((s) => Boolean(s.currentProject?.metadata.colorManagement))
  const brokenMediaIds = useBrokenMediaIds()
  const enqueueJobs = useRenderQueueStore((s) => s.enqueueJobs)
  const enqueueNativeJob = useRenderQueueStore((s) => s.enqueueNativeJob)

  const [settings, setSettings] = useState<ExportSettings>({
    codec: getDefaultCodecForFormat('mp4'),
    quality: 'medium',
    resolution: { width: projectWidth, height: projectHeight },
    rateControl: 'auto',
    smartCopy: true,
  })

  const exportMode = 'video' as const
  const [videoContainer, setVideoContainer] = useState<ClientVideoContainer>('mp4')
  const [subtitleMode, setSubtitleMode] = useState<SubtitleExportMode>('burn')
  const [renderWholeProject, setRenderWholeProject] = useState(false)
  const [dynamicRange, setDynamicRange] = useState<ExportDynamicRange>('sdr')
  const [requestedDeliveryId, setSelectedDeliveryPresetId] = useState<DeliveryPresetId | null>(
    null,
  )
  const [alphaMode, setAlphaMode] = useState<ExportAlphaMode>('none')
  const wasOpenRef = useRef(false)
  const userModifiedRef = useRef(false)
  const appliedNativeSmartDefaultRef = useRef(false)

  const handleSettingsChange = useCallback(
    (next: ExportSettings | ((prev: ExportSettings) => ExportSettings)) => {
      userModifiedRef.current = true
      setSettings(next)
    },
    [],
  )
  const handleContainerChange = useCallback(
    (next: ClientVideoContainer | ((prev: ClientVideoContainer) => ClientVideoContainer)) => {
      userModifiedRef.current = true
      setVideoContainer(next)
    },
    [],
  )
  const handleDynamicRangeChange = useCallback((next: ExportDynamicRange) => {
    userModifiedRef.current = true
    if (next !== 'sdr') {
      setSelectedDeliveryPresetId(null)
      setAlphaMode('none')
    }
    setDynamicRange(next)
  }, [])

  const selectedDeliveryPreset = matchingDeliveryPreset(requestedDeliveryId, settings.codec, videoContainer)
  const selectedDeliveryPresetId = selectedDeliveryPreset?.id ?? null
  useEffect(() => {
    if (requestedDeliveryId && !selectedDeliveryPresetId) {
      setSelectedDeliveryPresetId(null)
      setAlphaMode('none')
    }
  }, [requestedDeliveryId, selectedDeliveryPresetId])
  const activeNativeCodec = selectedDeliveryPreset?.nativeCodec
  const alphaSupported = useMemo(
    () =>
      selectedDeliveryPreset !== null
        ? selectedDeliveryPreset.supportsAlpha
        : codecSupportsAlpha(
            videoContainer === 'webm' && settings.codec === 'vp9' ? 'webm_vp9_alpha' : undefined,
          ),
    [selectedDeliveryPreset, settings.codec, videoContainer],
  )

  const { capabilities: presetCapabilities, showWebLimits } = useNativePresetCapabilities()
  const hdrCapabilities = useHdrCapabilities()
  const rangeOptions = useMemo(
    () => dynamicRangeOptions(hdrCapabilities, presetCapabilities),
    [hdrCapabilities, presetCapabilities],
  )
  const hdr =
    exportMode === 'video' && dynamicRange !== 'sdr' && rangeOptions.includes(dynamicRange)
      ? dynamicRange
      : undefined

  const dominantVideoMediaId = useMemo(() => findDominantVideoMediaId(items), [items])
  const sourceMedia = useMediaMetadataById(dominantVideoMediaId)
  const sourceVideo = useMemo(
    () =>
      sourceMedia && sourceMedia.bitrate > 0
        ? {
            bitrate: sourceMedia.bitrate,
            fps: sourceMedia.fps,
            codec: sourceMedia.codec,
          }
        : undefined,
    [sourceMedia],
  )

  const hasInOutPoints = hasInOutRange(inPoint, outPoint)
  const hasTranscriptSubtitles = useMemo(() => detectTranscriptSubtitles(items), [items])
  const effectiveSubtitleMode = subtitleMode

  const exportRange = useMemo(
    () =>
      getExportRange({
        renderWholeProject,
        inPoint,
        outPoint,
        timelineDurationFrames: getTimelineDurationFrames(items),
      }),
    [items, inPoint, outPoint, renderWholeProject],
  )

  const resolvedVideoBitrate = useMemo(
    () =>
      resolveVideoBitrate({
        codec: settings.codec,
        quality: settings.quality,
        width: settings.resolution.width,
        height: settings.resolution.height,
        fps,
        rateControl: settings.rateControl,
        customBitrate: settings.videoBitrate,
        sourceVideo,
      }),
    [
      fps, settings.codec, settings.quality, settings.rateControl,
      settings.resolution.height, settings.resolution.width, settings.videoBitrate, sourceVideo,
    ],
  )

  const previewClientSettings = useMemo(() => {
    const mapped = mapToClientSettings({ ...settings, sourceVideo }, fps)
    mapped.container = videoContainer
    mapped.subtitleMode = effectiveSubtitleMode
    return mapped
  }, [effectiveSubtitleMode, fps, settings, sourceVideo, videoContainer])

  const smartCopyAssessment = useMemo<SmartCopyAssessment>(() => {
    const assessment = assessSmartCopyEligibility({
      settings: previewClientSettings,
      tracks,
      items,
      transitions,
      keyframes,
      fps,
      width: projectWidth,
      height: projectHeight,
      inPoint: renderWholeProject || !hasInOutPoints ? null : inPoint,
      outPoint: renderWholeProject || !hasInOutPoints ? null : outPoint,
      source: sourceMedia,
      colorManaged,
    })
    // An HDR export renders the timeline through the project's HDR view: copying the source cannot produce it.
    return hdr && assessment.eligible
      ? { ...assessment, eligible: false, reason: 'format-mismatch' }
      : assessment
  }, [
    colorManaged, fps, hdr, hasInOutPoints, inPoint, items, keyframes, outPoint,
    previewClientSettings, projectHeight, projectWidth, renderWholeProject, sourceMedia, tracks, transitions,
  ])

  const smartCopyWillRun = settings.smartCopy !== false && smartCopyAssessment.eligible
  const estimatedFileSizeBytes = useMemo(
    () =>
      smartCopyWillRun && sourceMedia
        ? sourceMedia.fileSize
        : estimateFileSize(previewClientSettings, framesToSeconds(exportRange.duration, fps)),
    [exportRange.duration, fps, previewClientSettings, smartCopyWillRun, sourceMedia],
  )

  const preflightComposition = useMemo<CompositionInputProps>(
    () => ({
      fps,
      durationInFrames: exportRange.duration,
      width: projectWidth,
      height: projectHeight,
      tracks: tracks.map((track) => ({
        ...track,
        items:
          track.items && track.items.length > 0
            ? track.items
            : items.filter((item) => item.trackId === track.id),
      })),
      transitions,
      keyframes,
    }),
    [exportRange.duration, fps, items, keyframes, projectHeight, projectWidth, tracks, transitions],
  )

  const resolutionOptions = useMemo(() => {
    const options = getResolutionOptions(projectWidth, projectHeight, t)
    const { width, height } = settings.resolution
    const current = `${width}x${height}`
    return options.some((option) => option.value === current)
      ? options
      : [...options, { value: current, label: `${width}x${height}` }]
  }, [projectWidth, projectHeight, settings.resolution, t])

  const presetContext = useMemo<PresetContext>(
    () => ({
      project: { width: projectWidth, height: projectHeight, fps },
      source: sourceMedia
        ? {
            width: sourceMedia.width,
            height: sourceMedia.height,
            fps: sourceMedia.fps,
            bitrate: sourceMedia.bitrate,
          }
        : undefined,
      capabilities: presetCapabilities,
    }),
    [fps, presetCapabilities, projectHeight, projectWidth, sourceMedia],
  )
  const presetChoices = useMemo<ExportPresetChoice[]>(
    () => buildExportPresetChoices(presetContext, presetCapabilities.nativeEncoder),
    [presetCapabilities.nativeEncoder, presetContext],
  )

  const activePresetId = useMemo(
    () =>
      selectedDeliveryPresetId ??
      findActivePresetId(videoContainer, settings, projectWidth, projectHeight, presetContext),
    [selectedDeliveryPresetId, videoContainer, settings, projectWidth, projectHeight, presetContext],
  )

  const master = useActiveMaster(activePresetId, presetContext, exportMode, {
    width: settings.resolution.width,
    height: settings.resolution.height,
    fps,
    codec: settings.codec,
    bitrate: resolvedVideoBitrate,
    bitDepth: 8,
  })
  const presetNumbers = hdr ? { ...master.numbers, bitDepth: 10 as const } : master.numbers

  // A preset whose codec or format cannot carry HDR switches the export back to SDR.
  const applyPreset = (choice: ExportPresetChoice) => {
    userModifiedRef.current = true
    if (isDeliveryPresetId(choice.id)) {
      const delivery = getDeliveryPreset(choice.id)
      if (!delivery) return
      setDynamicRange('sdr')
      setSelectedDeliveryPresetId(delivery.id)
      setAlphaMode(delivery.defaultAlphaMode)
      setVideoContainer(delivery.uiContainer)
      setSettings((prev) => ({
        ...prev,
        codec: delivery.uiCodec,
        quality: 'ultra',
        rateControl: 'variable',
        videoBitrate: undefined,
        smartCopy: false,
        noEditList: false,
        resolution: { width: projectWidth, height: projectHeight },
      }))
      return
    }
    setSelectedDeliveryPresetId(null)
    setAlphaMode('none')
    if (isPilotPresetId(choice.id)) {
      const resolved = resolvePilotPreset(choice.id, presetContext)
      if (!resolved) return
      if (!carriesHdr(resolved.settings.codec, resolved.container)) setDynamicRange('sdr')
      setVideoContainer(resolved.container)
      setSettings((prev) => ({ ...prev, ...resolved.settings }))
      return
    }
    const preset = EXPORT_PRESETS.find((candidate) => candidate.id === choice.id)
    if (!preset) return
    if (!carriesHdr(preset.codec, preset.container)) setDynamicRange('sdr')
    setVideoContainer(preset.container)
    setSettings((prev) => ({
      ...prev,
      codec: preset.codec,
      quality: preset.quality,
      rateControl: 'auto',
      videoBitrate: undefined,
      smartCopy: true,
      noEditList: false,
      resolution: scaledResolution(projectWidth, projectHeight, preset.scale),
    }))
  }

  useEffect(() => {
    setSettings((prev) => ({
      ...prev,
      resolution: { width: projectWidth, height: projectHeight },
    }))
  }, [projectWidth, projectHeight])

  const clientRender = useClientRender()

  const {
    progress,
    progressMessage,
    renderedFrames,
    totalFrames,
    status,
    error,
    startExport,
    cancelExport,
    downloadVideo,
    resetState,
    getSupportedCodecs,
  } = clientRender

  const [supportedVideoCodecs, setSupportedVideoCodecs] = useState<ClientCodec[] | null>(null)
  const [isCheckingVideoSupport, setIsCheckingVideoSupport] = useState(false)
  const [videoSupportError, setVideoSupportError] = useState<string | null>(null)
  const [preflight, setPreflight] = useState<ExportPreflightResult | null>(null)

  const {
    view,
    setView,
    elapsedSeconds,
    previewUrl,
    isVideoResult,
    preventClose,
    handleClose,
    resetView,
  } = useExportDialogView({ status, result: clientRender.result, resetState, onClose })

  const buildExtendedSettings = (): ExtendedExportSettings => ({
    ...settings,
    noEditList: shouldUseNoEditList({
      noEditList: settings.noEditList,
      exportMode,
      videoContainer,
      codec: settings.codec,
      deliveryPresetId: selectedDeliveryPresetId,
      hdr,
    }),
    sourceVideo,
    mode: exportMode,
    videoContainer,
    subtitleMode: effectiveSubtitleMode,
    renderWholeProject,
  })

  const effectiveAlphaMode: ExportAlphaMode = alphaSupported ? alphaMode : 'none'

  const deliveryJobOverrides = useMemo(
    () => ({
      ...(activeNativeCodec ? { deliveryCodec: activeNativeCodec } : {}),
      ...(effectiveAlphaMode !== 'none' ? { alphaMode: effectiveAlphaMode } : {}),
      ...(selectedDeliveryPreset ? { audioCodec: selectedDeliveryPreset.defaultAudioCodec } : {}),
      ...(hdr ? { hdr } : {}),
    }),
    [activeNativeCodec, effectiveAlphaMode, hdr, selectedDeliveryPreset],
  )

  const handleStartExport = async () => {
    setView('progress')
    const options = {
      ...master.startOptions,
      sequenceId: selectedSequenceId,
      ...deliveryJobOverrides,
    }
    if ((await startExport(buildExtendedSettings(), options)) === 'declined') {
      setView('settings')
    }
  }

  const revealQueue = () => {
    onClose()
    onOpenRenderQueue?.()
  }

  const enqueueAndReveal = async (
    build: (settings: ExtendedExportSettings) => Promise<RenderJob[]>,
  ) => {
    const extendedSettings = buildExtendedSettings()
    try {
      await settleTimelineSnapshot()
      const jobs = await build(extendedSettings)
      if (jobs.length === 0) return
      const existingQueueJobs = useRenderQueueStore.getState().jobs
      const nativeBridge = getNativeRenderQueueBridge()
      const workspace = typeof window !== 'undefined' ? window.editorHost?.workspace : undefined
      if (nativeBridge && workspace) {
        await workspace.ensureDir('exports')
        const statPaths = typeof window !== 'undefined' ? window.editorHost?.files?.statPaths : undefined
        const specs = await prepareNativeQueueSpecs(jobs, existingQueueJobs, workspace, statPaths)
        revealQueue()
        for (const spec of specs) {
          await enqueueNativeJob(spec)
        }
      } else {
        revealQueue()
        enqueueJobs(dedupeRenderJobsFileNames(jobs, existingQueueJobs))
      }
      toast.success(t('export.renderQueue.addedToast', { count: jobs.length }))
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('export.renderQueue.buildFailed'))
    }
  }

  const captureSelection = () => getExportableSequence(selectedSequenceId)

  const handleAddCurrentRange = () => {
    void enqueueAndReveal(async (extendedSettings) => {
      const seq = captureSelection()
      return [
        await buildRenderJob({
          settings: extendedSettings,
          ...getQueueRange(seq, renderWholeProject),
          sequence: seq,
          ...deliveryJobOverrides,
        }),
      ]
    })
  }

  const handleAddMarkerSegments = () => {
    void enqueueAndReveal(async (extendedSettings) => {
      const seq = captureSelection()
      const { start, end } = getSegmentWindow(seq, renderWholeProject)
      const ranges = rangesFromMarkers(seq.markers, start, end)
      if (ranges.length <= 1) {
        toast.info(t('export.renderQueue.noMarkers'))
        return []
      }
      return buildSegmentJobs(
        extendedSettings,
        ranges,
        (i) => t('export.renderQueue.partLabel', { n: i + 1 }),
        seq,
        deliveryJobOverrides,
      )
    })
  }

  const handleSplitChunks = (seconds: number) => {
    void enqueueAndReveal(async (extendedSettings) => {
      const seq = captureSelection()
      const { start, end } = getSegmentWindow(seq, renderWholeProject)
      const ranges = rangesFromFixedDuration(start, end, Math.max(1, Math.round(seconds * seq.fps)))
      if (ranges.length === 0) {
        toast.info(t('export.renderQueue.nothingToRender'))
        return []
      }
      return buildSegmentJobs(
        extendedSettings,
        ranges,
        (i) => t('export.renderQueue.partLabel', { n: i + 1 }),
        seq,
        deliveryJobOverrides,
      )
    })
  }

  useEffect(() => {
    if (open && openSyncToken !== syncedOpenTokenRef.current) {
      syncedOpenTokenRef.current = openSyncToken
      userModifiedRef.current = false
      appliedNativeSmartDefaultRef.current = presetCapabilities.nativeEncoder
      const initial = resolveSmartDefaultExport({
        sourceCodec: sourceMedia?.codec,
        items,
        presetContext,
        width: projectWidth,
        height: projectHeight,
      })
      resetView()
      setVideoContainer(initial.container)
      setSubtitleMode('burn')
      setRenderWholeProject(false)
      setDynamicRange('sdr')
      setSelectedDeliveryPresetId(null)
      setAlphaMode('none')
      setSettings(initial.settings)
      resetState()
      setPreflight(null)
    }

    if (!open && wasOpenRef.current) {
      resetView()
      resetState()
      setPreflight(null)
    }

    wasOpenRef.current = open
  }, [
    items, open, openSyncToken, presetCapabilities.nativeEncoder, presetContext, projectHeight,
    projectWidth, resetState, resetView, sourceMedia?.codec,
  ])

  useEffect(() => {
    if (
      !open ||
      userModifiedRef.current ||
      appliedNativeSmartDefaultRef.current ||
      !presetCapabilities.nativeEncoder
    ) {
      return
    }
    appliedNativeSmartDefaultRef.current = true
    const upgraded = resolveSmartDefaultExport({
      sourceCodec: sourceMedia?.codec,
      items,
      presetContext,
      width: projectWidth,
      height: projectHeight,
    })
    setVideoContainer(upgraded.container)
    setSettings(upgraded.settings)
  }, [items, open, presetCapabilities.nativeEncoder, presetContext, projectHeight, projectWidth, sourceMedia?.codec])

  useEffect(() => {
    if (!open || view !== 'settings' || exportMode !== 'video') return

    let cancelled = false
    setIsCheckingVideoSupport(true)
    setVideoSupportError(null)
    setSupportedVideoCodecs(null)

    void getSupportedCodecs({
      resolution: settings.resolution,
      bitrate: resolvedVideoBitrate,
    })
      .then((codecs) => {
        if (cancelled) return
        setSupportedVideoCodecs(codecs)
      })
      .catch((err) => {
        if (cancelled) return
        const message = err instanceof Error ? err.message : t('export.errors.verifyCodec')
        setVideoSupportError(message)
      })
      .finally(() => {
        if (!cancelled) {
          setIsCheckingVideoSupport(false)
        }
      })

    return () => {
      cancelled = true
    }
  }, [exportMode, getSupportedCodecs, open, resolvedVideoBitrate, settings.resolution, view, t])

  const videoContainerOptions = useMemo(() => {
    const options = getVideoContainerOptions(supportedVideoCodecs, t)
    return hdr ? onlyAvailable(options, HDR_CONTAINER) : options
  }, [hdr, supportedVideoCodecs, t])

  const codecOptions = useMemo(() => {
    const options = getVideoCodecOptions(supportedVideoCodecs, videoContainer)
    return hdr ? onlyAvailable(options, HDR_CODEC) : options
  }, [hdr, supportedVideoCodecs, videoContainer])

  const hasCapabilityData = supportedVideoCodecs !== null && !videoSupportError
  const hasWebCodecsData = hasCapabilityData && !master.isNative && selectedDeliveryPreset === null
  const hasSupportedVideoPath = videoContainerOptions.some((option) => option.supported)
  useEffect(() => {
    if (exportMode !== 'video' || !hasWebCodecsData) return

    const nextContainer = resolveSupportedContainer(videoContainerOptions, videoContainer)
    if (nextContainer === null) return

    setVideoContainer(nextContainer)
  }, [exportMode, hasWebCodecsData, videoContainer, videoContainerOptions])

  const fallbackCodec = resolveFallbackCodec(
    codecOptions,
    settings.codec,
    smartCopyWillRun || master.isNative || selectedDeliveryPreset !== null,
  )
  useEffect(() => {
    if (fallbackCodec === null) return

    setSettings((prev) => ({ ...prev, codec: fallbackCodec }))
  }, [fallbackCodec])

  // An HDR export always encodes HEVC Main 10 into MP4, whatever set the codec or the format.
  useEffect(() => {
    if (!hdr) return
    if (videoContainer !== HDR_CONTAINER) setVideoContainer(HDR_CONTAINER)
    if (settings.codec !== HDR_CODEC) setSettings((prev) => ({ ...prev, codec: HDR_CODEC }))
  }, [hdr, settings.codec, videoContainer])

  // Clear edit-list-free muxing whenever the user switches away from MP4 H.264 or picks a delivery/HDR path.
  useEffect(() => {
    if (
      settings.noEditList &&
      !shouldUseNoEditList({
        noEditList: settings.noEditList,
        exportMode,
        videoContainer,
        codec: settings.codec,
        deliveryPresetId: selectedDeliveryPresetId,
        hdr,
      })
    ) {
      setSettings((prev) => (prev.noEditList ? { ...prev, noEditList: false } : prev))
    }
  }, [exportMode, hdr, selectedDeliveryPresetId, settings.codec, settings.noEditList, videoContainer])

  useEffect(() => {
    if (!open || view !== 'settings') {
      setPreflight(null)
      return
    }

    if (exportMode === 'video' && supportedVideoCodecs === null && !videoSupportError) {
      setPreflight(null)
      return
    }

    let cancelled = false
    const settingsForPreflight: ExtendedExportSettings = {
      ...settings,
      sourceVideo,
      mode: exportMode,
      videoContainer,
      subtitleMode: effectiveSubtitleMode,
      renderWholeProject,
    }

    void assessExportPreflight({
      settings: settingsForPreflight,
      fps,
      composition: preflightComposition,
      items,
      durationFrames: exportRange.duration,
      exportRange: { fromFrame: exportRange.start, toFrame: exportRange.end },
      supportedVideoCodecs: supportedVideoCodecs ?? [],
      brokenMediaIds,
      compositions: getEffectiveCompositionsForExport(),
      smartCopyAssessment,
      ...(activeNativeCodec ? { deliveryCodec: activeNativeCodec } : {}),
    }).then((result) => {
      if (!cancelled) setPreflight(result)
    })

    return () => {
      cancelled = true
    }
  }, [
    activeNativeCodec, brokenMediaIds, effectiveSubtitleMode, exportMode, exportRange.duration,
    exportRange.end, exportRange.start, fps, hasTranscriptSubtitles, items, open, preflightComposition,
    renderWholeProject, settings, smartCopyAssessment, sourceVideo, supportedVideoCodecs,
    videoContainer, videoSupportError, view,
  ])

  const preflightBlocksExport = doesPreflightBlockExport(preflight)
  const exportActionsDisabled = areExportActionsDisabled({
    exportMode,
    smartCopyWillRun,
    nativeMaster: master.isNative || hdr !== undefined || selectedDeliveryPreset !== null,
    hasSupportedVideoPath,
    isCheckingVideoSupport,
    preflightBlocksExport,
  })

  const fileSize = clientRender.result?.fileSize

  return (
    <Dialog open={open} onOpenChange={handleClose} modal>
      <DialogContent
        className={`flex max-h-[calc(100dvh-2rem)] flex-col ${
          view === 'settings'
            ? 'overflow-hidden sm:max-w-[900px]'
            : view === 'complete' && isVideoResult
              ? 'overflow-y-auto sm:max-w-[640px]'
              : 'overflow-y-auto sm:max-w-[500px]'
        }`}
        hideCloseButton={preventClose}
        onPointerDownOutside={(e) => preventClose && e.preventDefault()}
        onEscapeKeyDown={(e) => preventClose && e.preventDefault()}
      >
        <ExportDialogHeading view={view} />

        {/* Settings View */}
        {view === 'settings' && (
          <ExportSettingsView
            sequencePicker={{
              options: sequenceOptions,
              selectedId: selectedSequenceId,
              onSelect: handleSelectSequence,
            }}
            rangeSummary={{
              range: exportRange,
              fps,
              hasInOutPoints,
              renderWholeProject,
              onRenderWholeProjectChange: setRenderWholeProject,
            }}
            preflight={preflight}
            video={{
              presets: {
                presets: presetChoices,
                activePresetId,
                onApplyPreset: applyPreset,
                numbers: presetNumbers,
                limitNote: showWebLimits ? t('export.settings.webLimits') : undefined,
              },
              dynamicRange: {
                options: rangeOptions,
                value: hdr ?? 'sdr',
                onChange: handleDynamicRangeChange,
              },
              alpha: {
                supported: alphaSupported,
                value: effectiveAlphaMode,
                onChange: setAlphaMode,
              },
              alerts: {
                isCheckingSupport: isCheckingVideoSupport,
                supportError: videoSupportError,
                hasSupportedPath: hasSupportedVideoPath,
                width: settings.resolution.width,
                height: settings.resolution.height,
              },
              format: {
                settings,
                setSettings: handleSettingsChange,
                container: videoContainer,
                setContainer: handleContainerChange,
                containerOptions: videoContainerOptions,
                codecOptions,
                resolutionOptions,
                projectWidth,
                projectHeight,
              },
              rateControl: {
                settings,
                setSettings: handleSettingsChange,
                resolvedVideoBitrate,
                sourceVideo,
              },
              smartCopy: {
                settings,
                setSettings: handleSettingsChange,
                assessment: smartCopyAssessment,
                willRun: smartCopyWillRun,
                resolvedVideoBitrate,
                estimatedFileSizeBytes,
                sourceVideo,
              },
              subtitles: {
                mode: effectiveSubtitleMode,
                onModeChange: setSubtitleMode,
                modeOptions: SUBTITLE_EXPORT_MODES,
                hasTranscriptSubtitles,
              },
            }}
            footer={{
              mode: exportMode,
              actionsDisabled: exportActionsDisabled,
              queueAvailable: true,
              onClose: handleClose,
              onExport: handleStartExport,
              onAddCurrentRange: handleAddCurrentRange,
              onAddMarkerSegments: handleAddMarkerSegments,
              onSplitChunks: handleSplitChunks,
            }}
          />
        )}

        {/* Progress View */}
        {view === 'progress' && (
          <ExportProgressView
            progress={progress}
            progressMessage={progressMessage}
            renderedFrames={renderedFrames}
            totalFrames={totalFrames}
            status={status}
            elapsedSeconds={elapsedSeconds}
            onCancel={cancelExport}
          />
        )}

        {/* Complete View */}
        {view === 'complete' && (
          <ExportCompleteView
            mode={exportMode}
            previewUrl={previewUrl}
            isVideoResult={isVideoResult}
            fileSize={fileSize}
            savedTo={clientRender.savedTo}
            savedPath={clientRender.savedPath}
            elapsedSeconds={elapsedSeconds}
            onClose={handleClose}
            onDownload={downloadVideo}
          />
        )}

        {/* Error View */}
        {view === 'error' && (
          <ExportNoticeView variant="error" message={error} onClose={handleClose} />
        )}

        {/* Cancelled View */}
        {view === 'cancelled' && (
          <ExportNoticeView variant="cancelled" message={null} onClose={handleClose} />
        )}
      </DialogContent>
    </Dialog>
  )
}
