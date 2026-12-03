import type { TextItem } from '@/types/timeline'
import type { ResolvedTransform } from '@/types/transform'
import { expandTextTransformToFitContent } from '@/features/preview/deps/composition-runtime'
import type { ItemPropertiesPreview } from '../stores/gizmo-store'

export function expandTextTransformForPreview(
  item: TextItem,
  transform: ResolvedTransform,
  previewProperties?: ItemPropertiesPreview,
): ResolvedTransform {
  return expandTextTransformToFitContent(item, transform, previewProperties)
}
