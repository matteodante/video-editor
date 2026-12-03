import { useCallback, useEffect, useState } from 'react'
import type { ClientRenderResult } from '../deps/renderer'

export type DialogView = 'settings' | 'progress' | 'complete' | 'error' | 'cancelled'

export interface ExportDialogViewOptions {
  status: string
  result: ClientRenderResult | null
  resetState: () => void
  onClose: () => void
}

export function useExportDialogView({
  status,
  result,
  resetState,
  onClose,
}: ExportDialogViewOptions) {
  const [view, setView] = useState<DialogView>('settings')
  const [startTime, setStartTime] = useState<number | null>(null)
  const [elapsedSeconds, setElapsedSeconds] = useState(0)

  useEffect(() => {
    if (view === 'progress' && !startTime) {
      setStartTime(Date.now())
    }
    if (view === 'settings') {
      setStartTime(null)
      setElapsedSeconds(0)
    }
  }, [view, startTime])

  useEffect(() => {
    if (!startTime || view !== 'progress') return

    const interval = setInterval(() => {
      setElapsedSeconds(Math.floor((Date.now() - startTime) / 1000))
    }, 1000)

    return () => clearInterval(interval)
  }, [startTime, view])

  useEffect(() => {
    if (status === 'completed') {
      setView('complete')
    } else if (status === 'failed') {
      setView('error')
    } else if (status === 'cancelled') {
      setView('cancelled')
    }
  }, [status])

  const [previewUrl, setPreviewUrl] = useState<string | null>(null)

  useEffect(() => {
    const blob = result?.directOutput ? undefined : result?.blob
    if (!blob) {
      setPreviewUrl(null)
      return
    }
    const url = URL.createObjectURL(blob)
    setPreviewUrl(url)
    return () => URL.revokeObjectURL(url)
  }, [result?.blob, result?.directOutput])

  const resetView = useCallback(() => {
    setView('settings')
    setStartTime(null)
    setElapsedSeconds(0)
  }, [])

  const handleClose = () => {
    if (view === 'progress') return
    setView('settings')
    resetState()
    onClose()
  }

  return {
    view,
    setView,
    elapsedSeconds,
    previewUrl,
    isVideoResult: !result?.directOutput && (result?.mimeType?.startsWith('video/') ?? false),
    preventClose: view === 'progress' || view === 'complete',
    handleClose,
    resetView,
  }
}
