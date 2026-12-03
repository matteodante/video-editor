import type { ProjectTimeline } from '@/types/project'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import type { SourceMarkPair } from '@/shared/state/source-player'
import type { SubclipParentInfo } from './model'
import { useSubclipsStore } from './store'
import { getParentFrameCount } from './validate'

type SubclipTimelineFields = Pick<ProjectTimeline, 'subclips' | 'sourceMarks'>

function isFrame(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}

function readMarkPair(value: unknown): SourceMarkPair | null {
  if (typeof value !== 'object' || value === null) return null
  const { in: markIn, out: markOut } = value as Record<string, unknown>
  const pair = {
    in: isFrame(markIn) ? markIn : null,
    out: isFrame(markOut) ? markOut : null,
  }
  return pair.in === null && pair.out === null ? null : pair
}

export function buildSubclipTimelineFields(): SubclipTimelineFields {
  const { subclips } = useSubclipsStore.getState()
  const { marksByKey } = useSourcePlayerStore.getState()
  const sourceMarks: NonNullable<ProjectTimeline['sourceMarks']> = {}
  for (const [key, marks] of Object.entries(marksByKey)) {
    if (marks.in !== null || marks.out !== null) sourceMarks[key] = { in: marks.in, out: marks.out }
  }
  return {
    ...(subclips.length > 0 && { subclips: subclips.map((subclip) => ({ ...subclip })) }),
    ...(Object.keys(sourceMarks).length > 0 && { sourceMarks }),
  }
}

export function restoreSubclipTimelineFields(timeline: SubclipTimelineFields | undefined): void {
  useSubclipsStore.getState().setSubclips(timeline?.subclips ?? [])
  const marksByKey: Record<string, SourceMarkPair> = {}
  for (const [key, value] of Object.entries(timeline?.sourceMarks ?? {})) {
    const pair = readMarkPair(value)
    if (pair) marksByKey[key] = pair
  }
  useSourcePlayerStore.getState().setMarksByKey(marksByKey)
}

export function reconcileSubclipsWithMedia(
  media: ReadonlyArray<SubclipParentInfo & { id: string }>,
): void {
  const parents = new Map(media.map((item) => [item.id, item]))
  const subclipsStore = useSubclipsStore.getState()
  const survivors = subclipsStore.subclips.filter((subclip) => parents.has(subclip.mediaId))
  if (survivors.length !== subclipsStore.subclips.length) {
    subclipsStore.setSubclips(survivors)
  }

  const subclipParent = new Map(survivors.map((subclip) => [subclip.id, subclip.mediaId]))
  const source = useSourcePlayerStore.getState()
  const kept: Record<string, SourceMarkPair> = {}
  for (const [key, marks] of Object.entries(source.marksByKey)) {
    const parent = parents.get(subclipParent.get(key) ?? key)
    if (!parent) continue
    const frames = getParentFrameCount(parent)
    if ((marks.in !== null && marks.in >= frames) || (marks.out !== null && marks.out > frames)) {
      continue
    }
    kept[key] = marks
  }
  if (Object.keys(kept).length !== Object.keys(source.marksByKey).length) {
    source.setMarksByKey(kept)
  }
}
