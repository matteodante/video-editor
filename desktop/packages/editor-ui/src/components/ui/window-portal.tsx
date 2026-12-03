import { useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'

export interface WindowPortalProps {
  children: ReactNode
  title: string
  width?: number
  height?: number
  storageKey?: string
  externalWindow?: Window | null
  onBlocked?: () => void
  autoHeight?: boolean
  onClose: () => void
}

interface WindowPosition {
  left: number
  top: number
}

function loadPosition(
  key: string,
  fallback: WindowPosition,
  winWidth: number,
  winHeight: number,
): WindowPosition {
  try {
    const raw = localStorage.getItem(key)
    if (!raw) return fallback
    const parsed = JSON.parse(raw) as Partial<WindowPosition>
    if (typeof parsed.left === 'number' && typeof parsed.top === 'number') {
      const sw = window.screen.availWidth
      const sh = window.screen.availHeight
      return {
        left: Math.max(0, Math.min(parsed.left, sw - winWidth)),
        top: Math.max(0, Math.min(parsed.top, sh - winHeight)),
      }
    }
  } catch {
    // ignore
  }
  return fallback
}

function savePosition(key: string, pos: WindowPosition): void {
  try {
    localStorage.setItem(key, JSON.stringify(pos))
  } catch {
    // ignore
  }
}

function copyStyles(sourceDoc: Document, targetDoc: Document): void {
  for (const link of Array.from(sourceDoc.querySelectorAll('link[rel="stylesheet"]'))) {
    const clone = targetDoc.createElement('link')
    clone.rel = 'stylesheet'
    clone.href = (link as HTMLLinkElement).href
    targetDoc.head.appendChild(clone)
  }

  for (const style of Array.from(sourceDoc.querySelectorAll('style'))) {
    const clone = targetDoc.createElement('style')
    clone.textContent = style.textContent
    targetDoc.head.appendChild(clone)
  }

  const rootStyles = sourceDoc.documentElement.getAttribute('style')
  if (rootStyles) {
    targetDoc.documentElement.setAttribute('style', rootStyles)
  }

  const rootClasses = sourceDoc.documentElement.className
  if (rootClasses) {
    targetDoc.documentElement.className = rootClasses
  }

  const bodyStyles = sourceDoc.body.getAttribute('style')
  if (bodyStyles) {
    targetDoc.body.setAttribute('style', bodyStyles)
  }
}

export function WindowPortal({
  children,
  title,
  width = 400,
  height = 500,
  storageKey,
  externalWindow: providedExternalWindow = null,
  autoHeight = false,
  onBlocked,
  onClose,
}: WindowPortalProps) {
  const [container, setContainer] = useState<HTMLDivElement | null>(null)
  const externalWindowRef = useRef<Window | null>(null)
  const onCloseRef = useRef(onClose)
  onCloseRef.current = onClose
  const onBlockedRef = useRef(onBlocked)
  onBlockedRef.current = onBlocked
  const mountedRef = useRef(true)

  useEffect(() => {
    const externalWindow = externalWindowRef.current
    if (!externalWindow || externalWindow.closed) return
    externalWindow.document.title = title
  }, [title])

  useEffect(() => {
    mountedRef.current = true

    const defaultPos: WindowPosition = {
      left: window.screenX + 100,
      top: window.screenY + 100,
    }
    const pos = storageKey ? loadPosition(storageKey, defaultPos, width, height) : defaultPos

    let externalWindow = providedExternalWindow ?? externalWindowRef.current
    if (!(externalWindow && !externalWindow.closed)) {
      const features = [
        `width=${width}`,
        `height=${height}`,
        `left=${pos.left}`,
        `top=${pos.top}`,
        'menubar=no',
        'toolbar=no',
        'location=no',
        'status=no',
      ].join(',')

      externalWindow = window.open('', '', features)
      if (!externalWindow) {
        ;(onBlockedRef.current ?? onCloseRef.current)()
        return
      }
    }

    externalWindowRef.current = externalWindow
    externalWindow.document.title = title
    externalWindow.document.body.style.margin = '0'
    externalWindow.document.body.style.padding = '0'
    externalWindow.document.body.style.overflow = 'hidden'

    if (!externalWindow.document.getElementById('window-portal-style-marker')) {
      copyStyles(document, externalWindow.document)
      const styleMarker = externalWindow.document.createElement('meta')
      styleMarker.id = 'window-portal-style-marker'
      externalWindow.document.head.appendChild(styleMarker)
    }

    let root = externalWindow.document.getElementById('window-portal-root') as HTMLDivElement | null
    if (!root) {
      root = externalWindow.document.createElement('div')
      root.id = 'window-portal-root'
      root.style.width = '100vw'
      root.style.height = autoHeight ? 'auto' : '100vh'
      root.style.overflow = 'hidden'
      externalWindow.document.body.appendChild(root)
    }
    setContainer(root)

    try {
      const chromeW = Math.max(0, externalWindow.outerWidth - externalWindow.innerWidth)
      const chromeH = Math.max(0, externalWindow.outerHeight - externalWindow.innerHeight)
      externalWindow.resizeTo(
        width + chromeW,
        autoHeight ? externalWindow.outerHeight : height + chromeH,
      )
      externalWindow.moveTo(pos.left, pos.top)
    } catch {
      // ignore
    }

    const win = externalWindow

    const persistPosition = () => {
      if (!storageKey || !win || win.closed) return
      savePosition(storageKey, { left: win.screenX, top: win.screenY })
    }

    const handleUnload = () => {
      persistPosition()
      externalWindowRef.current = null
      setContainer(null)
      onCloseRef.current()
    }

    const handleParentUnload = () => {
      if (!win.closed) win.close()
    }

    win.addEventListener('beforeunload', handleUnload)
    window.addEventListener('beforeunload', handleParentUnload)

    let cancelled = false
    if (autoHeight && root) {
      const rootEl = root
      const fitWindowToContent = () => {
        if (cancelled || win.closed) return
        const contentHeight = rootEl.scrollHeight
        if (contentHeight > 0) {
          const chromeHeight = Math.max(0, win.outerHeight - win.innerHeight)
          win.resizeTo(win.outerWidth, contentHeight + chromeHeight)
        }
      }
      const links = Array.from(win.document.querySelectorAll('link[rel="stylesheet"]'))
      const pending = links.filter((link) => !(link as HTMLLinkElement).sheet)
      if (pending.length === 0) {
        setTimeout(fitWindowToContent, 50)
      } else {
        let remaining = pending.length
        const onDone = () => {
          remaining--
          if (remaining <= 0) {
            setTimeout(fitWindowToContent, 50)
          }
        }
        for (const link of pending) {
          link.addEventListener('load', onDone)
          link.addEventListener('error', onDone)
        }
      }
    }

    let resizeObserver: ResizeObserver | undefined
    if (autoHeight && root) {
      const rootEl = root
      resizeObserver = new ResizeObserver(() => {
        if (cancelled || win.closed) return
        const contentHeight = rootEl.scrollHeight
        if (contentHeight > 0) {
          const chromeHeight = Math.max(0, win.outerHeight - win.innerHeight)
          win.resizeTo(win.outerWidth, contentHeight + chromeHeight)
        }
      })
      resizeObserver.observe(rootEl)
    }

    return () => {
      mountedRef.current = false
      cancelled = true
      resizeObserver?.disconnect()
      win.removeEventListener('beforeunload', handleUnload)
      window.removeEventListener('beforeunload', handleParentUnload)
      persistPosition()
      setTimeout(() => {
        if (!mountedRef.current && !win.closed) {
          win.close()
          externalWindowRef.current = null
        }
      }, 50)
    }
  }, [autoHeight, height, providedExternalWindow, storageKey, title, width])

  if (!container) return null
  return createPortal(children, container)
}
