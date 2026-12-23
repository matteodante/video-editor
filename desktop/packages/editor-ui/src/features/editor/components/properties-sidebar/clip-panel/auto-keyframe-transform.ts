import type { TransformProperties } from '@/types/transform'
import type { AutoKeyframeOperation } from '@/features/editor/deps/keyframes'
import { applyKeyedAndStored } from '@/features/editor/deps/timeline-store'

interface ApplyAutoKeyframedTransformChangeOptions {
  itemIds: readonly string[]
  updates: Partial<TransformProperties>
  getOperation: (itemId: string) => AutoKeyframeOperation | null
  onTransformChange: (ids: string[], updates: Partial<TransformProperties>) => void
}

export function applyAutoKeyframedTransformChange({
  itemIds,
  updates,
  getOperation,
  onTransformChange,
}: ApplyAutoKeyframedTransformChangeOptions): void {
  const autoOps: AutoKeyframeOperation[] = []
  const fallbackItemIds: string[] = []

  for (const itemId of itemIds) {
    const operation = getOperation(itemId)
    if (operation) {
      autoOps.push(operation)
    } else {
      fallbackItemIds.push(itemId)
    }
  }

  applyKeyedAndStored(
    autoOps,
    fallbackItemIds.length > 0 ? () => onTransformChange(fallbackItemIds, updates) : null,
  )
}
