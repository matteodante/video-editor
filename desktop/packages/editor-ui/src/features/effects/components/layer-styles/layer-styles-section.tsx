import { memo, useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { Layers, Plus } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { PropertySection } from '@/shared/ui/property-controls'
import { useThrottledFrame } from '@/features/effects/deps/preview-contract'
import { addLayerStyle, useKeyframesStore } from '@/features/effects/deps/timeline-contract'
import { LAYER_STYLE_KIND_LABELS } from '@/types/layer-style'
import type { TimelineItem } from '@/types/timeline'
import { getAbsentLayerStyleKinds } from '../../utils/layer-style-edits'
import { getLayerStyleTarget } from '../../utils/layer-style-target'
import { LayerStylePanel } from './layer-style-panel'

/** Layer Styles for a single selected visual clip: one panel per style, at most one per kind. */
export const LayerStylesSection = memo(function LayerStylesSection({
  items,
}: {
  items: TimelineItem[]
}) {
  const { t } = useTranslation()
  const item = getLayerStyleTarget(items)
  const itemId = item?.id ?? null
  const currentFrame = useThrottledFrame()
  const itemKeyframes = useKeyframesStore(
    useCallback((state) => (itemId ? (state.keyframesByItemId[itemId] ?? null) : null), [itemId]),
  )

  if (!item) return null

  const styles = item.layerStyles ?? []
  const absentKinds = getAbsentLayerStyleKinds(styles)

  return (
    <PropertySection title={t('layerStyles.title')} icon={Layers} defaultOpen={true}>
      {absentKinds.length > 0 ? (
        <div className="flex justify-end px-2">
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="outline" size="sm" className="h-6 gap-1 px-2 text-xs">
                <Plus className="h-3 w-3" />
                {t('layerStyles.add')}
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {absentKinds.map((kind) => (
                <DropdownMenuItem
                  key={kind}
                  className="text-xs"
                  onSelect={() => addLayerStyle(item.id, kind)}
                >
                  {t(`layerStyles.kinds.${kind}`, { defaultValue: LAYER_STYLE_KIND_LABELS[kind] })}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      ) : null}

      <div className="space-y-1">
        {styles.map((style) => (
          <LayerStylePanel
            key={style.id}
            item={item}
            style={style}
            itemKeyframes={itemKeyframes}
            currentFrame={currentFrame}
          />
        ))}
      </div>

      {styles.length === 0 ? (
        <div className="px-2 py-3 text-xs text-muted-foreground text-center">
          {t('layerStyles.empty')}
        </div>
      ) : null}
    </PropertySection>
  )
})
