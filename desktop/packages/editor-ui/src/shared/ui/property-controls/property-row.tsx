import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { cn } from '@/shared/ui/cn'

interface PropertyRowProps {
  label: string
  children: React.ReactNode
  tooltip?: string
  layout?: 'field' | 'inline' | 'stacked'
  className?: string
}

export function PropertyRow({
  label,
  children,
  tooltip,
  layout = 'field',
  className,
}: PropertyRowProps) {
  const stacked = layout === 'stacked'
  const isInline = layout === 'inline'
  const labelContent = (
    <span
      className={cn(
        'text-[11px] leading-tight text-muted-foreground',
        isInline ? 'min-w-0 flex-1' : 'break-words',
        layout === 'field' && 'w-[var(--property-label-width,92px)] shrink-0',
      )}
    >
      {label}
    </span>
  )

  return (
    <div className={cn(
      'flex min-w-0 min-h-[26px] py-0.5',
      stacked ? 'flex-col gap-1' : 'items-center justify-between gap-2',
      className,
    )}>
      {tooltip ? (
        <Tooltip>
          <TooltipTrigger asChild>{labelContent}</TooltipTrigger>
          <TooltipContent side="left" className="max-w-[200px]">
            {tooltip}
          </TooltipContent>
        </Tooltip>
      ) : (
        labelContent
      )}
      <div className={cn('flex items-center', isInline ? 'shrink-0 justify-end' : 'flex-1 min-w-0')}>
        {children}
      </div>
    </div>
  )
}
