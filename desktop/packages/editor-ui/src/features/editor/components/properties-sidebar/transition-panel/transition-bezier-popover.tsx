import { useCallback, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { EasingCurveEditor } from '@/features/editor/deps/keyframes'
import { cn } from '@/shared/ui/cn'
import type { BezierControlPoints } from '@/types/keyframe'
import type { TransitionTiming } from '@/types/transition'

const DEFAULT_CUSTOM_BEZIER: BezierControlPoints = {
  x1: 0.42,
  y1: 0,
  x2: 0.58,
  y2: 1,
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value))
}

export function clampTransitionBezier(bezier: BezierControlPoints): BezierControlPoints {
  return {
    x1: Math.round(clamp(bezier.x1, 0, 1) * 1000) / 1000,
    y1: Math.round(clamp(bezier.y1, -1, 2) * 1000) / 1000,
    x2: Math.round(clamp(bezier.x2, 0, 1) * 1000) / 1000,
    y2: Math.round(clamp(bezier.y2, -1, 2) * 1000) / 1000,
  }
}

export function createTransitionBezierDraftController(
  onCommit: (bezier: BezierControlPoints) => void,
) {
  let draft: BezierControlPoints | null = null
  return {
    getDraft: () => draft,
    edit(next: BezierControlPoints, commit: boolean): BezierControlPoints | null {
      const clamped = clampTransitionBezier(next)
      if (commit) {
        draft = null
        onCommit(clamped)
      } else {
        draft = clamped
      }
      return draft
    },
    flush(): boolean {
      if (!draft) return false
      const pending = draft
      draft = null
      onCommit(pending)
      return true
    },
  }
}

interface TransitionBezierPopoverProps {
  timing: TransitionTiming
  bezierPoints?: BezierControlPoints
  onChangeBezier: (bezier: BezierControlPoints) => void
}

export function TransitionBezierPopover({
  timing,
  bezierPoints,
  onChangeBezier,
}: TransitionBezierPopoverProps) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState<BezierControlPoints | null>(null)
  const onChangeRef = useRef(onChangeBezier)
  onChangeRef.current = onChangeBezier
  const controllerRef = useRef<ReturnType<typeof createTransitionBezierDraftController> | null>(null)
  if (!controllerRef.current) {
    controllerRef.current = createTransitionBezierDraftController((next) => onChangeRef.current(next))
  }
  const isCustom = timing === 'cubic-bezier'
  const effective = draft ?? bezierPoints ?? DEFAULT_CUSTOM_BEZIER

  const flushDraft = useCallback(() => {
    if (controllerRef.current?.flush()) {
      setDraft(null)
    }
  }, [])

  const handleOpenChange = useCallback(
    (nextOpen: boolean) => {
      setOpen(nextOpen)
      if (!nextOpen) {
        controllerRef.current?.flush()
        setDraft(null)
        return
      }
      if (!isCustom) {
        onChangeBezier(clampTransitionBezier(bezierPoints ?? DEFAULT_CUSTOM_BEZIER))
      }
    },
    [bezierPoints, isCustom, onChangeBezier],
  )

  const handleBezierEdit = useCallback((next: BezierControlPoints, commit: boolean) => {
    const nextDraft = controllerRef.current?.edit(next, commit) ?? null
    setDraft(nextDraft)
  }, [])

  return (
    <Popover open={open} onOpenChange={handleOpenChange}>
      <PopoverTrigger asChild>
        <button
          type="button"
          data-testid="transition-ease-custom"
          aria-pressed={isCustom}
          className={cn(
            'px-1.5 py-1 text-[11px] rounded transition-colors',
            isCustom
              ? 'bg-background text-foreground shadow-sm'
              : 'text-muted-foreground hover:text-foreground',
          )}
        >
          {t('editor.transitionPanel.easeCustom')}
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        side="left"
        collisionPadding={{ top: 52, right: 12, bottom: 12, left: 12 }}
        className="w-[480px] max-w-[calc(100vw-24px)] bg-popover p-3"
        data-testid="transition-bezier-popover"
      >
        <div className="mb-2 flex items-center justify-between text-xs">
          <span className="font-medium text-foreground">
            {t('editor.transitionPanel.customCurveTitle')}
          </span>
          <span className="font-mono text-[10px] text-muted-foreground tabular-nums">
            ({effective.x1.toFixed(2)}, {effective.y1.toFixed(2)}, {effective.x2.toFixed(2)},{' '}
            {effective.y2.toFixed(2)})
          </span>
        </div>
        <EasingCurveEditor
          easing="cubic-bezier"
          config={{ type: 'cubic-bezier', bezier: effective }}
          onChangeBezier={handleBezierEdit}
          onChangeSpring={() => {}}
          onDragEnd={flushDraft}
        />
      </PopoverContent>
    </Popover>
  )
}
