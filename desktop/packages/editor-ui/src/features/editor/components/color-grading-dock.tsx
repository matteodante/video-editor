import { lazy, Suspense, memo, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from '@/components/ui/resizable'
import { useColorPlayheadAutoSelect } from '../hooks/use-color-playhead-auto-select'
import { InteractionLockRegion } from './interaction-lock-region'
import { ColorTimelineNavigator } from './color-timeline-navigator'
import { controlsOnlyStyle, usePreviewLayout } from './preview-layout'

const ColorGradePanel = lazy(() =>
  import('./properties-sidebar/color-grade-panel').then((panel) => ({ default: panel.ColorGradePanel })),
)

export const ColorGradingDock = memo(function ColorGradingDock({
  children, timelineVisible, locked,
}: {
  children: ReactNode
  timelineVisible: boolean
  locked: boolean
}) {
  const { t } = useTranslation()
  useColorPlayheadAutoSelect()
  const { controlsOnly } = usePreviewLayout()
  const container = useRef<HTMLDivElement>(null)
  const [minimum, setMinimum] = useState(34)
  useLayoutEffect(() => {
    const target = container.current
    if (!target || typeof ResizeObserver === 'undefined') return
    const resize = () => {
      // Keep space for the wheel controls as well as a usable viewer on small screens.
      const desired = 300 + (timelineVisible ? 118 : 0)
      setMinimum(Math.min(68, Math.ceil(100 * desired / Math.max(1, target.clientHeight))))
    }
    resize()
    const observer = new ResizeObserver(resize)
    observer.observe(target)
    return () => observer.disconnect()
  }, [timelineVisible])

  return (
    <div ref={container} className="min-w-0 flex-1 overflow-hidden">
      <ResizablePanelGroup direction="vertical" autoSaveId="editor:color-workspace-split">
        <ResizablePanel
          minSize={26}
          defaultSize={100 - Math.max(48, minimum)}
          style={controlsOnly ? controlsOnlyStyle : undefined}
        >
          <div
            className="flex h-full min-h-0 flex-col overflow-hidden"
            style={{ '--editor-preview-padding': '8px' } as React.CSSProperties}
          >
            {children}
          </div>
        </ResizablePanel>
        <ResizableHandle
          withHandle
          data-testid="color-workspace-divider"
          aria-label={t('editor.colorPanel.dockLabel')}
          disabled={controlsOnly || locked}
          className={controlsOnly ? 'hidden' : locked ? 'pointer-events-none opacity-60' : undefined}
        />
        <ResizablePanel minSize={minimum} defaultSize={Math.max(48, minimum)}>
          <div className="flex h-full min-h-0 flex-col overflow-y-auto">
            {timelineVisible && <ColorTimelineNavigator />}
            <InteractionLockRegion locked={locked} className="min-h-[296px] flex-1">
              <section
                className="panel-bg flex h-full flex-col border-t border-border"
                aria-label={t('editor.colorPanel.dockLabel')}
                data-testid="color-grading-dock"
              >
                <div className="min-h-0 flex-1 overflow-hidden p-1.5">
                  <Suspense fallback={<span role="status">{t('common.loading')}</span>}>
                    <ColorGradePanel layout="dock" />
                  </Suspense>
                </div>
              </section>
            </InteractionLockRegion>
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>
    </div>
  )
})
