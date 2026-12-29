import { useEffect, useState } from 'react'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { ChevronRight, type LucideIcon } from 'lucide-react'
import { cn } from '@/shared/ui/cn'

interface PropertySectionProps {
  title: string
  icon?: LucideIcon
  defaultOpen?: boolean
  forceOpenKey?: string | null
  children: React.ReactNode
}

const openStateSubscribers = new Set<(open: boolean) => void>()

export function PropertySection({
  title,
  icon: Icon,
  defaultOpen = true,
  forceOpenKey = null,
  children,
}: PropertySectionProps) {
  const [open, setOpen] = useState(defaultOpen || Boolean(forceOpenKey))

  useEffect(() => {
    if (defaultOpen) setOpen(true)
  }, [defaultOpen])

  useEffect(() => {
    if (forceOpenKey) setOpen(true)
  }, [forceOpenKey])

  useEffect(() => {
    openStateSubscribers.add(setOpen)
    return () => {
      openStateSubscribers.delete(setOpen)
    }
  }, [])

  const setAllSectionsOpen = (next: boolean) => {
    for (const setSectionOpen of openStateSubscribers) setSectionOpen(next)
  }

  const handleTriggerClick = (event: React.MouseEvent<HTMLButtonElement>) => {
    if (!event.shiftKey) return
    event.preventDefault()
    setAllSectionsOpen(!open)
  }

  const handleTriggerKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (!event.shiftKey || event.repeat) return
    if (event.key !== 'Enter' && event.key !== ' ') return
    event.preventDefault()
    setAllSectionsOpen(!open)
  }

  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      <CollapsibleTrigger
        onClick={handleTriggerClick}
        onKeyDown={handleTriggerKeyDown}
        className="flex items-center gap-2 w-full py-1.5 hover:bg-secondary/50 rounded-md px-1.5 transition-colors"
      >
        <ChevronRight
          className={cn('w-3 h-3 text-muted-foreground transition-transform', open && 'rotate-90')}
        />
        {Icon && <Icon className="w-3 h-3 text-muted-foreground" />}
        <span className="text-xs font-medium text-muted-foreground">
          {title}
        </span>
      </CollapsibleTrigger>
      <CollapsibleContent className="pt-1 pb-2 space-y-1">{children}</CollapsibleContent>
    </Collapsible>
  )
}
