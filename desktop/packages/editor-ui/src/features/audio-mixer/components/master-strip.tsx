import { memo, useCallback, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSessionStore, useTimelineSettingsStore } from '../deps/timeline'
import {
  clamp,
  dbToFaderFraction,
  faderFractionToDb,
  FADER_MAX_DB,
  FADER_MIN_DB,
  formatDb,
} from '../model/mixer-model'
import { LoudnessReadout, type LoudnessField } from './loudness-readout'
import { PeakMeter } from './peak-meter'

const MASTER_FADER_STEP_DB = 0.5

export function createMasterFaderDragController(deps: {
  getCommittedDb: () => number
  setLiveDb: (db: number) => void
  commitDb: (db: number) => void
}) {
  let active = false
  let startDb = 0
  let currentDb = 0
  return {
    isDragging: () => active,
    start(nextDb: number): void {
      active = true
      startDb = deps.getCommittedDb()
      currentDb = nextDb
      deps.setLiveDb(nextDb)
    },
    move(nextDb: number): void {
      if (!active) return
      currentDb = nextDb
      deps.setLiveDb(nextDb)
    },
    finish(): void {
      if (!active) return
      active = false
      deps.commitDb(currentDb)
    },
    cancel(): void {
      if (!active) return
      active = false
      deps.setLiveDb(startDb)
    },
  }
}

/**
 * Root-timeline Master strip for the Track Mixer: live stereo PeakMeter, vertical Master fader
 * wired to `setAudioBusState` (one command on release, synced with `usePlaybackStore.masterBusDb`),
 * and ITU-R BS.1770-5 / EBU R128 loudness readouts.
 */
export const MasterStrip = memo(function MasterStrip() {
  const { t } = useTranslation()
  const masterBusDb = usePlaybackStore((s) => s.masterBusDb)
  const setMasterBusDb = usePlaybackStore((s) => s.setMasterBusDb)
  const [draftDb, setDraftDb] = useState<number | null>(null)
  const trackRef = useRef<HTMLDivElement | null>(null)

  const committedDb = clamp(masterBusDb, FADER_MIN_DB, FADER_MAX_DB)
  const shownDb = draftDb ?? committedDb
  const fraction = dbToFaderFraction(shownDb)

  const commitMasterDb = useCallback(
    (nextDb: number) => {
      const clamped = Math.round(clamp(nextDb, FADER_MIN_DB, FADER_MAX_DB) * 10) / 10
      useSessionStore.getState().submitTypedCommand(
        { op: 'setAudioBusState', master_bus_db: clamped },
        { type: 'SET_MASTER_BUS_DB', payload: { db: clamped } },
        {
          optimisticApply: () => {
            setMasterBusDb(clamped)
            useTimelineSettingsStore.getState().markDirty()
          },
        },
      )
    },
    [setMasterBusDb],
  )

  const committedDbRef = useRef(committedDb)
  committedDbRef.current = committedDb
  const commitMasterDbRef = useRef(commitMasterDb)
  commitMasterDbRef.current = commitMasterDb
  const dragRef = useRef<ReturnType<typeof createMasterFaderDragController> | null>(null)
  if (!dragRef.current) {
    dragRef.current = createMasterFaderDragController({
      getCommittedDb: () => committedDbRef.current,
      setLiveDb: (db) => setMasterBusDb(db),
      commitDb: (db) => commitMasterDbRef.current(db),
    })
  }

  const dbFromPointer = useCallback((clientY: number): number => {
    const rect = trackRef.current?.getBoundingClientRect()
    if (!rect || rect.height <= 0) return committedDb
    return faderFractionToDb(1 - (clientY - rect.top) / rect.height)
  }, [committedDb])

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
    const next = dbFromPointer(event.clientY)
    dragRef.current?.start(next)
    setDraftDb(next)
  }

  const handlePointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (!dragRef.current?.isDragging()) return
    const next = dbFromPointer(event.clientY)
    dragRef.current.move(next)
    setDraftDb(next)
  }

  const handlePointerUp = (event: PointerEvent<HTMLDivElement>) => {
    if (!dragRef.current?.isDragging()) return
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId)
    }
    setDraftDb(null)
    dragRef.current.finish()
  }

  const handlePointerCancel = () => {
    if (!dragRef.current?.isDragging()) return
    setDraftDb(null)
    dragRef.current.cancel()
  }

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const big = event.shiftKey ? 5 : 1
    let next: number | null = null
    if (event.key === 'ArrowUp' || event.key === 'ArrowRight') {
      next = shownDb + MASTER_FADER_STEP_DB * big
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowLeft') {
      next = shownDb - MASTER_FADER_STEP_DB * big
    } else if (event.key === 'Home') {
      next = FADER_MIN_DB
    } else if (event.key === 'End') {
      next = FADER_MAX_DB
    } else if (event.key === '0' || event.key === 'Backspace') {
      next = 0
    }
    if (next === null) return
    event.preventDefault()
    commitMasterDb(next)
  }

  const masterFields = useMemo<LoudnessField[]>(() => {
    const field = (
      key: 'momentary' | 'shortTerm' | 'integrated' | 'momentaryMax' | 'shortTermMax' | 'truePeak',
      unit: string,
      read: LoudnessField['read'],
    ): LoudnessField => ({
      key,
      unit,
      read,
      label: t(`audioMixer.loudness.${key}`),
      title: t(`audioMixer.loudness.${key}Title`),
    })
    return [
      field('momentary', 'LUFS', (x) => x.loudness.momentary),
      field('shortTerm', 'LUFS', (x) => x.loudness.shortTerm),
      field('integrated', 'LUFS', (x) => x.loudness.integrated),
      field('momentaryMax', 'LUFS', (x) => x.loudness.momentaryMax),
      field('shortTermMax', 'LUFS', (x) => x.loudness.shortTermMax),
      field('truePeak', 'dBTP', (x) => x.loudness.truePeakDb),
    ]
  }, [t])

  return (
    <section
      className="flex w-[156px] shrink-0 flex-col gap-1.5 overflow-y-auto border-l border-border bg-black/20 p-2 text-[10px]"
      aria-label={t('audioMixer.master')}
      data-mixer-master="true"
    >
      <div className="flex items-center justify-between gap-1">
        <span className="text-xs font-medium text-muted-foreground">{t('audioMixer.master')}</span>
        <span
          className="font-mono text-[10px] tabular-nums text-foreground/85"
          data-testid="mixer-master-db"
        >
          {formatDb(shownDb)} dB
        </span>
      </div>
      <div className="flex min-h-[72px] flex-1 items-stretch justify-center gap-3 py-0.5">
        <PeakMeter className="w-[22px]" />
        <div
          ref={trackRef}
          role="slider"
          tabIndex={0}
          aria-label={t('audioMixer.masterFader')}
          aria-orientation="vertical"
          aria-valuemin={FADER_MIN_DB}
          aria-valuemax={FADER_MAX_DB}
          aria-valuenow={shownDb}
          aria-valuetext={`${formatDb(shownDb)} dB`}
          data-testid="mixer-master-fader"
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={handlePointerCancel}
          onDoubleClick={() => commitMasterDb(0)}
          onKeyDown={handleKeyDown}
          className="relative flex w-6 cursor-ns-resize touch-none select-none items-center justify-center rounded focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <div className="relative h-full w-1.5 rounded-full bg-muted/60">
            <div
              className="absolute inset-x-0 bottom-0 rounded-full bg-primary/80"
              style={{ height: `${fraction * 100}%` }}
            />
            <div
              className="pointer-events-none absolute left-1/2 h-3 w-4 -translate-x-1/2 translate-y-1/2 rounded-sm border border-border bg-foreground shadow-sm"
              style={{ bottom: `${fraction * 100}%` }}
            />
          </div>
        </div>
      </div>
      <LoudnessReadout fields={masterFields} className="flex flex-col gap-0.5" />
      <p
        className="text-[9px] leading-tight text-muted-foreground/80"
        title={t('audioMixer.loudness.standardDetail')}
      >
        {t('audioMixer.loudness.standard')}
      </p>
    </section>
  )
})
