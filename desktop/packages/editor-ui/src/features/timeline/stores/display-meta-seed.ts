import type { TimelineItem } from '@/types/timeline'

/**
 * Pure UI display fields the session JSON does not model. A command that cuts an item gives its
 * right half a new id, and the session writes that half without them, so the UI carries them over
 * from the item it cut. `originId` and `linkedGroupId` on layers and audio items are now owned by
 * Rust `Session`; `sourceDuration` stays a passthrough on audio items.
 */
const CARRIED_SPLIT_FIELDS = [
  'label',
  'src',
  'audioSrc',
  'thumbnailUrl',
  'sourceDuration',
  'waveformData',
  'transcriptCaptions',
] as const

function cutItems(
  items: readonly TimelineItem[],
  splitIds: Readonly<Record<string, string>>,
): { original: TimelineItem; rightId: string }[] {
  const byId = new Map(items.map((item) => [item.id, item]))
  return Object.entries(splitIds).flatMap(([originalId, rightId]) => {
    const original = byId.get(originalId)
    return original ? [{ original, rightId }] : []
  })
}

/**
 * The command's `split_group_ids`: a new link group for each linked group with two or more cut
 * items, keyed by the cut group. `splitIds` maps each cut item's id to its right half's id (the
 * command's `split_ids`). The session gives the right halves of a group the group named here and
 * unlinks the halves of a group this map leaves out, so a lone right half of a group is unlinked.
 * The UI sees every linked item; the session sees the links of audio items and composition clips
 * only, which is why the UI names the groups.
 */
export function splitLinkGroupIds(
  items: readonly TimelineItem[],
  splitIds: Readonly<Record<string, string>>,
  newGroupId: () => string = () => crypto.randomUUID(),
): Record<string, string> {
  const halvesPerGroup = new Map<string, number>()
  for (const { original } of cutItems(items, splitIds)) {
    if (original.linkedGroupId) {
      halvesPerGroup.set(original.linkedGroupId, (halvesPerGroup.get(original.linkedGroupId) ?? 0) + 1)
    }
  }
  const groups: Record<string, string> = {}
  for (const [groupId, count] of halvesPerGroup) {
    if (count > 1) groups[groupId] = newGroupId()
  }
  return groups
}

/**
 * Display metadata for the right halves a session command creates when it cuts items, keyed by the
 * right half's id. A right half takes the new link group `splitGroupIds` (the command's
 * `split_group_ids`, from {@link splitLinkGroupIds}) gives its item's group, or no link.
 */
export function seedSplitRightHalves(
  items: readonly TimelineItem[],
  splitIds: Readonly<Record<string, string>>,
  splitGroupIds: Readonly<Record<string, string>>,
): Record<string, Partial<TimelineItem>> {
  const seed: Record<string, Partial<TimelineItem>> = {}
  for (const { original, rightId } of cutItems(items, splitIds)) {
    const fields: Record<string, unknown> = {}
    for (const key of CARRIED_SPLIT_FIELDS) {
      const value = (original as Record<string, unknown>)[key]
      if (value !== undefined) fields[key] = value
    }
    const groupId = original.linkedGroupId ? splitGroupIds[original.linkedGroupId] : undefined
    if (groupId) fields.linkedGroupId = groupId
    seed[rightId] = fields as Partial<TimelineItem>
  }
  return seed
}

/**
 * Display metadata for every right half created by `splitItems` (including multi-frame cuts of the
 * same item). `linkedGroupId` and `originId` are owned by Rust `Session` and omitted here.
 */
export function seedSplitCuts(
  items: readonly TimelineItem[],
  cuts: readonly { readonly itemId: string; readonly newItemId: string }[],
): Record<string, Partial<TimelineItem>> {
  const byId = new Map<string, Partial<TimelineItem>>(items.map((item) => [item.id, item]))
  const seed: Record<string, Partial<TimelineItem>> = {}
  for (const cut of cuts) {
    const original = byId.get(cut.itemId)
    if (!original) continue
    const fields: Record<string, unknown> = {}
    for (const key of CARRIED_SPLIT_FIELDS) {
      const value = (original as Record<string, unknown>)[key]
      if (value !== undefined) fields[key] = value
    }
    const seeded = fields as Partial<TimelineItem>
    seed[cut.newItemId] = seeded
    byId.set(cut.newItemId, seeded)
  }
  return seed
}
