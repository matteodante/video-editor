import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Loader2, Square } from 'lucide-react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Combobox } from '@/components/ui/combobox'
import { cn } from '@/shared/ui/cn'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useSettingsStore } from '@/features/media-library/deps/settings-contract'
import { formatBytes } from '@/shared/utils/format-utils'
import {
  getWhisperLanguageSelectValue,
  getWhisperLanguageSettingValue,
  pickTranscriptionModel,
  WHISPER_LANGUAGE_OPTIONS,
} from '@/shared/utils/whisper-settings'
import type { MediaTranscriptModel, MediaTranscriptQuantization } from '@/types/storage'
import { useTranscriptionModels } from '../transcription/use-transcription-models'

export interface TranscribeDialogValues {
  /** An id from `AiBridge.models()`. */
  model: MediaTranscriptModel
  /** Ignored by the native engine; still set because older callers forward it. */
  quantization: MediaTranscriptQuantization
  language: string
}

/** The value `TranscribeDialogValues.quantization` carries; nothing reads it. */
const UNUSED_QUANTIZATION: MediaTranscriptQuantization = 'fp32'

interface TranscribeDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  fileName: string
  hasTranscript: boolean
  isRunning: boolean
  progressPercent: number | null
  progressIndeterminate?: boolean
  progressLabel: string
  progressDetail?: string | null
  errorMessage?: string | null
  onStart: (values: TranscribeDialogValues) => void
  onCancel: () => void
}

export function TranscribeDialog({
  open,
  onOpenChange,
  fileName,
  hasTranscript,
  isRunning,
  progressPercent,
  progressIndeterminate = false,
  progressLabel,
  progressDetail = null,
  errorMessage,
  onStart,
  onCancel,
}: TranscribeDialogProps) {
  const { t } = useTranslation()
  const defaultModel = useSettingsStore((s) => s.defaultWhisperModel)
  const defaultLanguage = useSettingsStore((s) => s.defaultWhisperLanguage)
  const clearMediaSkimPreview = useEditorStore((s) => s.clearMediaSkimPreview)
  const clearCompoundClipSkimPreview = useEditorStore((s) => s.clearCompoundClipSkimPreview)
  const beginTranscriptionDialog = useEditorStore((s) => s.beginTranscriptionDialog)
  const endTranscriptionDialog = useEditorStore((s) => s.endTranscriptionDialog)

  const modelsState = useTranscriptionModels(open)
  const models = modelsState.status === 'ready' ? modelsState.models : []
  const [model, setModel] = useState<MediaTranscriptModel | null>(null)
  const [languageValue, setLanguageValue] = useState<string>(() =>
    getWhisperLanguageSelectValue(defaultLanguage),
  )

  useEffect(() => {
    if (!open) return
    setModel(null)
    setLanguageValue(getWhisperLanguageSelectValue(defaultLanguage))
  }, [open, defaultLanguage])

  const selectedModel =
    models.find((candidate) => candidate.id === model) ?? pickTranscriptionModel(models, defaultModel)

  useEffect(() => {
    if (!open) return
    beginTranscriptionDialog()
    clearMediaSkimPreview()
    clearCompoundClipSkimPreview()
    usePlaybackStore.getState().setPreviewFrame(null)
    usePlaybackStore.getState().pause()

    return () => {
      endTranscriptionDialog()
    }
  }, [
    beginTranscriptionDialog,
    clearCompoundClipSkimPreview,
    clearMediaSkimPreview,
    endTranscriptionDialog,
    open,
  ])

  const handleStart = () => {
    if (!selectedModel) return
    onStart({
      model: selectedModel.id,
      quantization: UNUSED_QUANTIZATION,
      language: getWhisperLanguageSettingValue(languageValue),
    })
  }

  const handleOpenChange = useCallback(
    (nextOpen: boolean) => {
      if (isRunning && !nextOpen) {
        return
      }
      onOpenChange(nextOpen)
    },
    [isRunning, onOpenChange],
  )

  const title = hasTranscript
    ? t('media.transcribe.refreshTitle')
    : t('media.transcribe.generateTitle')

  return (
    <Dialog open={open} onOpenChange={handleOpenChange} modal>
      <DialogContent
        className="sm:max-w-md"
        data-testid="transcribe-dialog"
        hideCloseButton={isRunning}
        onPointerDownOutside={(event) => event.preventDefault()}
        onInteractOutside={(event) => event.preventDefault()}
        onEscapeKeyDown={(event) => {
          if (isRunning) event.preventDefault()
        }}
      >
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription className="truncate">{fileName}</DialogDescription>
        </DialogHeader>

        <div className="space-y-3">
          <div className="space-y-1.5">
            <Label htmlFor="transcribe-model" className="text-sm">
              {t('media.transcribe.model')}
            </Label>
            <Select
              value={selectedModel?.id ?? ''}
              onValueChange={setModel}
              disabled={isRunning || models.length === 0}
            >
              <SelectTrigger id="transcribe-model" data-testid="transcribe-model">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {models.map((option) => (
                  <SelectItem key={option.id} value={option.id}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {selectedModel && (
              <p className="text-xs leading-relaxed text-muted-foreground">
                {selectedModel.installed
                  ? t('transcription.model.installed')
                  : t('transcription.model.notInstalled', {
                      size: formatBytes(selectedModel.downloadBytes),
                    })}
              </p>
            )}
            {modelsState.status === 'unavailable' && (
              <p role="alert" className="text-xs leading-relaxed text-destructive">
                {t('transcription.errors.noEngine')}
              </p>
            )}
          </div>

          <div className="space-y-1.5">
            <Label htmlFor="transcribe-language" className="text-sm">
              {t('media.transcribe.language')}
            </Label>
            <Combobox
              id="transcribe-language"
              value={languageValue}
              onValueChange={setLanguageValue}
              options={WHISPER_LANGUAGE_OPTIONS}
              placeholder={t('media.transcribe.autoDetect')}
              searchPlaceholder={t('media.transcribe.searchLanguages')}
              emptyMessage={t('media.transcribe.noLanguages')}
              disabled={isRunning}
            />
            <p className="text-xs leading-relaxed text-muted-foreground">
              {t('media.transcribe.whisperLanguageHint')}
            </p>
          </div>

          {errorMessage && !isRunning && (
            <div
              role="alert"
              data-testid="transcribe-error"
              className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
            >
              <p>{errorMessage}</p>
              <div className="mt-2">
                <Button variant="outline" onClick={handleStart} disabled={!selectedModel}>
                  {t('media.transcribe.tryAgain')}
                </Button>
              </div>
            </div>
          )}

          {isRunning && (
            <div
              data-testid="transcribe-progress"
              className="space-y-1.5 rounded-md border border-border bg-secondary/40 px-3 py-2"
            >
              <div className="flex items-center gap-2 text-sm">
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                <span className="truncate">{progressLabel}</span>
                {!progressIndeterminate && progressPercent !== null && (
                  <span className="ml-auto shrink-0 tabular-nums text-muted-foreground">
                    {progressPercent}%
                  </span>
                )}
              </div>
              {(progressIndeterminate || progressPercent !== null) && (
                <div
                  role="progressbar"
                  aria-label={t('media.transcribe.progressAria')}
                  aria-valuemin={progressIndeterminate ? undefined : 0}
                  aria-valuemax={progressIndeterminate ? undefined : 100}
                  aria-valuenow={progressIndeterminate ? undefined : (progressPercent ?? undefined)}
                  className="h-1 overflow-hidden rounded-full bg-secondary"
                >
                  <div
                    className={cn(
                      'h-full rounded-full bg-blue-500 transition-all duration-300',
                      progressIndeterminate && 'w-1/3 animate-pulse',
                    )}
                    style={
                      progressIndeterminate || progressPercent === null
                        ? undefined
                        : { width: `${progressPercent}%` }
                    }
                  />
                </div>
              )}
              {progressDetail && (
                <div className="text-xs text-muted-foreground tabular-nums">{progressDetail}</div>
              )}
            </div>
          )}
        </div>

        <DialogFooter>
          {isRunning ? (
            <Button variant="destructive" data-testid="transcribe-cancel" onClick={onCancel}>
              <Square className="mr-1.5 h-3.5 w-3.5" />
              {t('media.transcribe.stop')}
            </Button>
          ) : (
            <>
              <Button variant="outline" onClick={() => handleOpenChange(false)}>
                {t('common.cancel')}
              </Button>
              <Button data-testid="transcribe-start" onClick={handleStart} disabled={!selectedModel}>
                {t('media.transcribe.start')}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
