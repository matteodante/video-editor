import { cn } from '@/shared/ui/cn'

interface PropertyGroupHeaderProps {
  children: React.ReactNode
  className?: string
}

export function PropertyGroupHeader({ children, className }: PropertyGroupHeaderProps) {
  return (
    <div
      className={cn(
        'text-[10px] font-semibold uppercase tracking-[0.08em] text-muted-foreground',
        className,
      )}
    >
      {children}
    </div>
  )
}
