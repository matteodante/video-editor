import {
  Fragment,
  memo,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { useTranslation } from 'react-i18next'
import {
  Captions,
  CircleCheck,
  ChevronDown,
  ChevronUp,
  Copy,
  Loader2,
  RotateCcw,
  Scissors,
  Search,
  Trash2,
  Undo2,
  X,
} from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  TranscribeDialog,
  type TranscribeDialogValues,
} from '@/features/timeline/deps/transcribe-dialog'
import { cn } from '@/shared/ui/cn'
import { createLogger } from '@/shared/logging/logger'
import { joinTranscriptWords, needsTranscriptWordSeparator } from '@/shared/utils/transcript-text'
import { useSelectionStore } from '@/shared/state/selection'
import { usePlaybackStore } from '@/shared/state/playback'
import { useClipboardStore } from '@/shared/state/clipboard'
import { useEditorStore } from '@/shared/state/editor'
import type { MediaTranscript } from '@/types/storage'
import { useItemsStore } from '../../stores/items-store'
import { useTimelineSettingsStore } from '../../stores/timeline-settings-store'
import {
  cutSourceRanges,
  planSourceRangeCut,
  sourceRangeCutRefusalMessage,
  type SourceRangeCutRefusal,
  type SourceRangeCutResult,
} from '../../stores/actions/item-edit-actions'
import {
  clipRangesToItems,
  countIgnoredSpans,
  totalIgnoredSeconds,
  useTranscriptIgnoreStore,
} from '../../stores/transcript-ignore-store'
import { buildTranscriptClipboardItems } from '../../utils/transcript-clipboard'
import { registerTranscriptCopyHandler } from '../../utils/transcript-copy-bridge'
import {
  cancelMediaTranscriptionJob,
  mediaTranscriptionService,
  runMediaTranscriptionJob,
} from '../../deps/media-transcription-service'
import {
  buildRemovalRangesByMediaId,
  buildTranscriptTokens,
  collectTranscriptPauses,
  findActiveTokenIndex,
  getSelectedTokenSlice,
  isTranscriptableItem,
  type TranscriptToken,
} from '../../utils/transcript-edit-model'
import type { SourceRange } from '../../utils/source-range-intervals'
import { isSpanIgnored } from '../../utils/source-range-intervals'
import { findTranscriptWordMatches } from '../../utils/transcript-fuzzy'

const logger = createLogger('TranscriptEditorPanel')

type MediaStatus = 'loading' | 'ready' | 'needs' | 'error' | 'transcribing'
type TranscriptScope = 'selection' | 'project'

const PARAGRAPH_GAP_SECONDS = 0.6
const DEFAULT_PAUSE_SECONDS = '0.5'
const PAUSE_PREVIEW_DEBOUNCE_MS = 250

type PausePreview =
  | { status: 'idle' }
  | { status: 'computing' }
  | {
      status: 'ready'
      ranges: Record<string, SourceRange[]>
      count: number
      seconds: number
      refusals: SourceRangeCutRefusal[]
    }
  | { status: 'error'; message: string }

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
const SEGMENT_SOFT_MAX_WORDS = 28
const SEGMENT_HARD_MAX_WORDS = 40

function formatTimecode(totalSeconds: number): string {
  const whole = Math.max(0, Math.floor(totalSeconds))
  const hours = Math.floor(whole / 3600)
  const minutes = Math.floor((whole % 3600) / 60)
  const seconds = whole % 60
  const mm = hours > 0 ? String(minutes).padStart(2, '0') : String(minutes)
  const ss = String(seconds).padStart(2, '0')
  return hours > 0 ? `${hours}:${mm}:${ss}` : `${mm}:${ss}`
}

interface MediaEntry {
  status: MediaStatus
  transcript?: MediaTranscript
  errorMessage?: string
}

function hasWordTimings(
  transcript: MediaTranscript | null | undefined,
): transcript is MediaTranscript {
  return !!transcript && transcript.segments.some((segment) => (segment.words?.length ?? 0) > 0)
}

interface TranscriptSegment {
  key: string
  startFrame: number
  startSeconds: number
  firstIndex: number
  lastIndex: number
  indices: number[]
  isClipStart: boolean
}

const SENTENCE_END = /[.?!…。！？؟۔]["')\]»”’」』）】》〉]*$/

function buildSegments(
  tokens: readonly TranscriptToken[],
  timelineFps: number,
): TranscriptSegment[] {
  const segments: TranscriptSegment[] = []
  let current: TranscriptSegment | null = null
  let wordCount = 0

  tokens.forEach((token, index) => {
    const prev = index > 0 ? tokens[index - 1] : undefined
    const clipChange = !!prev && prev.itemId !== token.itemId
    const pause = !!prev && token.sourceStart - prev.sourceEnd >= PARAGRAPH_GAP_SECONDS
    const sentenceWrap =
      !!prev && wordCount >= SEGMENT_SOFT_MAX_WORDS && SENTENCE_END.test(prev.text)
    const overflow = wordCount >= SEGMENT_HARD_MAX_WORDS

    if (!current || clipChange || pause || sentenceWrap || overflow) {
      current = {
        key: token.key,
        startFrame: token.startFrame,
        startSeconds: token.startFrame / timelineFps,
        firstIndex: index,
        lastIndex: index,
        indices: [index],
        isClipStart: clipChange,
      }
      segments.push(current)
      wordCount = 1
    } else {
      current.indices.push(index)
      current.lastIndex = index
      wordCount += 1
    }
  })

  return segments
}

/** The segment's token indices split where the sentence changes. */
function sentenceRuns(segment: TranscriptSegment, tokens: readonly TranscriptToken[]): number[][] {
  const runs: number[][] = []
  for (const index of segment.indices) {
    const token = tokens[index]
    if (!token) continue
    const run = runs[runs.length - 1]
    if (run && tokens[run[0]!]?.sentenceIndex === token.sentenceIndex) run.push(index)
    else runs.push([index])
  }
  return runs
}

interface TranscriptSegmentRowProps {
  segment: TranscriptSegment
  tokens: readonly TranscriptToken[]
  activeIndex: number
  selectedKeys: ReadonlySet<string>
  matchKeys: ReadonlySet<string>
  ignoredKeys: ReadonlySet<string>
  matchesApproximate: boolean
  onSeek: (frame: number) => void
  onPointerDown: (index: number, event: ReactPointerEvent) => void
}

const TranscriptSegmentRow = memo(function TranscriptSegmentRow({
  segment,
  tokens,
  activeIndex,
  selectedKeys,
  matchKeys,
  ignoredKeys,
  matchesApproximate,
  onSeek,
  onPointerDown,
}: TranscriptSegmentRowProps) {
  const { t } = useTranslation()
  return (
    <Fragment>
      {segment.isClipStart && (
        <div className="flex items-center gap-2 pt-4 pb-1 first:pt-0" aria-hidden>
          <span className="h-px flex-1 bg-border" />
          <span className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
            {t('transcript.boundaryClip', { defaultValue: 'New clip' })}
          </span>
          <span className="h-px flex-1 bg-border" />
        </div>
      )}
      <div className="group grid grid-cols-[3rem_minmax(0,1fr)] gap-x-3 py-1.5">
        <button
          type="button"
          onPointerDown={(event) => event.stopPropagation()}
          onClick={() => onSeek(segment.startFrame)}
          aria-label={t('transcript.jumpTo', {
            defaultValue: 'Jump to {{time}}',
            time: formatTimecode(segment.startSeconds),
          })}
          className="mt-px h-fit select-none rounded text-right font-mono text-[11px] tabular-nums leading-7 text-muted-foreground/70 transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-primary"
        >
          {formatTimecode(segment.startSeconds)}
        </button>
        <p dir="auto" className="min-w-0 break-words text-[13px] leading-7">
          {sentenceRuns(segment, tokens).map((run) => {
            const first = tokens[run[0]!]!
            const last = tokens[run[run.length - 1]!]!
            return (
              <span
                key={first.key}
                dir="auto"
                data-testid="transcript-sentence"
                data-sentence-index={first.sentenceIndex}
                data-start={first.sourceStart}
                data-end={last.sourceEnd}
              >
                {run.map((index) => {
                  const token = tokens[index]!
                  const nextToken = index < segment.lastIndex ? tokens[index + 1] : undefined
                  const isActive = index === activeIndex
                  const isSelected = selectedKeys.has(token.key)
                  const isMatch = matchKeys.has(token.key)
                  const isIgnored = ignoredKeys.has(token.key)
                  return (
                    <span
                      key={token.key}
                      data-testid="transcript-word"
                      data-token-key={token.key}
                      data-token-index={index}
                      data-item-id={token.itemId}
                      data-sentence-index={token.sentenceIndex}
                      data-start={token.sourceStart}
                      data-end={token.sourceEnd}
                      onPointerDown={(event) => onPointerDown(index, event)}
                      className={cn(
                        'cursor-text rounded px-0.5',
                        isSelected
                          ? 'bg-primary text-primary-foreground'
                          : isActive
                            ? 'bg-yellow-300 text-neutral-900 shadow-sm'
                            : isMatch
                              ? matchesApproximate
                                ? 'text-foreground ring-1 ring-inset ring-amber-500/40'
                                : 'text-foreground ring-1 ring-inset ring-amber-500/70'
                              : 'text-foreground/85 hover:bg-secondary/60 hover:text-foreground',
                        isIgnored && 'line-through decoration-from-font opacity-45',
                      )}
                    >
                      {token.text}
                      {nextToken && needsTranscriptWordSeparator(token.text, nextToken.text) ? ' ' : ''}
                    </span>
                  )
                })}
              </span>
            )
          })}
        </p>
      </div>
    </Fragment>
  )
})

export interface TranscriptEditorPanelProps {
  active: boolean
}

/**
 * Selectors for scripts, times in source seconds: `transcript-word` and `transcript-sentence` carry `data-start`,
 * `data-end` and `data-sentence-index` (a sentence split by a paragraph break has one wrapper per part). To delete
 * sentences i and i+1: `pointerdown` on the first `transcript-word` of i, `pointerup` on `window`, `pointerdown`
 * with `shiftKey` on the last word of i+1, `pointerup`; then click `transcript-mark-delete` and
 * `transcript-delete-marked` (or `transcript-cut` to cut and copy at once). Pauses: `transcript-pause-threshold`,
 * `transcript-pause-preview` (`data-status`, `data-count`, `data-seconds`), `transcript-pause-apply`. Scope:
 * `transcript-scope-selection`, `transcript-scope-project`.
 */
export function TranscriptEditorPanel({ active }: TranscriptEditorPanelProps) {
  const { t } = useTranslation()
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const itemById = useItemsStore((s) => s.itemById)
  const allItems = useItemsStore((s) => s.items)
  const timelineFps = useTimelineSettingsStore((s) => s.fps)
  const currentFrame = usePlaybackStore((s) => (active ? s.currentFrame : 0))
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const ignoreRanges = useTranscriptIgnoreStore((s) => s.ranges)
  const setTranscriptShortcutScope = useEditorStore((s) => s.setTranscriptEditorShortcutScopeActive)

  const [scope, setScope] = useState<TranscriptScope>('selection')
  const [mediaState, setMediaState] = useState<Record<string, MediaEntry>>({})
  const [anchorIndex, setAnchorIndex] = useState(-1)
  const [focusIndex, setFocusIndex] = useState(-1)
  const [query, setQuery] = useState('')
  const [transcribeDialogOpen, setTranscribeDialogOpen] = useState(false)
  const [matchCursor, setMatchCursor] = useState(-1)
  const [refreshNonce, setRefreshNonce] = useState(0)
  const [isCutting, setIsCutting] = useState(false)
  const [pauseInput, setPauseInput] = useState(DEFAULT_PAUSE_SECONDS)
  const [pausePreview, setPausePreview] = useState<PausePreview>({ status: 'idle' })

  const [pointerWithin, setPointerWithin] = useState(false)
  const [focusWithin, setFocusWithin] = useState(false)

  const isSelectingRef = useRef(false)
  const scrollRef = useRef<HTMLDivElement>(null)
  const rootRef = useRef<HTMLDivElement>(null)
  const requestedRef = useRef<Set<string>>(new Set())
  const mountedRef = useRef(true)
  const anchorIndexRef = useRef(anchorIndex)
  anchorIndexRef.current = anchorIndex

  useEffect(() => {
    setTranscriptShortcutScope(active && (pointerWithin || focusWithin))
  }, [active, pointerWithin, focusWithin, setTranscriptShortcutScope])

  useEffect(() => () => setTranscriptShortcutScope(false), [setTranscriptShortcutScope])

  const transcriptableItems = useMemo(() => {
    if (scope === 'project') {
      return allItems.filter(isTranscriptableItem).toSorted((a, b) => a.from - b.from)
    }
    return selectedItemIds.map((id) => itemById[id]).filter(isTranscriptableItem)
  }, [scope, allItems, selectedItemIds, itemById])

  const uniqueMediaIds = useMemo(
    () => Array.from(new Set(transcriptableItems.map((item) => item.mediaId))).sort(),
    [transcriptableItems],
  )

  const transcriptsByMediaId = useMemo(() => {
    const map: Record<string, MediaTranscript | undefined> = {}
    for (const id of uniqueMediaIds) map[id] = mediaState[id]?.transcript
    return map
  }, [uniqueMediaIds, mediaState])

  const tokens = useMemo(
    () => buildTranscriptTokens(transcriptableItems, transcriptsByMediaId, timelineFps),
    [transcriptableItems, transcriptsByMediaId, timelineFps],
  )

  const activeIndex = useMemo(
    () => findActiveTokenIndex(tokens, currentFrame),
    [tokens, currentFrame],
  )

  const segments = useMemo(() => buildSegments(tokens, timelineFps), [tokens, timelineFps])

  const sourceCoverage = useMemo(() => {
    if (scope !== 'selection' || uniqueMediaIds.length !== 1 || tokens.length === 0) return null
    return tokens.reduce(
      (coverage, token) => ({
        start: Math.min(coverage.start, token.sourceStart),
        end: Math.max(coverage.end, token.sourceEnd),
      }),
      { start: Number.POSITIVE_INFINITY, end: 0 },
    )
  }, [scope, uniqueMediaIds, tokens])

  const selectedSlice = useMemo(
    () => getSelectedTokenSlice(tokens, anchorIndex, focusIndex),
    [tokens, anchorIndex, focusIndex],
  )
  const selectedKeys = useMemo(
    () => new Set(selectedSlice.map((token) => token.key)),
    [selectedSlice],
  )

  const ignoredKeys = useMemo(() => {
    const keys = new Set<string>()
    for (const token of tokens) {
      if (isSpanIgnored(token.sourceStart, token.sourceEnd, ignoreRanges[token.mediaId])) {
        keys.add(token.key)
      }
    }
    return keys
  }, [tokens, ignoreRanges])

  const scopedIgnoreRanges = useMemo(
    () => clipRangesToItems(ignoreRanges, transcriptableItems, timelineFps),
    [ignoreRanges, transcriptableItems, timelineFps],
  )
  const ignoredSpanCount = useMemo(() => countIgnoredSpans(scopedIgnoreRanges), [scopedIgnoreRanges])
  const ignoredSeconds = useMemo(() => totalIgnoredSeconds(scopedIgnoreRanges), [scopedIgnoreRanges])

  const hasQuery = query.trim().length > 0
  const searchResult = useMemo(
    () =>
      findTranscriptWordMatches(
        tokens.map((token) => token.text),
        query,
      ),
    [tokens, query],
  )
  const matchSpans = searchResult.spans
  const matchesApproximate = searchResult.approximate

  const matchKeys = useMemo(() => {
    const keys = new Set<string>()
    for (const span of matchSpans) {
      for (let index = span.start; index <= span.end; index++) {
        const key = tokens[index]?.key
        if (key) keys.add(key)
      }
    }
    return keys
  }, [matchSpans, tokens])

  useEffect(() => {
    setAnchorIndex(-1)
    setFocusIndex(-1)
    setMatchCursor(0)
  }, [uniqueMediaIds, scope])

  useEffect(() => {
    setAnchorIndex((prev) => (prev >= tokens.length ? -1 : prev))
    setFocusIndex((prev) => (prev >= tokens.length ? -1 : prev))
  }, [tokens])

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])

  useEffect(() => {
    return mediaTranscriptionService.onTranscriptChanged((mediaId) => {
      const wasRequested = requestedRef.current.delete(mediaId)
      let hadState = false
      setMediaState((prev) => {
        if (!(mediaId in prev)) return prev
        hadState = true
        const next = { ...prev }
        delete next[mediaId]
        return next
      })
      if (wasRequested || hadState) {
        setRefreshNonce((nonce) => nonce + 1)
      }
    })
  }, [])

  useEffect(() => {
    if (!active) return
    const missing = uniqueMediaIds.filter((id) => !requestedRef.current.has(id))
    if (missing.length === 0) return

    for (const id of missing) requestedRef.current.add(id)
    setMediaState((prev) => {
      const next = { ...prev }
      for (const id of missing) next[id] = { status: 'loading' }
      return next
    })

    void Promise.all(
      missing.map(async (mediaId) => {
        try {
          const transcript = await mediaTranscriptionService.getTranscript(mediaId)
          if (!mountedRef.current) return
          if (transcript) {
            mediaTranscriptionService.syncExistingTranscriptCaptions(mediaId, transcript)
          }
          setMediaState((prev) => ({
            ...prev,
            [mediaId]: hasWordTimings(transcript)
              ? { status: 'ready', transcript }
              : { status: 'needs' },
          }))
        } catch (error) {
          if (!mountedRef.current) return
          logger.warn('Failed to load transcript', { mediaId, error })
          const errorMessage =
            error instanceof Error && error.message.trim().length > 0
              ? error.message
              : t('transcript.toastTranscribeFailed')
          setMediaState((prev) => ({
            ...prev,
            [mediaId]: { status: 'error', errorMessage },
          }))
        }
      }),
    )
  }, [active, uniqueMediaIds, refreshNonce, t])

  useEffect(() => {
    if (!active || !isPlaying || activeIndex < 0) return
    const key = tokens[activeIndex]?.key
    if (!key) return
    const el = scrollRef.current?.querySelector<HTMLElement>(
      `[data-token-key="${CSS.escape(key)}"]`,
    )
    el?.scrollIntoView({ block: 'nearest' })
  }, [active, isPlaying, activeIndex, tokens])

  useEffect(() => {
    const stop = () => {
      isSelectingRef.current = false
    }
    window.addEventListener('pointerup', stop)
    return () => window.removeEventListener('pointerup', stop)
  }, [])

  const seekToToken = useCallback((frame: number) => {
    usePlaybackStore.getState().setCurrentFrame(frame)
  }, [])

  const handlePointerDown = useCallback(
    (index: number, event: ReactPointerEvent) => {
      const token = tokens[index]
      if (!token) return
      if (event.shiftKey && anchorIndexRef.current >= 0) {
        setFocusIndex(index)
      } else {
        isSelectingRef.current = true
        setAnchorIndex(index)
        setFocusIndex(index)
      }
      rootRef.current?.focus({ preventScroll: true })
      // A scripted pointer event has no active pointer to capture.
      if (event.isTrusted) scrollRef.current?.setPointerCapture?.(event.pointerId)
      seekToToken(token.startFrame)
    },
    [tokens, seekToToken],
  )

  const handlePointerMove = useCallback((event: ReactPointerEvent) => {
    if (!isSelectingRef.current) return
    const el = document
      .elementFromPoint(event.clientX, event.clientY)
      ?.closest<HTMLElement>('[data-token-index]')
    if (!el) return
    const index = Number(el.dataset.tokenIndex)
    if (Number.isInteger(index)) setFocusIndex(index)
  }, [])

  const handleIgnoreToggle = useCallback(() => {
    if (selectedSlice.length === 0) return
    const ranges = buildRemovalRangesByMediaId(selectedSlice)
    const allIgnored = selectedSlice.every((token) => ignoredKeys.has(token.key))
    if (allIgnored) {
      useTranscriptIgnoreStore.getState().restore(ranges)
    } else {
      useTranscriptIgnoreStore.getState().ignore(ranges)
    }
  }, [selectedSlice, ignoredKeys])

  /** Reports a finished cut and, in selection scope, selects what is left of the cut clips. */
  const finishCut = useCallback(
    (
      result: SourceRangeCutResult,
      mediaIds: ReadonlySet<string>,
      successMessage: string,
    ): boolean => {
      if (result.refusals.length > 0) {
        toast.error(sourceRangeCutRefusalMessage(result.refusals))
        return false
      }
      if (result.cutClipCount > 0 && scope === 'selection') {
        const { itemById: live } = useItemsStore.getState()
        const kept = useSelectionStore.getState().selectedItemIds.filter((id) => live[id])
        const pieces = result.newItemIds.filter((id) => {
          const item = live[id]
          return isTranscriptableItem(item) && mediaIds.has(item.mediaId)
        })
        const survivors = Array.from(new Set([...kept, ...pieces]))
        if (survivors.length > 0) useSelectionStore.getState().selectItems(survivors)
      }
      if (result.error) {
        logger.warn('Transcript cut stopped', result.error)
        toast.error(t('textCut.failed', { count: result.cutClipCount, message: result.error }))
        return result.cutClipCount > 0
      }
      if (result.cutClipCount === 0) {
        toast.info(t('transcript.toastNothingRemoved'))
        return false
      }
      toast.success(successMessage)
      return true
    },
    [scope, t],
  )

  const runCut = useCallback(
    async (
      itemIds: readonly string[],
      rangesByMediaId: Record<string, SourceRange[]>,
      label: 'REMOVE_TRANSCRIPT_SELECTION' | 'REMOVE_TRANSCRIPT_PAUSES',
    ): Promise<SourceRangeCutResult | null> => {
      setIsCutting(true)
      try {
        return await cutSourceRanges(itemIds, rangesByMediaId, label)
      } catch (error) {
        logger.warn('Transcript cut failed', error)
        toast.error(t('transcript.toastRemoveFailed'))
        return null
      } finally {
        if (mountedRef.current) setIsCutting(false)
      }
    },
    [t],
  )

  const handleCopyWords = useCallback(
    async (cut: boolean) => {
      if (selectedSlice.length === 0 || isCutting) return
      const clones = buildTranscriptClipboardItems(selectedSlice, itemById, timelineFps)
      if (clones.length === 0) return
      const text = joinTranscriptWords(selectedSlice.map((token) => token.text))
      const count = selectedSlice.length
      const copy = (copyType: 'cut' | 'copy') => {
        const currentFrame = usePlaybackStore.getState().currentFrame
        useClipboardStore.getState().copyItems(clones, currentFrame, copyType)
        void navigator.clipboard?.writeText(text).catch(() => {})
      }

      if (!cut) {
        copy('copy')
        toast.success(
          t('transcript.toastCopied', { defaultValue: 'Copied {{count}} words', count }),
        )
        return
      }

      const rangesByMediaId = buildRemovalRangesByMediaId(selectedSlice)
      const itemIds = Array.from(new Set(selectedSlice.map((token) => token.itemId)))
      const result = await runCut(itemIds, rangesByMediaId, 'REMOVE_TRANSCRIPT_SELECTION')
      if (!result) return
      const cutDone = finishCut(
        result,
        new Set(Object.keys(rangesByMediaId)),
        t('transcript.toastCut', { defaultValue: 'Cut {{count}} words', count }),
      )
      if (!cutDone) return
      copy('cut')
      setAnchorIndex(-1)
      setFocusIndex(-1)
    },
    [selectedSlice, isCutting, itemById, timelineFps, t, runCut, finishCut],
  )

  const handleCopyWordsRef = useRef(handleCopyWords)
  handleCopyWordsRef.current = handleCopyWords
  const copyActiveRef = useRef(false)
  copyActiveRef.current = active && selectedSlice.length > 0
  useEffect(() => {
    return registerTranscriptCopyHandler({
      isActive: () => copyActiveRef.current,
      copy: (cut) => void handleCopyWordsRef.current(cut),
    })
  }, [])

  const selectionAllIgnored =
    selectedSlice.length > 0 && selectedSlice.every((token) => ignoredKeys.has(token.key))

  const handleApply = useCallback(async () => {
    if (Object.keys(scopedIgnoreRanges).length === 0 || isCutting) return
    const targetItemIds = transcriptableItems.map((item) => item.id)
    setIsCutting(true)
    let result: SourceRangeCutResult | null = null
    try {
      result = await useTranscriptIgnoreStore.getState().commit(targetItemIds)
    } catch (error) {
      logger.warn('Transcript apply failed', error)
      toast.error(t('transcript.toastRemoveFailed'))
      return
    } finally {
      if (mountedRef.current) setIsCutting(false)
    }
    if (!result) {
      toast.info(t('transcript.toastNothingRemoved'))
      return
    }
    const cutDone = finishCut(
      result,
      new Set(Object.keys(scopedIgnoreRanges)),
      t('transcript.toastRemoved', { count: result.removedRangeCount }),
    )
    if (cutDone || result.refusals.length === 0) {
      setAnchorIndex(-1)
      setFocusIndex(-1)
    }
  }, [scopedIgnoreRanges, transcriptableItems, isCutting, t, finishCut])

  const handleRestoreAll = useCallback(() => {
    if (scope === 'project') {
      useTranscriptIgnoreStore.getState().clear()
    } else if (Object.keys(scopedIgnoreRanges).length > 0) {
      useTranscriptIgnoreStore.getState().restore(scopedIgnoreRanges)
    }
  }, [scope, scopedIgnoreRanges])

  const pauseSeconds = Number(pauseInput)
  const pauseValid = pauseInput.trim() !== '' && Number.isFinite(pauseSeconds) && pauseSeconds > 0
  const pauseItems = useMemo(
    () => transcriptableItems.filter((item) => mediaState[item.mediaId]?.status === 'ready'),
    [transcriptableItems, mediaState],
  )

  useEffect(() => {
    if (!active || !pauseValid || pauseItems.length === 0) {
      setPausePreview({ status: 'idle' })
      return
    }
    let stale = false
    setPausePreview({ status: 'computing' })
    const timer = window.setTimeout(() => {
      collectTranscriptPauses(pauseItems, transcriptsByMediaId, pauseSeconds, timelineFps)
        .then((ranges) => {
          if (stale) return
          const plan = planSourceRangeCut(
            pauseItems.map((item) => item.id),
            ranges,
          )
          setPausePreview({
            status: 'ready',
            ranges,
            count: plan.rangeCount,
            seconds: plan.seconds,
            refusals: plan.refusals,
          })
        })
        .catch((error: unknown) => {
          if (!stale) setPausePreview({ status: 'error', message: errorText(error) })
        })
    }, PAUSE_PREVIEW_DEBOUNCE_MS)
    return () => {
      stale = true
      window.clearTimeout(timer)
    }
  }, [active, pauseValid, pauseSeconds, pauseItems, transcriptsByMediaId, timelineFps])

  const canRemovePauses =
    !isCutting &&
    pausePreview.status === 'ready' &&
    pausePreview.count > 0 &&
    pausePreview.refusals.length === 0

  const handleRemovePauses = useCallback(async () => {
    if (!canRemovePauses || pausePreview.status !== 'ready') return
    const result = await runCut(
      pauseItems.map((item) => item.id),
      pausePreview.ranges,
      'REMOVE_TRANSCRIPT_PAUSES',
    )
    if (!result) return
    finishCut(
      result,
      new Set(Object.keys(pausePreview.ranges)),
      t('transcriptPauses.toastRemoved', { count: result.removedRangeCount }),
    )
  }, [canRemovePauses, pausePreview, pauseItems, runCut, finishCut, t])

  const pauseStatusText = (() => {
    if (pauseItems.length === 0) return t('transcriptPauses.needsTranscript')
    if (!pauseValid) return t('transcriptPauses.invalid')
    switch (pausePreview.status) {
      case 'idle':
      case 'computing':
        return t('transcriptPauses.computing')
      case 'error':
        return t('transcriptPauses.failed', { message: pausePreview.message })
      case 'ready':
        if (pausePreview.count === 0) return t('transcriptPauses.none')
        if (pausePreview.refusals.length > 0) return sourceRangeCutRefusalMessage(pausePreview.refusals)
        return t('transcriptPauses.preview', {
          count: pausePreview.count,
          seconds: pausePreview.seconds.toFixed(1),
        })
    }
  })()

  const goToMatch = useCallback(
    (target: number) => {
      if (matchSpans.length === 0) return
      const cursor = ((target % matchSpans.length) + matchSpans.length) % matchSpans.length
      const span = matchSpans[cursor]
      if (!span) return
      const token = tokens[span.start]
      if (!token) return
      setAnchorIndex(span.start)
      setFocusIndex(span.end)
      seekToToken(token.startFrame)
      const el = scrollRef.current?.querySelector<HTMLElement>(
        `[data-token-key="${CSS.escape(token.key)}"]`,
      )
      el?.scrollIntoView({ block: 'center' })
      setMatchCursor(cursor)
    },
    [matchSpans, tokens, seekToToken],
  )

  const handleKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      const target = event.target as HTMLElement
      if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) {
        return
      }

      if (event.key === 'Delete' || event.key === 'Backspace') {
        event.preventDefault()
        event.stopPropagation()
        if (selectedKeys.size > 0) handleIgnoreToggle()
      } else if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
        if (ignoredSpanCount === 0) return
        event.preventDefault()
        event.stopPropagation()
        void handleApply()
      } else if (event.key === 'Escape') {
        setAnchorIndex(-1)
        setFocusIndex(-1)
      }
    },
    [selectedKeys.size, handleIgnoreToggle, ignoredSpanCount, handleApply],
  )

  const needsTranscription = uniqueMediaIds.filter(
    (id) => mediaState[id]?.status === 'needs' || mediaState[id]?.status === 'error',
  )
  const isBusy = uniqueMediaIds.some((id) => {
    const status = mediaState[id]?.status
    return status === 'loading' || status === 'transcribing'
  })

  const handleTranscribe = useCallback((values: TranscribeDialogValues) => {
    const targets = uniqueMediaIds.filter((id) => {
      const status = mediaState[id]?.status
      return status === 'needs' || status === 'error'
    })
    if (targets.length === 0) return

    setTranscribeDialogOpen(false)

    for (const id of targets) requestedRef.current.add(id)
    setMediaState((prev) => {
      const next = { ...prev }
      for (const id of targets) next[id] = { status: 'transcribing' }
      return next
    })

    void Promise.all(
      targets.map(async (mediaId) => {
        try {
          const result = await runMediaTranscriptionJob(mediaId, values)
          if (!mountedRef.current) return
          if (result.status === 'cancelled') {
            setMediaState((prev) => ({ ...prev, [mediaId]: { status: 'needs' } }))
            return
          }
          const { transcript } = result
          setMediaState((prev) => ({
            ...prev,
            [mediaId]: hasWordTimings(transcript)
              ? { status: 'ready', transcript }
              : { status: 'needs' },
          }))
        } catch (error) {
          logger.warn('Transcription failed', { mediaId, error })
          const errorMessage =
            error instanceof Error && error.message.trim().length > 0
              ? error.message
              : t('transcript.toastTranscribeFailed')
          if (mountedRef.current) {
            setMediaState((prev) => ({
              ...prev,
              [mediaId]: { status: 'error', errorMessage },
            }))
          }
          toast.error(errorMessage)
        }
      }),
    )
  }, [uniqueMediaIds, mediaState, t])

  const transcriptionError = useMemo(
    () =>
      needsTranscription
        .map((mediaId) => mediaState[mediaId])
        .find((entry) => entry?.status === 'error')?.errorMessage,
    [mediaState, needsTranscription],
  )

  const transcriptionFileName = useMemo(() => {
    if (needsTranscription.length !== 1) {
      return t('transcript.selectedClips', {
        defaultValue: '{{count}} selected clips',
        count: needsTranscription.length,
      })
    }
    const mediaId = needsTranscription[0]
    return (
      transcriptableItems.find((item) => item.mediaId === mediaId)?.label ??
      t('transcript.selectedClip', { defaultValue: 'Selected clip' })
    )
  }, [needsTranscription, transcriptableItems, t])

  const selectionCount = selectedKeys.size

  return (
    <div
      ref={rootRef}
      className="flex h-full flex-col outline-none"
      tabIndex={-1}
      onKeyDown={handleKeyDown}
      onPointerEnter={() => setPointerWithin(true)}
      onPointerLeave={() => setPointerWithin(false)}
      onFocus={() => setFocusWithin(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          setFocusWithin(false)
        }
      }}
      role="region"
      aria-label={t('transcript.title')}
      data-testid="transcript-panel"
    >
      {/* Scope toggle */}
      <div className="flex items-center gap-1 border-b border-border p-2">
        <ScopeToggle scope={scope} onChange={setScope} t={t} />
      </div>

      {/* Search */}
      <div className="flex items-center gap-2 border-b border-border p-2">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={query}
            onChange={(event) => {
              setQuery(event.target.value)
              setMatchCursor(-1)
            }}
            onKeyDown={(event) => {
              if (event.key === 'Enter') {
                event.preventDefault()
                goToMatch(matchCursor + 1)
              }
            }}
            placeholder={t('transcript.searchPlaceholder')}
            className={cn('h-8 pl-7 text-xs', query.length > 0 && 'pr-7')}
          />
          {query.length > 0 && (
            <button
              type="button"
              onClick={() => {
                setQuery('')
                setMatchCursor(-1)
              }}
              aria-label={t('transcript.clearSearch', { defaultValue: 'Clear search' })}
              className="absolute right-1.5 top-1/2 flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded-sm text-muted-foreground hover:bg-muted hover:text-foreground"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
        {hasQuery && (
          <div className="flex items-center gap-1">
            <span
              className="w-12 text-right text-xs tabular-nums text-muted-foreground"
              data-tooltip={
                matchesApproximate
                  ? t('transcript.approxMatches', { defaultValue: 'Approximate matches' })
                  : undefined
              }
            >
              {matchesApproximate && matchSpans.length > 0 ? '~' : ''}
              {matchSpans.length}
            </span>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="h-7 w-7"
              disabled={matchSpans.length === 0}
              onClick={() => goToMatch(matchCursor + 1)}
              aria-label={t('transcript.nextMatch')}
            >
              <ChevronDown className="h-3.5 w-3.5" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="h-7 w-7"
              disabled={matchSpans.length === 0}
              onClick={() => goToMatch(matchCursor - 1)}
              aria-label={t('transcript.previousMatch')}
            >
              <ChevronUp className="h-3.5 w-3.5" />
            </Button>
          </div>
        )}
      </div>

      {transcriptableItems.length > 0 && (
        <div
          className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-border px-2 py-1.5"
          data-testid="transcript-pauses"
        >
          <Label htmlFor="transcript-pause-threshold" className="text-xs text-muted-foreground">
            {t('transcriptPauses.label')}
          </Label>
          <div className="flex items-center gap-1">
            <Input
              id="transcript-pause-threshold"
              data-testid="transcript-pause-threshold"
              type="number"
              inputMode="decimal"
              min={0.1}
              step={0.1}
              value={pauseInput}
              onChange={(event) => setPauseInput(event.target.value)}
              disabled={pauseItems.length === 0}
              className="h-7 w-16 px-2 text-right text-xs"
            />
            <span className="text-xs text-muted-foreground">{t('transcriptPauses.unit')}</span>
          </div>
          {/* The status and its action share a full-width line, so a long refusal wraps across the panel. */}
          <div className="flex w-full min-w-0 items-center gap-2">
            <span
              id="transcript-pause-status"
              data-testid="transcript-pause-preview"
              data-status={pauseItems.length === 0 ? 'needs-transcript' : pausePreview.status}
              data-count={pausePreview.status === 'ready' ? pausePreview.count : undefined}
              data-seconds={pausePreview.status === 'ready' ? pausePreview.seconds : undefined}
              className={cn(
                'min-w-0 flex-1 text-xs',
                pausePreview.status === 'error' ||
                  (pausePreview.status === 'ready' && pausePreview.refusals.length > 0)
                  ? 'text-amber-500'
                  : 'text-muted-foreground',
              )}
            >
              {pauseStatusText}
            </span>
            <Button
              size="sm"
              variant="secondary"
              className="h-7 gap-1.5"
              data-testid="transcript-pause-apply"
              disabled={!canRemovePauses}
              data-tooltip={canRemovePauses ? undefined : pauseStatusText}
              aria-describedby="transcript-pause-status"
              onClick={() => void handleRemovePauses()}
            >
              {isCutting && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              {t('transcriptPauses.apply')}
            </Button>
          </div>
        </div>
      )}

      {/* Transcript body */}
      <div
        ref={scrollRef}
        onPointerMove={handlePointerMove}
        className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto px-3 py-2"
      >
        {transcriptableItems.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
            <Captions className="h-8 w-8 text-muted-foreground/60" />
            <p className="text-sm text-muted-foreground">
              {scope === 'project'
                ? t('transcript.emptyProject', {
                    defaultValue: 'No video or audio clips in this project yet.',
                  })
                : t('transcript.emptySelection')}
            </p>
          </div>
        ) : needsTranscription.length > 0 && tokens.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-3 text-center">
            <Captions className="h-8 w-8 text-muted-foreground/60" />
            <div className="max-w-[34ch] space-y-1">
              <p className="text-sm text-muted-foreground">
                {transcriptionError
                  ? t('transcript.transcriptionFailed')
                  : t('transcript.noTranscript')}
              </p>
              {transcriptionError && (
                <p className="break-words text-xs leading-5 text-destructive">
                  {transcriptionError}
                </p>
              )}
            </div>
            <Button
              size="sm"
              data-testid="transcript-transcribe"
              onClick={() => setTranscribeDialogOpen(true)}
              disabled={isBusy}
            >
              {isBusy && <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />}
              {isBusy
                ? t('transcript.transcribing')
                : transcriptionError
                  ? t('transcript.tryAgain')
                  : t('transcript.generate')}
            </Button>
          </div>
        ) : tokens.length === 0 && isBusy ? (
          <div className="flex h-full items-center justify-center gap-2 text-sm text-muted-foreground">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t('transcript.loading')}
          </div>
        ) : (
          <div className="mx-auto max-w-[62ch] select-none">
            {sourceCoverage && (
              <div className="mb-2 flex items-start gap-2 rounded-md border border-border/70 bg-secondary/30 px-2.5 py-2">
                <CircleCheck className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-500" />
                <div className="min-w-0">
                  <p className="text-xs font-medium text-foreground">
                    {t('transcript.sourceAnalyzed', {
                      defaultValue: 'Full source analyzed',
                    })}
                  </p>
                  <p className="text-[11px] leading-4 text-muted-foreground">
                    {t('transcript.detectedRange', {
                      defaultValue:
                        'Voice detected from {{start}} to {{end}}. Silent and music-only sections are omitted.',
                      start: formatTimecode(sourceCoverage.start),
                      end: formatTimecode(sourceCoverage.end),
                    })}
                  </p>
                </div>
              </div>
            )}
            {segments.map((segment) => (
              <TranscriptSegmentRow
                key={segment.key}
                segment={segment}
                tokens={tokens}
                activeIndex={
                  activeIndex >= segment.firstIndex && activeIndex <= segment.lastIndex
                    ? activeIndex
                    : -1
                }
                selectedKeys={selectedKeys}
                matchKeys={matchKeys}
                ignoredKeys={ignoredKeys}
                matchesApproximate={matchesApproximate}
                onSeek={seekToToken}
                onPointerDown={handlePointerDown}
              />
            ))}
          </div>
        )}
      </div>

      {/* Pending edits bar */}
      {ignoredSpanCount > 0 && (
        <div className="@container flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 border-t border-border bg-secondary/30 px-2 py-1.5">
          <span className="min-w-0 text-xs font-medium text-foreground">
            {t('transcript.pendingHidden', {
              defaultValue: '{{count}} marked for deletion · {{seconds}}s',
              count: ignoredSpanCount,
              seconds: ignoredSeconds.toFixed(1),
            })}
          </span>
          <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">
            <Button
              size="sm"
              variant="ghost"
              className="h-7 gap-1.5 text-muted-foreground"
              data-testid="transcript-restore-all"
              onClick={handleRestoreAll}
              disabled={isCutting}
              aria-label={t('transcript.restoreAll', { defaultValue: 'Restore all' })}
              data-tooltip={t('transcript.restoreAll', { defaultValue: 'Restore all' })}
            >
              <RotateCcw className="h-3.5 w-3.5" />
              <span className="hidden @[340px]:inline">
                {t('transcript.restoreAll', { defaultValue: 'Restore all' })}
              </span>
            </Button>
            <Button
              size="sm"
              className="h-7 gap-1.5"
              data-testid="transcript-delete-marked"
              onClick={() => void handleApply()}
              disabled={isCutting}
              aria-label={t('transcript.applyEdits', { defaultValue: 'Delete marked' })}
              data-tooltip={t('transcript.applyEdits', { defaultValue: 'Delete marked' })}
            >
              {isCutting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Trash2 className="h-3.5 w-3.5" />
              )}
              <span className="hidden @[340px]:inline">
                {t('transcript.applyEdits', { defaultValue: 'Delete marked' })}
              </span>
            </Button>
          </div>
        </div>
      )}

      {/* Footer actions */}
      <div className="@container flex flex-wrap items-center justify-between gap-x-2 gap-y-2 border-t border-border p-2">
        <span className="min-w-0 text-xs text-muted-foreground">
          {selectionCount > 0
            ? t('transcript.wordsSelected', { count: selectionCount })
            : t('transcript.ignoreHint', {
                defaultValue: 'Select words, then Backspace to mark them for deletion',
              })}
        </span>
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">
          <Button
            size="sm"
            variant="ghost"
            className="h-7 gap-1.5 px-2 text-muted-foreground"
            data-testid="transcript-copy"
            onClick={() => void handleCopyWords(false)}
            disabled={selectionCount === 0}
            aria-label={t('transcript.copy', { defaultValue: 'Copy' })}
            data-tooltip={t('transcript.copyHint', {
              defaultValue: 'Copy words (paste onto the timeline with Ctrl/Cmd+V)',
            })}
          >
            <Copy className="h-3.5 w-3.5" />
            <span className="hidden @[340px]:inline">
              {t('transcript.copy', { defaultValue: 'Copy' })}
            </span>
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="h-7 gap-1.5 px-2 text-muted-foreground"
            data-testid="transcript-cut"
            onClick={() => void handleCopyWords(true)}
            disabled={selectionCount === 0 || isCutting}
            aria-label={t('transcript.cut', { defaultValue: 'Cut' })}
            data-tooltip={t('transcript.cut', { defaultValue: 'Cut' })}
          >
            <Scissors className="h-3.5 w-3.5" />
            <span className="hidden @[340px]:inline">
              {t('transcript.cut', { defaultValue: 'Cut' })}
            </span>
          </Button>
          <Button
            size="sm"
            variant="secondary"
            className="gap-1.5"
            data-testid="transcript-mark-delete"
            onClick={handleIgnoreToggle}
            disabled={selectionCount === 0}
            aria-label={
              selectionAllIgnored
                ? t('transcript.restoreSelection', { defaultValue: 'Restore' })
                : t('transcript.ignoreSelection', { defaultValue: 'Mark for delete' })
            }
            data-tooltip={
              selectionAllIgnored
                ? t('transcript.restoreSelection', { defaultValue: 'Restore' })
                : t('transcript.ignoreSelection', { defaultValue: 'Mark for delete' })
            }
          >
            {selectionAllIgnored ? (
              <Undo2 className="h-3.5 w-3.5" />
            ) : (
              <Trash2 className="h-3.5 w-3.5" />
            )}
            <span className="hidden @[340px]:inline">
              {selectionAllIgnored
                ? t('transcript.restoreSelection', { defaultValue: 'Restore' })
                : t('transcript.ignoreSelection', { defaultValue: 'Mark for delete' })}
            </span>
          </Button>
        </div>
      </div>

      <TranscribeDialog
        open={transcribeDialogOpen}
        onOpenChange={setTranscribeDialogOpen}
        fileName={transcriptionFileName}
        hasTranscript={false}
        isRunning={isBusy}
        progressPercent={null}
        progressLabel={t('transcript.transcribing')}
        onStart={handleTranscribe}
        onCancel={() => {
          for (const mediaId of uniqueMediaIds) cancelMediaTranscriptionJob(mediaId)
        }}
      />
    </div>
  )
}

function ScopeToggle({
  scope,
  onChange,
  t,
}: {
  scope: TranscriptScope
  onChange: (scope: TranscriptScope) => void
  t: (key: string, options?: Record<string, unknown>) => string
}) {
  const options: { value: TranscriptScope; label: string }[] = [
    { value: 'selection', label: t('transcript.scopeSelection', { defaultValue: 'Selection' }) },
    { value: 'project', label: t('transcript.scopeProject', { defaultValue: 'Whole project' }) },
  ]
  return (
    <div className="flex w-full gap-1">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          data-testid={`transcript-scope-${option.value}`}
          onClick={() => onChange(option.value)}
          className={cn(
            'flex-1 rounded-md px-2 py-1 text-xs font-medium transition-colors',
            scope === option.value
              ? 'bg-primary text-primary-foreground'
              : 'bg-secondary/30 text-muted-foreground hover:bg-secondary/60 hover:text-foreground',
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}
