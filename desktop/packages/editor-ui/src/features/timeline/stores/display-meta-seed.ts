import type { TimelineItem } from '@/types/timeline'

/**
 * Item fields the session JSON does not model. A command that cuts an item gives its right half a
 * new id, and the session writes that half without them, so the UI carries them over from the item
 * it cut. `sourceDuration` is a passthrough on audio items.
 */
const CARRIED_SPLIT_FIELDS = [
  'label',
  'src',
  'audioSrc',
  'thumbnailUrl',
  'originId',
  'sourceDuration',
  'waveformData',
] as const

/**
 * Display metadata for the right halves a session command creates when it cuts items, keyed by the
 * right half's id. `splitIds` maps each cut item's id to its right half's id (the command's
 * `split_ids`). Right halves cut from one linked group share a new group, as a split does; a lone
 * right half of a group is unlinked.
 */
export function seedSplitRightHalves(
  items: readonly TimelineItem[],
  splitIds: Readonly<Record<string, string>>,
  newGroupId: () => string = () => crypto.randomUUID(),
): Record<string, Partial<TimelineItem>> {
  const byId = new Map(items.map((item) => [item.id, item]))
  const cut = Object.entries(splitIds).flatMap(([originalId, rightId]) => {
    const original = byId.get(originalId)
    return original ? [{ original, rightId }] : []
  })
  const halvesPerGroup = new Map<string, number>()
  for (const { original } of cut) {
    if (original.linkedGroupId) {
      halvesPerGroup.set(original.linkedGroupId, (halvesPerGroup.get(original.linkedGroupId) ?? 0) + 1)
    }
  }
  const rightGroupIds = new Map<string, string>()
  for (const [groupId, count] of halvesPerGroup) {
    if (count > 1) rightGroupIds.set(groupId, newGroupId())
  }

  const seed: Record<string, Partial<TimelineItem>> = {}
  for (const { original, rightId } of cut) {
    const fields: Record<string, unknown> = {}
    for (const key of CARRIED_SPLIT_FIELDS) {
      const value = (original as Record<string, unknown>)[key]
      if (value !== undefined) fields[key] = value
    }
    const groupId = original.linkedGroupId ? rightGroupIds.get(original.linkedGroupId) : undefined
    if (groupId) fields.linkedGroupId = groupId
    seed[rightId] = fields as Partial<TimelineItem>
  }
  return seed
}
