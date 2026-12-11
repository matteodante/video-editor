import { lazy, memo, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Diamond, Palette, Sparkles } from 'lucide-react'
import { useShallow } from 'zustand/react/shallow'
import { useSelectionStore } from '@/shared/state/selection'
import { useItemsStore } from '@/features/editor/deps/timeline-store'
import { KeyframeGraphPanel } from '@/features/editor/deps/timeline-keyframe-ui'
import { addAdjustmentLayer } from '@/features/editor/utils/add-adjustment-layer'
import { cn } from '@/shared/ui/cn'
import type { TimelineItem } from '@/types/timeline'

const LazyColorGradeSection = lazy(() =>
  import('@/features/editor/deps/effects-contract').then((module) => ({
    default: module.ColorGradeSection,
  })),
)
const LazyEffectsSection = lazy(() =>
  import('@/features/editor/deps/effects-contract').then((module) => ({
    default: module.EffectsSection,
  })),
)

const COLOR_PANEL_EFFECT_TYPES = ['gpu-color-wheels', 'gpu-curves'] as const
const COLOR_KEYFRAME_VISIBLE_GROUPS = ['effects'] as const
const COMPACT_DOCK_BREAKPOINT_PX = 1520
const COLOR_KEYFRAME_COLUMN_MIN_PX = 156
const COLOR_KEYFRAME_COLUMN_MAX_PX = 200

type CompactDockRightTab = 'effects' | 'keyframes'

interface ColorGradePanelProps {
  layout?: 'sidebar' | 'dock'
}

export const ColorGradePanel = memo(function ColorGradePanel({
  layout = 'sidebar',
}: ColorGradePanelProps) {
  const { t } = useTranslation()
  const dockRef = useRef<HTMLDivElement>(null)
  const [dockWidth, setDockWidth] = useState<number>(() =>
    typeof window !== 'undefined' ? window.innerWidth : 1440,
  )
  const [compactRightTab, setCompactRightTab] = useState<CompactDockRightTab>('keyframes')
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const visualItems = useItemsStore(
    useShallow(
      useCallback(
        (s) => {
          const items: TimelineItem[] = []
          for (const itemId of selectedItemIds) {
            const item = s.itemById[itemId]
            if (item && item.type !== 'audio') {
              items.push(item)
            }
          }
          return items
        },
        [selectedItemIds],
      ),
    ),
  )

  useEffect(() => {
    if (layout !== 'dock') return
    const el = dockRef.current
    if (!el) return
    const updateWidth = () => {
      const next = Math.round(el.clientWidth)
      if (next > 0) setDockWidth(next)
    }
    updateWidth()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(updateWidth)
    observer.observe(el)
    return () => observer.disconnect()
  }, [layout])

  const handleCreateAdjustmentLayer = useCallback(() => {
    addAdjustmentLayer(undefined, t('editor.colorPanel.adjustmentLayerLabel'))
  }, [t])
  const handleKeepKeyframesOpen = useCallback(() => {
  }, [])

  const hasVisualSelection = useMemo(() => visualItems.length > 0, [visualItems])

  if (!hasVisualSelection) {
    return (
      <div className="flex h-full min-h-[10rem] flex-col items-center justify-center gap-2 px-4 py-6 text-center">
        <Palette className="h-6 w-6 text-muted-foreground" aria-hidden="true" />
        <p className="text-xs text-muted-foreground">{t('editor.colorPanel.emptyState')}</p>
      </div>
    )
  }

  const sectionClassName = layout === 'dock' ? 'min-h-0 min-w-0 overflow-hidden' : undefined

  if (layout === 'dock') {
    const isCompactDock = dockWidth < COMPACT_DOCK_BREAKPOINT_PX
    const keyframeColumnWidth = Math.round(
      Math.max(
        COLOR_KEYFRAME_COLUMN_MIN_PX,
        Math.min(
          COLOR_KEYFRAME_COLUMN_MAX_PX,
          Math.floor(dockWidth * (isCompactDock ? 0.13 : 0.105)),
        ),
      ),
    )

    if (isCompactDock) {
      return (
        <div
          ref={dockRef}
          className="grid h-full min-h-0 min-w-0 grid-cols-[minmax(0,11fr)_minmax(0,9fr)] gap-2 overflow-hidden"
        >
          <Suspense fallback={null}>
            <div className={sectionClassName}>
              <LazyColorGradeSection
                items={visualItems}
                layout={layout}
                onCreateAdjustmentLayer={handleCreateAdjustmentLayer}
              />
            </div>
            <div className="flex min-h-0 min-w-0 flex-col overflow-hidden rounded-[3px] border border-border/70 bg-background/35">
              <div
                className="flex h-7 shrink-0 items-center gap-1 border-b border-border/70 bg-secondary/20 px-1.5"
                role="tablist"
                aria-label={t('editor.colorPanel.dockLabel')}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={compactRightTab === 'effects'}
                  data-testid="color-dock-tab-effects"
                  onClick={() => setCompactRightTab('effects')}
                  className={cn(
                    'inline-flex h-5 items-center gap-1 rounded-sm px-2 text-[11px] font-medium transition-colors',
                    compactRightTab === 'effects'
                      ? 'bg-primary text-primary-foreground'
                      : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
                  )}
                >
                  <Sparkles className="h-3 w-3 shrink-0" />
                  <span className="truncate">{t('effects.section.title')}</span>
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={compactRightTab === 'keyframes'}
                  data-testid="color-dock-tab-keyframes"
                  onClick={() => setCompactRightTab('keyframes')}
                  className={cn(
                    'inline-flex h-5 items-center gap-1 rounded-sm px-2 text-[11px] font-medium transition-colors',
                    compactRightTab === 'keyframes'
                      ? 'bg-primary text-primary-foreground'
                      : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
                  )}
                >
                  <Diamond className="h-3 w-3 shrink-0" />
                  <span className="truncate">{t('timeline.keyframeEditor.legend.colorsHeading')}</span>
                </button>
              </div>
              {compactRightTab === 'effects' ? (
                <div className="min-h-0 min-w-0 flex-1 overflow-hidden">
                  <LazyEffectsSection
                    items={visualItems}
                    hiddenGpuEffectTypes={COLOR_PANEL_EFFECT_TYPES}
                    layout="dock"
                  />
                </div>
              ) : (
                <div
                  className="min-h-0 min-w-0 flex-1 overflow-hidden"
                  data-testid="color-keyframes-lane"
                >
                  <KeyframeGraphPanel
                    isOpen={true}
                    placement="side"
                    showCloseButton={false}
                    onClose={handleKeepKeyframesOpen}
                    initialVisibleGroupIds={COLOR_KEYFRAME_VISIBLE_GROUPS}
                    propertyColumnWidth={keyframeColumnWidth}
                  />
                </div>
              )}
            </div>
          </Suspense>
        </div>
      )
    }

    return (
      <div
        ref={dockRef}
        className="grid h-full min-h-0 min-w-0 grid-cols-[minmax(0,10fr)_minmax(0,3fr)_minmax(0,7fr)] gap-2 overflow-hidden"
      >
        <Suspense fallback={null}>
          <div className={sectionClassName}>
            <LazyColorGradeSection
              items={visualItems}
              layout={layout}
              onCreateAdjustmentLayer={handleCreateAdjustmentLayer}
            />
          </div>
          <div className="min-h-0 min-w-0 overflow-hidden rounded-[3px] border border-border/70 bg-background/35">
            <LazyEffectsSection
              items={visualItems}
              hiddenGpuEffectTypes={COLOR_PANEL_EFFECT_TYPES}
              layout="dock"
            />
          </div>
          <div
            className="min-h-0 min-w-0 overflow-hidden rounded-[3px] border border-border/70 bg-background/35"
            data-testid="color-keyframes-lane"
          >
            <KeyframeGraphPanel
              isOpen={true}
              placement="side"
              showCloseButton={false}
              onClose={handleKeepKeyframesOpen}
              initialVisibleGroupIds={COLOR_KEYFRAME_VISIBLE_GROUPS}
              propertyColumnWidth={keyframeColumnWidth}
            />
          </div>
        </Suspense>
      </div>
    )
  }

  return (
    <div className="space-y-3">
      <Suspense fallback={null}>
        <div className={sectionClassName}>
          <LazyColorGradeSection
            items={visualItems}
            layout={layout}
            onCreateAdjustmentLayer={handleCreateAdjustmentLayer}
          />
        </div>
        <div className={sectionClassName}>
          <LazyEffectsSection items={visualItems} hiddenGpuEffectTypes={COLOR_PANEL_EFFECT_TYPES} />
        </div>
      </Suspense>
    </div>
  )
})
