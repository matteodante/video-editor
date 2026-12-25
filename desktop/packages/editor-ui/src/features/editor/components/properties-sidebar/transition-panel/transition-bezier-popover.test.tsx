import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import {
  clampTransitionBezier,
  createTransitionBezierDraftController,
  TransitionBezierPopover,
} from './transition-bezier-popover'

const capturedEditorCalls: Array<Record<string, unknown>> = []
const capturedPopoverCalls: Array<Record<string, unknown>> = []

vi.mock('@/components/ui/popover', () => ({
  Popover: ({ children }: { children: React.ReactNode }) => children,
  PopoverTrigger: ({ children }: { children: React.ReactNode }) => children,
  PopoverContent: ({
    children,
    ...rest
  }: { children: React.ReactNode } & Record<string, unknown>) => {
    capturedPopoverCalls.push(rest)
    return children
  },
}))

vi.mock('@/features/editor/deps/keyframes', () => ({
  EasingCurveEditor: (props: Record<string, unknown>) => {
    capturedEditorCalls.push(props)
    return null
  },
}))

describe('TransitionBezierPopover', () => {
  it('commits dragged slider values on drag end and flushes pending drafts on close', () => {
    const commits: Array<{ x1: number; y1: number; x2: number; y2: number }> = []
    const controller = createTransitionBezierDraftController((bezier) => commits.push(bezier))

    // Dragging x1 emits live updates (commit = false) without committing each frame.
    controller.edit({ x1: 0.25, y1: 0, x2: 0.58, y2: 1 }, false)
    controller.edit({ x1: 0.72, y1: 0.15, x2: 0.58, y2: 1 }, false)
    expect(commits).toEqual([])
    expect(controller.getDraft()).toEqual({ x1: 0.72, y1: 0.15, x2: 0.58, y2: 1 })

    // Releasing the drag invokes flush (wired to EasingCurveEditor.onDragEnd) once.
    expect(controller.flush()).toBe(true)
    expect(commits).toEqual([{ x1: 0.72, y1: 0.15, x2: 0.58, y2: 1 }])
    expect(controller.getDraft()).toBeNull()
    expect(controller.flush()).toBe(false)

    // Pending draft on close also flushes instead of silently discarding.
    controller.edit({ x1: 1.5, y1: -2, x2: -0.2, y2: 3 }, false)
    expect(controller.flush()).toBe(true)
    expect(commits).toHaveLength(2)
    expect(commits[1]).toEqual(clampTransitionBezier({ x1: 1.5, y1: -2, x2: -0.2, y2: 3 }))
  })

  it('wires onDragEnd to EasingCurveEditor and positions popover clear of the top toolbar', () => {
    capturedEditorCalls.length = 0
    capturedPopoverCalls.length = 0
    renderToStaticMarkup(
      <TransitionBezierPopover
        timing="cubic-bezier"
        bezierPoints={{ x1: 0.42, y1: 0, x2: 0.58, y2: 1 }}
        onChangeBezier={() => {}}
      />,
    )

    const editorProps = capturedEditorCalls.at(-1)
    const popoverProps = capturedPopoverCalls.at(-1)
    expect(typeof editorProps?.onDragEnd).toBe('function')
    expect(popoverProps?.side).toBe('left')
    expect(popoverProps?.align).toBe('start')
    expect(popoverProps?.collisionPadding).toEqual({
      top: 52,
      right: 12,
      bottom: 12,
      left: 12,
    })
    expect(String(popoverProps?.className)).toContain('w-[480px]')
    expect(String(popoverProps?.className)).toContain('bg-popover')
  })
})
