import { i18n } from '@/i18n'
import type { TranscriptionFailure } from '@/shared/utils/native-transcript'
import type { TranscriptionProgressSnapshot } from '@/shared/utils/transcription-progress'

const GIB = 1024 ** 3

/** Bytes as gigabytes with one decimal, in the UI language. */
export function formatGigabytes(bytes: number): string {
  return new Intl.NumberFormat(i18n.language, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  }).format(bytes / GIB)
}

/** What a failed transcription or model download means, for the user. */
export function transcriptionFailureMessage(failure: TranscriptionFailure): string {
  switch (failure.kind) {
    case 'cancelled':
    case 'download-cancelled':
      return i18n.t('transcription.errors.cancelled')
    case 'model-missing':
      return i18n.t('transcription.errors.modelMissing')
    case 'checksum-mismatch':
      return i18n.t('transcription.errors.checksumMismatch')
    case 'runtime-missing':
      return i18n.t('transcription.errors.runtimeMissing')
    case 'over-budget':
      return i18n.t('transcription.errors.overBudget', {
        needed: formatGigabytes(failure.neededBytes),
        budget: formatGigabytes(failure.budgetBytes),
      })
    case 'other':
      return i18n.t('transcription.errors.failed', { message: failure.message })
  }
}

export function transcriptionProgressLabel(snapshot: TranscriptionProgressSnapshot | null | undefined): string {
  switch (snapshot?.stage) {
    case 'queued':
      return i18n.t('transcription.progress.queued')
    case 'decoding':
      return i18n.t('transcription.progress.decoding')
    case 'downloading':
    case 'preparing':
      return i18n.t('transcription.progress.loading')
    default:
      return i18n.t('transcription.progress.transcribing')
  }
}

/** The percent the progress bars show: the transcribing stage's own fraction, none while it is not measurable. */
export function transcriptionProgressPercent(snapshot: TranscriptionProgressSnapshot | null | undefined): number | null {
  return snapshot?.stage === 'transcribing' ? Math.round(snapshot.progress * 100) : null
}
