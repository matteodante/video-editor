import { memo, useState, type ReactNode } from 'react'
import { ChevronDown } from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'

interface StageSectionProps {
  title: string
  hint?: string
  defaultOpen?: boolean
  children: ReactNode
}

export const StageSection = memo(function StageSection({
  title,
  hint,
  defaultOpen = true,
  children,
}: StageSectionProps) {
  const [open, setOpen] = useState(defaultOpen)
  return (
    <Collapsible open={open} onOpenChange={setOpen} className="flex flex-col gap-2">
      <CollapsibleTrigger className="group flex items-center justify-between gap-2 text-left">
        <span className="text-[10px] font-semibold uppercase tracking-[0.08em] text-muted-foreground">
          {title}
        </span>
        <ChevronDown
          className={cn(
            'h-3.5 w-3.5 shrink-0 text-muted-foreground/60 transition-transform',
            !open && '-rotate-90',
          )}
        />
      </CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-2">
        {hint && <p className="text-[10px] leading-snug text-muted-foreground/70">{hint}</p>}
        {children}
      </CollapsibleContent>
    </Collapsible>
  )
})
