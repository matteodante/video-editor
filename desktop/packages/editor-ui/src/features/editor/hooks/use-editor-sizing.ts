import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { ImperativePanelHandle } from 'react-resizable-panels'
import { fitEditorPanels, timelineBounds, type EditorDockMode } from '@/config/editor-layout'
import { useWorkspacesStore } from '@/features/workspaces'
import { useEditorStore } from '@/shared/state/editor'

export function useEditorSizing(mode: EditorDockMode, timeline: boolean) {
  const layout = useWorkspacesStore((s) => s.getActiveLayout())
  const mainRef = useRef<HTMLDivElement>(null)
  const [area, setArea] = useState({ width: window.innerWidth, height: window.innerHeight })
  useLayoutEffect(() => {
    const main = mainRef.current!
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setArea({ width: entry.contentRect.width, height: entry.contentRect.height })
    })
    observer.observe(main)
    return () => observer.disconnect()
  }, [])

  const left = useEditorStore((s) => s.leftSidebarOpen)
  const right = useEditorStore((s) => s.rightSidebarOpen)
  const leftWidth = useEditorStore((s) => s.sidebarWidth)
  const rightWidth = useEditorStore((s) => s.rightSidebarWidth)
  const mediaFull = useEditorStore((s) => s.mediaFullColumn)
  const propertiesFull = useEditorStore((s) => s.propertiesFullColumn)
  const workspace = useWorkspacesStore((s) => s.activeWorkspaceId)
  const [priority, setPriority] = useState<'media' | 'properties' | null>(null)
  const panels = useMemo(() => fitEditorPanels(area.width, {
    left: layout.hiddenPanels.includes('media') ? 0 : layout.sizes.leftWidth,
    right: layout.hiddenPanels.includes('properties') ? 0 : layout.sizes.rightWidth,
    mediaFull, propertiesFull,
  }, mode, priority), [area.width, layout, mediaFull, propertiesFull, mode, priority])

  const last = useRef<{ workspace: string; layout: typeof layout; panels: typeof panels } | null>(null)
  useLayoutEffect(() => {
    const ws = useWorkspacesStore.getState()
    const previous = last.current
    if (previous?.workspace !== workspace) {
      setPriority(null)
    } else if (previous.layout !== layout) {
      if (previous.layout.hiddenPanels.includes('media') && !layout.hiddenPanels.includes('media')) {
        setPriority('media')
      } else if (previous.layout.hiddenPanels.includes('properties') && !layout.hiddenPanels.includes('properties')) {
        setPriority('properties')
      }
    } else {
      const shown = previous.panels
      if (shown.leftSidebarOpen !== left || shown.rightSidebarOpen !== right) {
        const panel = shown.leftSidebarOpen !== left ? 'media' : 'properties'
        const open = panel === 'media' ? left : right
        setPriority(open ? panel : null)
        if (layout.hiddenPanels.includes(panel) === open) {
          ws.togglePanel(panel)
          return
        }
      }
      if (shown.sidebarWidth !== leftWidth || shown.rightSidebarWidth !== rightWidth) {
        const resizingMedia = shown.sidebarWidth !== leftWidth
        setPriority(resizingMedia ? 'media' : 'properties')
        ws.setZoneSizes(resizingMedia ? { leftWidth } : { rightWidth })
        return
      }
    }
    const { leftSidebarOpen, rightSidebarOpen } = panels
    const sidebarWidth = leftSidebarOpen ? panels.sidebarWidth : layout.sizes.leftWidth
    const rightSidebarWidth = rightSidebarOpen ? panels.rightSidebarWidth : layout.sizes.rightWidth
    last.current = { workspace, layout, panels: { ...panels, sidebarWidth, rightSidebarWidth } }
    if (left !== leftSidebarOpen || right !== rightSidebarOpen ||
        leftWidth !== sidebarWidth || rightWidth !== rightSidebarWidth) {
      useEditorStore.getState().syncSidebarLayout({
        leftSidebarOpen, rightSidebarOpen, sidebarWidth, rightSidebarWidth,
      })
    }
  }, [workspace, layout, panels, left, right, leftWidth, rightWidth])

  const timelineRef = useRef<ImperativePanelHandle>(null)
  const bounds = timelineBounds(area.height, layout.sizes.bottomPercent)
  useLayoutEffect(() => {
    if (timeline) timelineRef.current?.resize(bounds.size)
  }, [timeline, workspace, bounds.size])
  function saveSplit() {
    const size = timelineRef.current?.getSize()
    if (size != null && Math.round(size) !== bounds.size) {
      useWorkspacesStore.getState().setZoneSizes({ bottomPercent: size })
    }
  }

  return { mainRef, panels, timelineRef, bounds, saveSplit }
}
