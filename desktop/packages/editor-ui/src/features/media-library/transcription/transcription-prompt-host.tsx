import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Download } from 'lucide-react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { formatBytes } from '@/shared/utils/format-utils'
import {
  answerOverBudget,
  closeModelDownloadPrompt,
  registerTranscriptionPromptHost,
  startModelDownload,
  useTranscriptionPromptStore,
  type ModelDownloadPrompt,
  type OverBudgetPrompt,
} from './transcription-prompts'
import { formatGigabytes, transcriptionFailureMessage } from './transcription-messages'

function ModelDownloadDialog({ prompt }: { prompt: ModelDownloadPrompt }) {
  const { t } = useTranslation()
  const { model, phase } = prompt
  const percent =
    prompt.totalBytes > 0 ? Math.min(100, Math.round((prompt.receivedBytes / prompt.totalBytes) * 100)) : 0

  return (
    <Dialog open onOpenChange={(open) => !open && closeModelDownloadPrompt()} modal>
      <DialogContent
        className="sm:max-w-md"
        data-testid="transcription-download-prompt"
        onPointerDownOutside={(event) => event.preventDefault()}
        onInteractOutside={(event) => event.preventDefault()}
      >
        <DialogHeader>
          <DialogTitle>{t('transcription.download.title')}</DialogTitle>
          <DialogDescription>{t('transcription.download.body', { model: model.label })}</DialogDescription>
        </DialogHeader>

        <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
          <dt className="text-muted-foreground">{t('transcription.download.modelLabel')}</dt>
          <dd>{model.label}</dd>
          <dt className="text-muted-foreground">{t('transcription.download.licenceLabel')}</dt>
          <dd>{model.licence}</dd>
          <dt className="text-muted-foreground">{t('transcription.download.sizeLabel')}</dt>
          <dd className="tabular-nums">{formatBytes(model.downloadBytes)}</dd>
        </dl>

        {phase === 'downloading' && (
          <div className="space-y-1.5">
            <div
              role="progressbar"
              data-testid="transcription-download-progress"
              aria-label={t('transcription.download.progressAria')}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={percent}
              className="h-1 overflow-hidden rounded-full bg-secondary"
            >
              <div
                className="h-full rounded-full bg-primary transition-[transform,opacity] duration-300"
                style={{ width: `${percent}%` }}
              />
            </div>
            <div className="text-xs tabular-nums text-muted-foreground">
              {t('transcription.download.progress', {
                received: formatBytes(prompt.receivedBytes),
                total: formatBytes(prompt.totalBytes),
              })}
            </div>
          </div>
        )}

        {phase === 'failed' && prompt.failure && (
          <p
            role="alert"
            data-testid="transcription-download-error"
            className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          >
            {transcriptionFailureMessage(prompt.failure)}
          </p>
        )}

        <DialogFooter>
          <Button variant="outline" data-testid="transcription-download-cancel" onClick={closeModelDownloadPrompt}>
            {phase === 'failed' ? t('common.close') : t('common.cancel')}
          </Button>
          {phase !== 'downloading' && (
            <Button data-testid="transcription-download-confirm" onClick={() => void startModelDownload()}>
              <Download className="mr-1.5 h-3.5 w-3.5" />
              {phase === 'failed' ? t('transcription.download.tryAgain') : t('transcription.download.download')}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function OverBudgetDialog({ prompt }: { prompt: OverBudgetPrompt }) {
  const { t } = useTranslation()
  return (
    <Dialog open onOpenChange={(open) => !open && answerOverBudget(false)} modal>
      <DialogContent
        className="sm:max-w-md"
        data-testid="transcription-over-budget-prompt"
        onPointerDownOutside={(event) => event.preventDefault()}
        onInteractOutside={(event) => event.preventDefault()}
      >
        <DialogHeader>
          <DialogTitle>{t('transcription.overBudget.title')}</DialogTitle>
          <DialogDescription>
            {t('transcription.overBudget.body', {
              file: prompt.fileName,
              needed: formatGigabytes(prompt.neededBytes),
              budget: formatGigabytes(prompt.budgetBytes),
            })}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button
            variant="outline"
            data-testid="transcription-over-budget-cancel"
            onClick={() => answerOverBudget(false)}
          >
            {t('common.cancel')}
          </Button>
          <Button data-testid="transcription-over-budget-confirm" onClick={() => answerOverBudget(true)}>
            {t('transcription.overBudget.transcribeAnyway')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** Renders the transcription prompt the runner is waiting on, whichever caller started the job. Mount it once. */
export function TranscriptionPromptHost() {
  const [hostId, setHostId] = useState<number | null>(null)
  const prompt = useTranscriptionPromptStore((state) =>
    hostId !== null && state.hosts[0] === hostId ? state.prompt : null,
  )
  useEffect(() => {
    const host = registerTranscriptionPromptHost()
    setHostId(host.id)
    return host.unregister
  }, [])

  if (prompt?.kind === 'download') return <ModelDownloadDialog prompt={prompt} />
  if (prompt?.kind === 'over-budget') return <OverBudgetDialog prompt={prompt} />
  return null
}
