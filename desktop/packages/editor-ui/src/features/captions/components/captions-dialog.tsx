import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import type { SubtitleCue, SubtitleFileFormat } from '@editor/host-bridge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import type { CaptionFile } from '../utils/caption-cues'
import {
  addCaptionFileToTimeline,
  bridgeErrorMessage,
  openCaptionFile,
  saveCaptionFile,
  timelineCaptionCues,
  transcriptCues,
} from '../services/caption-transfer'

export type CaptionsDialogMode = 'import' | 'export'

const FORMATS: readonly SubtitleFileFormat[] = ['srt', 'vtt', 'ass']
const FORMAT_LABELS: Record<SubtitleFileFormat, string> = { srt: 'SRT', vtt: 'WebVTT', ass: 'ASS' }

type CaptionSource = 'transcript' | 'captions'
const SOURCES: readonly CaptionSource[] = ['transcript', 'captions']

export function CaptionsDialog({
  mode,
  onClose,
}: {
  mode: CaptionsDialogMode | null
  onClose: () => void
}) {
  return (
    <Dialog
      open={mode !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      {mode && (
        <DialogContent className="max-w-md" data-testid="captions-dialog" data-mode={mode}>
          {mode === 'export' ? (
            <ExportCaptions onClose={onClose} />
          ) : (
            <ImportCaptions onClose={onClose} />
          )}
        </DialogContent>
      )}
    </Dialog>
  )
}

function CueCount({ count }: { count: number }) {
  const { t } = useTranslation()
  return (
    <span data-testid="captions-cue-count" data-count={count} className="tabular-nums">
      {t('captions.cueCount', { count })}
    </span>
  )
}

function ErrorText({ children }: { children: string }) {
  return (
    <p data-testid="captions-error" className="text-sm text-destructive">
      {children}
    </p>
  )
}

type TranscriptCues =
  | { status: 'loading' }
  | { status: 'ready'; cues: SubtitleCue[] }
  | { status: 'failed'; message: string }

type SaveState =
  | { status: 'idle' }
  | { status: 'saving' }
  | { status: 'saved'; path: string }
  | { status: 'failed'; message: string }

function ExportCaptions({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const [format, setFormat] = useState<SubtitleFileFormat>('srt')
  const [captionCues] = useState(timelineCaptionCues)
  const [transcript, setTranscript] = useState<TranscriptCues>({ status: 'loading' })
  const [chosenSource, setChosenSource] = useState<CaptionSource | null>(null)
  const [save, setSave] = useState<SaveState>({ status: 'idle' })

  useEffect(() => {
    let cancelled = false
    transcriptCues().then(
      (cues) => {
        if (!cancelled) setTranscript({ status: 'ready', cues })
      },
      (error: unknown) => {
        if (!cancelled) setTranscript({ status: 'failed', message: bridgeErrorMessage(error) })
      },
    )
    return () => {
      cancelled = true
    }
  }, [])

  const loading = transcript.status === 'loading'
  const cuesBySource: Record<CaptionSource, SubtitleCue[]> = {
    transcript: transcript.status === 'ready' ? transcript.cues : [],
    captions: captionCues,
  }
  const sources = loading ? [] : SOURCES.filter((source) => cuesBySource[source].length > 0)
  const source =
    chosenSource !== null && sources.includes(chosenSource) ? chosenSource : (sources[0] ?? null)
  const cues = source ? cuesBySource[source] : []

  const handleSave = async () => {
    setSave({ status: 'saving' })
    try {
      const path = await saveCaptionFile(cues, format)
      setSave(path ? { status: 'saved', path } : { status: 'idle' })
    } catch (error) {
      setSave({ status: 'failed', message: bridgeErrorMessage(error) })
    }
  }

  return (
    <>
      <DialogHeader>
        <DialogTitle>{t('captions.export.title')}</DialogTitle>
        <DialogDescription>{t('captions.export.description')}</DialogDescription>
      </DialogHeader>

      <div className="flex flex-col gap-3">
        <div className="flex items-center justify-between gap-3">
          <Label htmlFor="captions-format" className="text-sm">
            {t('captions.format')}
          </Label>
          <Select value={format} onValueChange={(value) => setFormat(value as SubtitleFileFormat)}>
            <SelectTrigger id="captions-format" className="w-[200px]" data-testid="captions-format-select">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {FORMATS.map((option) => (
                <SelectItem key={option} value={option} data-testid={`captions-format-option-${option}`}>
                  {FORMAT_LABELS[option]} (.{option})
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex items-center justify-between gap-3">
          <Label htmlFor="captions-source" className="text-sm">
            {t('captions.export.source')}
          </Label>
          <Select
            value={source ?? ''}
            onValueChange={(value) => setChosenSource(value as CaptionSource)}
            disabled={sources.length === 0}
          >
            <SelectTrigger id="captions-source" className="w-[200px]" data-testid="captions-source-select">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {sources.map((option) => (
                <SelectItem key={option} value={option} data-testid={`captions-source-option-${option}`}>
                  {t(`captions.export.sources.${option}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="text-sm text-muted-foreground">
          {source ? (
            <CueCount count={cues.length} />
          ) : (
            <p data-testid="captions-disabled-reason" data-reason={loading ? 'loading' : 'nothing'}>
              {loading ? t('captions.export.loading') : t('captions.export.nothing')}
            </p>
          )}
        </div>

        {transcript.status === 'failed' && (
          <ErrorText>{t('captions.export.transcriptFailed', { message: transcript.message })}</ErrorText>
        )}
        {save.status === 'failed' && (
          <ErrorText>{t('captions.export.saveFailed', { message: save.message })}</ErrorText>
        )}
        {save.status === 'saved' && (
          <p data-testid="captions-saved-path" data-path={save.path} className="break-all text-sm">
            {t('captions.export.savedTo', { path: save.path })}
          </p>
        )}
      </div>

      <DialogFooter>
        <Button variant="ghost" onClick={onClose}>
          {t('common.close')}
        </Button>
        <Button
          data-testid="captions-save"
          disabled={source === null || save.status === 'saving'}
          onClick={() => void handleSave()}
        >
          {save.status === 'saving' ? t('captions.export.saving') : t('captions.export.save')}
        </Button>
      </DialogFooter>
    </>
  )
}

type ImportState =
  | { status: 'idle' }
  | { status: 'reading' }
  | { status: 'loaded'; file: CaptionFile }
  | { status: 'failed'; message: string }

function ImportCaptions({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const [state, setState] = useState<ImportState>({ status: 'idle' })

  const handleChoose = async () => {
    setState({ status: 'reading' })
    try {
      const file = await openCaptionFile()
      setState(file ? { status: 'loaded', file } : { status: 'idle' })
    } catch (error) {
      setState({
        status: 'failed',
        message: t('captions.import.readFailed', { message: bridgeErrorMessage(error) }),
      })
    }
  }

  const handleAdd = () => {
    if (state.status !== 'loaded') return
    const added = addCaptionFileToTimeline(state.file)
    if (!added) {
      setState({ status: 'failed', message: t('captions.import.empty') })
      return
    }
    toast.success(t('captions.import.added', { count: added.cueCount }))
    onClose()
  }

  const file = state.status === 'loaded' ? state.file : null

  return (
    <>
      <DialogHeader>
        <DialogTitle>{t('captions.import.title')}</DialogTitle>
        <DialogDescription>{t('captions.import.description')}</DialogDescription>
      </DialogHeader>

      <div className="flex min-h-12 flex-col gap-2 text-sm">
        {state.status === 'reading' && (
          <p className="text-muted-foreground">{t('captions.import.reading')}</p>
        )}
        {file && (
          <div className="flex flex-col gap-1 rounded border border-border px-3 py-2">
            <span className="truncate font-medium" title={file.path}>
              {file.path.split(/[\\/]/).pop()}
            </span>
            <span className="flex gap-2 text-xs text-muted-foreground">
              <span data-testid="captions-file-format" data-format={file.format}>
                {FORMAT_LABELS[file.format]}
              </span>
              <CueCount count={file.cues.length} />
            </span>
          </div>
        )}
        {file && file.cues.length === 0 && (
          <p data-testid="captions-disabled-reason" data-reason="empty" className="text-muted-foreground">
            {t('captions.import.empty')}
          </p>
        )}
        {state.status === 'failed' && <ErrorText>{state.message}</ErrorText>}
      </div>

      <DialogFooter>
        <Button variant="ghost" onClick={onClose}>
          {t('common.cancel')}
        </Button>
        <Button
          variant={file ? 'outline' : 'default'}
          data-testid="captions-choose-file"
          disabled={state.status === 'reading'}
          onClick={() => void handleChoose()}
        >
          {t('captions.import.chooseFile')}
        </Button>
        <Button
          data-testid="captions-add"
          disabled={!file || file.cues.length === 0}
          onClick={handleAdd}
        >
          {t('captions.import.add')}
        </Button>
      </DialogFooter>
    </>
  )
}
