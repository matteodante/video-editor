import { createContext, useContext, type MouseEvent, type PropsWithChildren } from 'react'
import { useTranslation } from 'react-i18next'
import { TRACK_SECTION_DIVIDER_HEIGHT } from '@/features/timeline/constants'
import { cn } from '@/shared/ui/cn'

const TRACK_RESIZE_HANDLE_HEIGHT = 4
const TrackRowResizeInsetContext = createContext<number>(0)

export function useTrackRowResizeInset(): number {
  return useContext(TrackRowResizeInsetContext)
}

interface TrackRowFrameProps extends PropsWithChildren {
  className?: string
  onResizeMouseDown?: (event: MouseEvent<HTMLButtonElement>) => void
  onResizeDoubleClick?: (event: MouseEvent<HTMLButtonElement>) => void
  resizeHandleLabel?: string
  resizeHandlePosition?: 'top' | 'bottom'
}

interface TrackRowFrameBaseProps extends TrackRowFrameProps {
  dividers: 'bottom' | 'top-and-bottom'
}

interface TrackSectionDividerProps {
  className?: string
  onMouseDown?: (event: MouseEvent<HTMLButtonElement>) => void
}

function TrackRowFrameBase({
  children,
  className,
  onResizeMouseDown,
  onResizeDoubleClick,
  resizeHandleLabel,
  resizeHandlePosition = 'bottom',
  dividers,
}: TrackRowFrameBaseProps) {
  const { t } = useTranslation()
  const hasTopDivider = dividers === 'top-and-bottom'
  const hasResizeHandle = Boolean(onResizeMouseDown)
  const resizeHandle = hasResizeHandle ? (
    <button
      type="button"
      tabIndex={-1}
      className="relative z-30 h-[4px] w-full shrink-0 cursor-row-resize bg-transparent transition-colors hover:bg-primary/30 focus-visible:outline-none"
      aria-label={resizeHandleLabel ?? t('timeline.trackRow.resizeTrackHeight')}
      onMouseDown={onResizeMouseDown}
      onDoubleClick={onResizeDoubleClick}
    />
  ) : null

  return (
    <div className={cn('relative', hasResizeHandle && 'flex flex-col', className)}>
      {hasTopDivider && (
        <div
          aria-hidden="true"
          data-testid="track-row-top-divider"
          className="pointer-events-none absolute inset-x-0 top-0 h-px bg-border"
        />
      )}
      {resizeHandlePosition === 'top' && resizeHandle}
      {hasResizeHandle ? (
        <TrackRowResizeInsetContext.Provider value={TRACK_RESIZE_HANDLE_HEIGHT}>
          {children}
        </TrackRowResizeInsetContext.Provider>
      ) : (
        children
      )}
      {resizeHandlePosition === 'bottom' && resizeHandle}
      <div
        aria-hidden="true"
        data-testid="track-row-divider"
        className="pointer-events-none absolute inset-x-0 bottom-0 h-px bg-border"
      />
    </div>
  )
}

export function TrackRowFrame(props: TrackRowFrameProps) {
  return <TrackRowFrameBase {...props} dividers="bottom" />
}

export function FirstTrackRowFrame(props: TrackRowFrameProps) {
  return <TrackRowFrameBase {...props} dividers="top-and-bottom" />
}

export function TrackSectionDivider({ className, onMouseDown }: TrackSectionDividerProps) {
  const { t } = useTranslation()
  return (
    <div
      className={cn('relative', className)}
      style={{ height: `${TRACK_SECTION_DIVIDER_HEIGHT}px` }}
    >
      <div
        aria-hidden="true"
        data-testid="track-row-section-divider"
        className="pointer-events-none absolute inset-0 z-30"
      >
        <div className="absolute inset-x-0 top-1/2 h-px -translate-y-1/2 bg-border/80 shadow-[0_1px_0_rgba(255,255,255,0.15)]" />
      </div>
      {onMouseDown && (
        <button
          type="button"
          data-track-section-divider="true"
          className="absolute inset-0 z-40 cursor-row-resize bg-transparent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/60"
          aria-label={t('timeline.trackRow.resizeSections')}
          onMouseDown={onMouseDown}
        />
      )}
    </div>
  )
}
