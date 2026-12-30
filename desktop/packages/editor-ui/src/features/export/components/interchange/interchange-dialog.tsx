import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { InterchangeWarningsSummary } from './interchange-warnings-summary'
import {
  INTERCHANGE_FORMATS,
  INTERCHANGE_FPS_OPTIONS,
  INTERCHANGE_SAMPLE_RATES,
  type InterchangeDialogMode,
  type InterchangeExportOptions,
  type InterchangeFormat,
  type InterchangeImportOptions,
  type InterchangeTransferResult,
  type InterchangeWarning,
} from './types'

export interface TimelineInterchangeDialogProps {
  open: boolean
  initialMode?: InterchangeDialogMode
  initialFormat?: InterchangeFormat
  defaultSequenceName?: string
  defaultFps?: number
  defaultWidth?: number
  defaultHeight?: number
  initialWarnings?: readonly InterchangeWarning[]
  onClose: () => void
  onExport?: (options: InterchangeExportOptions) => Promise<InterchangeTransferResult | null>
  onImport?: (options: InterchangeImportOptions) => Promise<InterchangeTransferResult | null>
  onOpenImportedProject?: (projectJson: string, name?: string) => Promise<void> | void
}

type TransferStatus =
  | { kind: 'idle' }
  | { kind: 'busy' }
  | { kind: 'done'; path?: string; name?: string; projectJson?: string }
  | { kind: 'error'; message: string }

function errorMessageOf(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error)
  return raw
    .replace(/^Error invoking remote method '[^']*':\s*/, '')
    .replace(/^(?:Error:\s*)+/, '')
}

function resolveClosestInterchangeFps(fps: number): number {
  let best: number = INTERCHANGE_FPS_OPTIONS[0] ?? 30
  let bestDiff = Math.abs(fps - best)
  for (const option of INTERCHANGE_FPS_OPTIONS) {
    const diff = Math.abs(fps - option)
    if (diff < bestDiff) {
      best = option
      bestDiff = diff
    }
  }
  return best
}

const EMPTY_INTERCHANGE_WARNINGS: readonly InterchangeWarning[] = []

export function TimelineInterchangeDialog({
  open,
  initialMode = 'export',
  initialFormat = 'otio',
  defaultSequenceName = 'Timeline',
  defaultFps = 30,
  defaultWidth = 1920,
  defaultHeight = 1080,
  initialWarnings = EMPTY_INTERCHANGE_WARNINGS,
  onClose,
  onExport,
  onImport,
  onOpenImportedProject,
}: TimelineInterchangeDialogProps) {
  const { t } = useTranslation()
  const [mode, setMode] = useState<InterchangeDialogMode>(initialMode)
  const [format, setFormat] = useState<InterchangeFormat>(initialFormat)
  const [sequenceName, setSequenceName] = useState(defaultSequenceName)
  const [dropFrame, setDropFrame] = useState(false)
  const [sampleRate, setSampleRate] = useState<44100 | 48000 | 96000>(48000)
  const [includeEmbeddedAudio, setIncludeEmbeddedAudio] = useState(true)
  const [importFps, setImportFps] = useState(() => resolveClosestInterchangeFps(defaultFps))
  const [warnings, setWarnings] = useState<InterchangeWarning[]>([...initialWarnings])
  const [status, setStatus] = useState<TransferStatus>({ kind: 'idle' })
  const prevOpenRef = useRef(false)
  const request = useRef(0)
  const inFlightRef = useRef(false)
  const busy = status.kind === 'busy'

  useEffect(() => () => {
    request.current++
    inFlightRef.current = false
  }, [])

  useEffect(() => {
    const wasOpen = prevOpenRef.current
    prevOpenRef.current = open
    if (!open) {
      request.current++
      inFlightRef.current = false
    }
    if (!open || wasOpen) return
    setMode(initialMode)
    setFormat(initialFormat)
    setSequenceName(defaultSequenceName)
    setImportFps(resolveClosestInterchangeFps(defaultFps))
    setWarnings([...initialWarnings])
    setStatus({ kind: 'idle' })
  }, [open, initialMode, initialFormat, defaultSequenceName, defaultFps, initialWarnings])

  const activeDescriptor =
    INTERCHANGE_FORMATS.find((f) => f.id === format) ?? INTERCHANGE_FORMATS[0]!

  const handleRun = async () => {
    if (inFlightRef.current) return
    inFlightRef.current = true
    const token = ++request.current
    setStatus({ kind: 'busy' })
    setWarnings([])
    try {
      if (mode === 'export') {
        if (!onExport) {
          setStatus({ kind: 'error', message: t('interchange.errors.engineUnavailable') })
          return
        }
        const result = await onExport({
          format,
          name: sequenceName.trim() || defaultSequenceName,
          dropFrame: activeDescriptor.supportsDropFrame ? dropFrame : false,
          sampleRate,
          includeEmbeddedAudio,
        })
        if (token !== request.current) return
        if (!result) {
          setStatus({ kind: 'idle' })
          return
        }
        setWarnings([...result.warnings])
        setStatus({ kind: 'done', path: result.path, name: result.name })
      } else {
        if (!onImport) {
          setStatus({ kind: 'error', message: t('interchange.errors.engineUnavailable') })
          return
        }
        const result = await onImport({
          format,
          defaultFps: importFps,
          defaultWidth,
          defaultHeight,
          dropFrame: activeDescriptor.supportsDropFrame ? dropFrame : false,
        })
        if (token !== request.current) return
        if (!result) {
          setStatus({ kind: 'idle' })
          return
        }
        setWarnings([...result.warnings])
        setStatus({
          kind: 'done',
          path: result.path,
          name: result.name,
          projectJson: result.projectJson,
        })
      }
    } catch (err) {
      if (token !== request.current) return
      setStatus({ kind: 'error', message: errorMessageOf(err) })
    } finally {
      if (token === request.current) inFlightRef.current = false
    }
  }

  const handleOpenImported = async () => {
    if (inFlightRef.current || status.kind !== 'done' || !status.projectJson || !onOpenImportedProject) return
    inFlightRef.current = true
    const token = ++request.current
    setStatus({ kind: 'busy' })
    try {
      await onOpenImportedProject(status.projectJson, status.name)
      if (token === request.current) onClose()
    } catch (err) {
      if (token !== request.current) return
      setStatus({ kind: 'error', message: errorMessageOf(err) })
    } finally {
      if (token === request.current) inFlightRef.current = false
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose()
      }}
    >
      <DialogContent
        className="max-w-lg"
        data-testid="interchange-dialog"
        data-mode={mode}
        data-format={format}
      >
        <DialogHeader>
          <DialogTitle>
            {mode === 'export' ? t('interchange.export.title') : t('interchange.import.title')}
          </DialogTitle>
          <DialogDescription>
            {mode === 'export'
              ? t('interchange.export.description')
              : t('interchange.import.description')}
          </DialogDescription>
        </DialogHeader>

        <Tabs
          value={mode}
          onValueChange={(value) => {
            if (value === 'import' || value === 'export') {
              setWarnings([])
              setMode(value)
              setStatus({ kind: 'idle' })
            }
          }}
        >
          <TabsList className="grid w-full grid-cols-2" data-testid="interchange-mode-tabs">
            <TabsTrigger disabled={busy} value="export" data-testid="interchange-tab-export">
              {t('interchange.modes.export')}
            </TabsTrigger>
            <TabsTrigger disabled={busy} value="import" data-testid="interchange-tab-import">
              {t('interchange.modes.import')}
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div className="flex flex-col gap-3">
          <div className="flex items-center justify-between gap-3">
            <Label htmlFor="interchange-format" className="text-sm">
              {t('interchange.formatLabel')}
            </Label>
            <Select
              disabled={busy}
              value={format}
              onValueChange={(value) => {
                if (
                  value === 'otio' ||
                  value === 'fcpxml' ||
                  value === 'edl' ||
                  value === 'aaf'
                ) {
                  setWarnings([])
                  setStatus({ kind: 'idle' })
                  setFormat(value)
                }
              }}
            >
              <SelectTrigger
                id="interchange-format"
                className="w-[240px]"
                data-testid="interchange-format-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {INTERCHANGE_FORMATS.map((item) => (
                  <SelectItem
                    key={item.id}
                    value={item.id}
                    data-testid={`interchange-format-option-${item.id}`}
                  >
                    {t(`interchange.formats.${item.id}.label`)} ({item.extension})
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <p
            data-testid="interchange-format-description"
            className="text-xs text-muted-foreground"
          >
            {t(`interchange.formats.${format}.description`)}
          </p>

          {mode === 'export' && (
            <div className="flex items-center justify-between gap-3">
              <Label htmlFor="interchange-sequence-name" className="text-sm">
                {t('interchange.options.sequenceName')}
              </Label>
              <Input
                id="interchange-sequence-name"
                data-testid="interchange-sequence-name"
                value={sequenceName}
                onChange={(e) => setSequenceName(e.target.value)}
                className="w-[240px]"
              />
            </div>
          )}

          {activeDescriptor.supportsDropFrame && (
            <div className="flex items-center justify-between gap-3">
              <Label htmlFor="interchange-drop-frame" className="text-sm">
                {t('interchange.options.dropFrame')}
              </Label>
              <Switch
                id="interchange-drop-frame"
                data-testid="interchange-drop-frame-switch"
                checked={dropFrame}
                onCheckedChange={setDropFrame}
              />
            </div>
          )}

          {mode === 'import' && (format === 'edl' || format === 'aaf') && (
            <div className="flex items-center justify-between gap-3">
              <Label htmlFor="interchange-import-fps" className="text-sm">
                {t('interchange.options.defaultFps')}
              </Label>
              <Select
                value={String(importFps)}
                onValueChange={(value) => {
                  const parsed = Number(value)
                  if (Number.isFinite(parsed) && parsed > 0) setImportFps(parsed)
                }}
              >
                <SelectTrigger
                  id="interchange-import-fps"
                  className="w-[240px]"
                  data-testid="interchange-import-fps-select"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {INTERCHANGE_FPS_OPTIONS.map((fpsOption) => (
                    <SelectItem key={fpsOption} value={String(fpsOption)}>
                      {fpsOption} fps
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}

          {mode === 'export' && activeDescriptor.supportsAudioStemOptions && (
            <>
              <div className="flex items-center justify-between gap-3">
                <Label htmlFor="interchange-sample-rate" className="text-sm">
                  {t('interchange.options.sampleRate')}
                </Label>
                <Select
                  value={String(sampleRate)}
                  onValueChange={(value) => {
                    const parsed = Number(value)
                    if (parsed === 44100 || parsed === 48000 || parsed === 96000) {
                      setSampleRate(parsed)
                    }
                  }}
                >
                  <SelectTrigger
                    id="interchange-sample-rate"
                    className="w-[240px]"
                    data-testid="interchange-sample-rate-select"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {INTERCHANGE_SAMPLE_RATES.map((sr) => (
                      <SelectItem key={sr} value={String(sr)}>
                        {(sr / 1000).toFixed(1)} kHz
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              <div className="flex items-center justify-between gap-3">
                <Label htmlFor="interchange-embedded-audio" className="text-sm">
                  {t('interchange.options.includeEmbeddedAudio')}
                </Label>
                <Switch
                  id="interchange-embedded-audio"
                  data-testid="interchange-embedded-audio-switch"
                  checked={includeEmbeddedAudio}
                  onCheckedChange={setIncludeEmbeddedAudio}
                />
              </div>
            </>
          )}

          {status.kind === 'error' && (
            <p data-testid="interchange-error" className="text-sm text-destructive">
              {status.message}
            </p>
          )}

          {status.kind === 'done' && (
            <p data-testid="interchange-done" className="break-all text-sm text-emerald-400">
              {mode === 'export'
                ? t('interchange.export.completed', { path: status.path ?? '' })
                : t('interchange.import.completed', { name: status.name ?? '' })}
            </p>
          )}

          <InterchangeWarningsSummary
            warnings={warnings}
            onDismiss={() => setWarnings([])}
          />
        </div>

        <DialogFooter>
          <Button type="button" variant="ghost" onClick={onClose}>
            {t('common.close')}
          </Button>
          {mode === 'import' &&
            status.kind === 'done' &&
            status.projectJson &&
            onOpenImportedProject && (
              <Button
                type="button"
                data-testid="interchange-open-imported"
                onClick={() => void handleOpenImported()}
              >
                {t('wasmAe.aeImportDialog.openProject', { defaultValue: 'Open Project' })}
              </Button>
            )}
          <Button
            type="button"
            data-testid="interchange-submit"
            disabled={status.kind === 'busy'}
            onClick={() => void handleRun()}
          >
            {status.kind === 'busy'
              ? mode === 'export'
                ? t('interchange.export.running')
                : t('interchange.import.running')
              : mode === 'export'
                ? t('interchange.export.action')
                : t('interchange.import.action')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
