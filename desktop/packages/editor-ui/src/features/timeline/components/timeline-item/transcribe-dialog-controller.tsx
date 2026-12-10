import { memo } from 'react'
import { i18n } from '@/i18n'
import {
  cancelMediaTranscriptionJob,
  transcriptionProgressLabel,
  transcriptionProgressPercent,
} from '@/features/timeline/deps/media-transcription-service'
import {
  TranscribeDialog,
  type TranscribeDialogValues,
} from '@/features/timeline/deps/transcribe-dialog'
import type { CaptionDialogState } from './use-caption-dialog-state'

export interface CaptionGenerationCallbacks {
  onSuccess?: () => void
  onError?: (error: unknown) => void
}

interface TranscribeDialogControllerProps {
  itemMediaId: string | undefined
  hasGeneratedCaptions: boolean
  caption: CaptionDialogState
  onGenerate: (
    values: TranscribeDialogValues,
    hasExistingCaptions: boolean,
    callbacks?: CaptionGenerationCallbacks,
  ) => void
}

export const TranscribeDialogController = memo(function TranscribeDialogController({
  itemMediaId,
  hasGeneratedCaptions,
  caption,
  onGenerate,
}: TranscribeDialogControllerProps) {
  if (!caption.canManageCaptions || !itemMediaId) {
    return null
  }

  const { dialogOpen, setDialogOpen, mediaFileName, mediaHasTranscript, transcriptStatus, transcriptProgress, dialogError, setDialogError } = caption
  const progressPercent = transcriptionProgressPercent(transcriptProgress)

  return (
    <TranscribeDialog
      open={dialogOpen}
      onOpenChange={(next) => {
        if (!next) setDialogError(null)
        setDialogOpen(next)
      }}
      fileName={mediaFileName}
      hasTranscript={mediaHasTranscript}
      isRunning={transcriptStatus === 'queued' || transcriptStatus === 'transcribing'}
      progressPercent={progressPercent}
      progressIndeterminate={progressPercent === null}
      progressLabel={transcriptionProgressLabel(transcriptProgress)}
      errorMessage={dialogError}
      onStart={(values: TranscribeDialogValues) => {
        setDialogError(null)
        const handleError = (error: unknown) => {
          setDialogError(
            error instanceof Error ? error.message : i18n.t('transcription.errors.captionsFailed'),
          )
        }
        try {
          onGenerate(values, hasGeneratedCaptions, {
            onError: handleError,
            onSuccess: () => setDialogOpen(false),
          })
        } catch (error) {
          handleError(error)
        }
      }}
      onCancel={() => {
        cancelMediaTranscriptionJob(itemMediaId)
      }}
    />
  )
})
