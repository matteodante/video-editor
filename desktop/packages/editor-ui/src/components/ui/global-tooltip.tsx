import { useEffect, useRef, useState, useCallback } from 'react'

type TooltipSide = 'top' | 'bottom' | 'left' | 'right'

interface TooltipState {
  visible: boolean
  instant: boolean
  text: string
  x: number
  y: number
  side: TooltipSide
}

const INSTANT_WINDOW_MS = 300
const SHOW_DELAY_MS = 300

const transforms: Record<TooltipSide, string> = {
  top: 'translate(-50%, -100%)',
  bottom: 'translate(-50%, 0)',
  left: 'translate(-100%, -50%)',
  right: 'translate(0, -50%)',
}

const origins: Record<TooltipSide, string> = {
  top: 'bottom center',
  bottom: 'top center',
  left: 'right center',
  right: 'left center',
}

export function GlobalTooltip() {
  const [state, setState] = useState<TooltipState>({
    visible: false,
    instant: false,
    text: '',
    x: 0,
    y: 0,
    side: 'top',
  })
  const timeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const tooltipRef = useRef<HTMLDivElement>(null)
  const lastHiddenAtRef = useRef(0)

  const showTooltip = useCallback((element: HTMLElement, instant: boolean) => {
    const text = element.getAttribute('data-tooltip')
    if (!text) return

    const rect = element.getBoundingClientRect()
    const side = (element.getAttribute('data-tooltip-side') || 'top') as TooltipSide
    const sideOffset = 4

    let x: number
    let y: number

    switch (side) {
      case 'bottom':
        x = rect.left + rect.width / 2
        y = rect.bottom + sideOffset
        break
      case 'left':
        x = rect.left - sideOffset
        y = rect.top + rect.height / 2
        break
      case 'right':
        x = rect.right + sideOffset
        y = rect.top + rect.height / 2
        break
      case 'top':
      default:
        x = rect.left + rect.width / 2
        y = rect.top - sideOffset
        break
    }

    setState({ visible: true, instant, text, x, y, side })
  }, [])

  const hideTooltip = useCallback(() => {
    lastHiddenAtRef.current = Date.now()
    setState((s) => ({ ...s, visible: false, instant: false }))
  }, [])

  useEffect(() => {
    const handleMouseEnter = (e: MouseEvent) => {
      const eventTarget = e.target as Node
      if (!eventTarget || typeof (eventTarget as Element).closest !== 'function') {
        const parent = eventTarget?.parentElement
        if (!parent) return
        const target = parent.closest('[data-tooltip]') as HTMLElement
        if (!target) return

        if (timeoutRef.current) {
          clearTimeout(timeoutRef.current)
          timeoutRef.current = null
        }
        const instant = Date.now() - lastHiddenAtRef.current < INSTANT_WINDOW_MS
        timeoutRef.current = setTimeout(
          () => showTooltip(target, instant),
          instant ? 0 : SHOW_DELAY_MS,
        )
        return
      }

      const target = (eventTarget as Element).closest('[data-tooltip]') as HTMLElement
      if (!target) return

      if (e.relatedTarget instanceof Node && target.contains(e.relatedTarget)) return

      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current)
        timeoutRef.current = null
      }

      const instant = Date.now() - lastHiddenAtRef.current < INSTANT_WINDOW_MS
      timeoutRef.current = setTimeout(
        () => showTooltip(target, instant),
        instant ? 0 : SHOW_DELAY_MS,
      )
    }

    const handleMouseLeave = (e: MouseEvent) => {
      const eventTarget = e.target as Node
      const element =
        eventTarget?.nodeType === Node.ELEMENT_NODE
          ? (eventTarget as Element)
          : eventTarget?.parentElement

      const target = element?.closest('[data-tooltip]') as HTMLElement | null
      if (!target) return

      if (e.relatedTarget instanceof Node && target.contains(e.relatedTarget)) return

      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current)
        timeoutRef.current = null
      }

      hideTooltip()
    }

    const handleClick = (e: MouseEvent) => {
      const eventTarget = e.target as Node
      const element =
        eventTarget?.nodeType === Node.ELEMENT_NODE
          ? (eventTarget as Element)
          : eventTarget?.parentElement

      if (!element || !element.closest('[data-tooltip]')) return

      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current)
        timeoutRef.current = null
      }

      hideTooltip()
    }

    document.addEventListener('mouseenter', handleMouseEnter, true)
    document.addEventListener('mouseleave', handleMouseLeave, true)
    document.addEventListener('click', handleClick, true)

    return () => {
      document.removeEventListener('mouseenter', handleMouseEnter, true)
      document.removeEventListener('mouseleave', handleMouseLeave, true)
      document.removeEventListener('click', handleClick, true)
      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current)
      }
    }
  }, [showTooltip, hideTooltip])

  return (
    <div
      ref={tooltipRef}
      style={{
        position: 'fixed',
        left: state.x,
        top: state.y,
        transform: transforms[state.side],
        zIndex: 50,
        pointerEvents: 'none',
      }}
    >
      {/* Interruptible opacity+scale transition (not a one-shot keyframe) so
          moving between adjacent triggers retargets smoothly. Origin-aware scale
          gives a subtle directional feel without a separate slide. Subsequent
          hovers snap (duration 0) via the instant flag. */}
      <div
        role="tooltip"
        aria-hidden={!state.visible}
        data-visible={state.visible}
        className="overflow-hidden rounded-md bg-primary px-3 py-1.5 text-xs text-primary-foreground opacity-0 scale-[0.97] transition-[opacity,transform] ease-out-strong data-[visible=true]:opacity-100 data-[visible=true]:scale-100"
        style={{
          transformOrigin: origins[state.side],
          transitionDuration: state.instant ? '0ms' : '125ms',
        }}
      >
        {state.text}
      </div>
    </div>
  )
}
