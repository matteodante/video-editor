import { Suspense, lazy, useEffect, useState } from 'react'
import { RouterProvider } from '@tanstack/react-router'
import { GlobalTooltip } from '@/components/ui/global-tooltip'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ErrorBoundary } from '@/components/error-boundary'
import { WorkspaceGate } from '@/features/workspace-gate/workspace-gate'
import { SecondMonitorTransmitView } from '@/features/workspaces'
import { router } from './app/router'
import { useEditorExtensions } from './extensions'

const LazyToaster = lazy(async () => {
  const { Toaster } = await import('@/components/ui/sonner')
  return { default: Toaster }
})

export function App() {
  const [showToaster, setShowToaster] = useState(false)
  const extensions = useEditorExtensions()
  const AppNotices = extensions.telemetry?.AppNotices

  useEffect(() => {
    const wheelListenerOptions: AddEventListenerOptions = { passive: false, capture: true }
    const keyListenerOptions: AddEventListenerOptions = { capture: true }

    const preventBrowserZoom = (e: WheelEvent) => {
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault()
      }
    }

    const preventKeyboardZoom = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey) {
        if (e.key === '+' || e.key === '=' || e.key === '-' || e.key === '_' || e.key === '0') {
          e.preventDefault()
        }
      }
    }

    document.addEventListener('wheel', preventBrowserZoom, wheelListenerOptions)
    document.addEventListener('keydown', preventKeyboardZoom, keyListenerOptions)

    return () => {
      document.removeEventListener('wheel', preventBrowserZoom, wheelListenerOptions)
      document.removeEventListener('keydown', preventKeyboardZoom, keyListenerOptions)
    }
  }, [])

  useEffect(() => {
    const show = () => setShowToaster(true)
    window.addEventListener('freecut:ensure-toaster', show)
    return () => {
      window.removeEventListener('freecut:ensure-toaster', show)
    }
  }, [])

  const isTransmitWindow =
    typeof window !== 'undefined' && window.location.pathname === '/transmit'

  if (isTransmitWindow) {
    return (
      <ErrorBoundary level="app">
        <SecondMonitorTransmitView />
      </ErrorBoundary>
    )
  }

  return (
    <ErrorBoundary level="app">
      <TooltipProvider delayDuration={300}>
        <WorkspaceGate>
          <RouterProvider router={router} />
        </WorkspaceGate>
        <GlobalTooltip />
        {extensions.appOverlays?.map((Overlay, index) => <Overlay key={index} />)}
        {AppNotices ? <AppNotices /> : null}
        {showToaster && (
          <Suspense fallback={null}>
            <LazyToaster />
          </Suspense>
        )}
      </TooltipProvider>
    </ErrorBoundary>
  )
}
