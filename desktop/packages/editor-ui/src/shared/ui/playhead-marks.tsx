import { cn } from '@/shared/ui/cn'

type PlayheadHandle = 'none' | 'flag'

interface PlayheadMarksProps {
  handle?: PlayheadHandle
  pointer?: boolean
  bleedBottom?: boolean
  className?: string
  handleClassName?: string
  topOffsetPx?: number
}

export function PlayheadMarks({
  handle = 'flag',
  pointer = false,
  bleedBottom = false,
  className,
  handleClassName,
  topOffsetPx = 0,
}: PlayheadMarksProps) {
  return (
    <>
      <span
        data-playhead-mark="line"
        className={cn(
          'pointer-events-none absolute w-px -translate-x-1/2 bg-timeline-playhead shadow-[0_0_5px_rgba(255,140,58,0.65)]',
          bleedBottom ? '-bottom-px' : 'bottom-0',
          className,
        )}
        style={{ top: topOffsetPx }}
      />
      {handle === 'flag' && (
        <span
          data-playhead-mark="handle"
          className={cn(
            'pointer-events-none absolute left-0 block h-3 w-2 -translate-x-1/2 rounded-b-[2px] border border-timeline-playhead/60 bg-timeline-playhead shadow-[0_0_7px_rgba(255,140,58,0.55)]',
            handleClassName,
          )}
          style={{ top: topOffsetPx }}
        />
      )}
      {pointer && (
        <span
          className="pointer-events-none absolute left-0 h-0 w-0 -translate-x-1/2 border-x-[4px] border-t-[5px] border-x-transparent border-t-timeline-playhead"
          style={{ top: topOffsetPx + 12 }}
        />
      )}
    </>
  )
}
