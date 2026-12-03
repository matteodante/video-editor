import type { Migration } from './types'
import type { Project, ProjectTimeline } from '@/types/project'
import { sanitizeTextMotion } from './sanitize-text-motion'

const TRACK_HEIGHT_V2_TARGET = 64
const TRACK_HEIGHT_V4_TARGET = 80

type ProjectItem = ProjectTimeline['items'][number]
type ProjectTransition = NonNullable<ProjectTimeline['transitions']>[number]

function isLegacyLinkedPair(anchor: ProjectItem, candidate: ProjectItem): boolean {
  if (candidate.id === anchor.id) return false
  const isMediaPair =
    (anchor.type === 'video' && candidate.type === 'audio') ||
    (anchor.type === 'audio' && candidate.type === 'video')
  if (!isMediaPair) return false
  if (!anchor.originId || anchor.originId !== candidate.originId) return false
  if (!anchor.mediaId || anchor.mediaId !== candidate.mediaId) return false
  return anchor.from === candidate.from && anchor.durationInFrames === candidate.durationInFrames
}

function isLinkedCompanion(
  anchor: ProjectItem,
  candidate: ProjectItem,
  targetType: ProjectItem['type'],
): boolean {
  if (candidate.id === anchor.id || candidate.type !== targetType) return false

  if (anchor.linkedGroupId && candidate.linkedGroupId) {
    return anchor.linkedGroupId === candidate.linkedGroupId
  }

  return isLegacyLinkedPair(anchor, candidate)
}

function getLinkedAudioCompanion(items: ProjectItem[], anchor: ProjectItem): ProjectItem | null {
  if (anchor.type !== 'video') return null
  return items.find((candidate) => isLinkedCompanion(anchor, candidate, 'audio')) ?? null
}

function isSynchronizedLinkedAudio(videoClip: ProjectItem, audioClip: ProjectItem): boolean {
  return (
    videoClip.type === 'video' &&
    audioClip.type === 'audio' &&
    audioClip.from === videoClip.from &&
    audioClip.durationInFrames === videoClip.durationInFrames
  )
}

function getManagedLinkedAudioPair(
  items: ProjectItem[],
  leftClip: ProjectItem,
  rightClip: ProjectItem,
): { leftAudio: ProjectItem; rightAudio: ProjectItem } | null {
  if (leftClip.type !== 'video' || rightClip.type !== 'video') return null

  const leftAudio = getLinkedAudioCompanion(items, leftClip)
  const rightAudio = getLinkedAudioCompanion(items, rightClip)
  if (!leftAudio || !rightAudio) return null
  if (leftAudio.trackId !== rightAudio.trackId) return null
  if (
    !isSynchronizedLinkedAudio(leftClip, leftAudio) ||
    !isSynchronizedLinkedAudio(rightClip, rightAudio)
  ) {
    return null
  }

  return { leftAudio, rightAudio }
}

function sourceFramesToTimelineFrames(sourceFrames: number, speed: number | undefined): number {
  const playbackRate = speed ?? 1
  return Math.floor(sourceFrames / playbackRate)
}

function getAvailableHandle(item: ProjectItem, side: 'start' | 'end'): number {
  if (
    item.type === 'image' ||
    item.type === 'text' ||
    item.type === 'shape' ||
    item.type === 'adjustment'
  ) {
    return Infinity
  }

  if (item.type !== 'video') {
    return 0
  }

  const sourceStart = item.sourceStart ?? 0
  const sourceDuration = item.sourceDuration ?? 0
  const sourceEnd = item.sourceEnd ?? sourceDuration

  if (side === 'start') {
    return sourceFramesToTimelineFrames(sourceStart, item.speed)
  }

  return sourceFramesToTimelineFrames(Math.max(0, sourceDuration - sourceEnd), item.speed)
}

function getTransitionPortions(
  durationInFrames: number,
  alignment: number | undefined,
): {
  leftPortion: number
  rightPortion: number
} {
  const safeDuration = Math.max(1, Math.floor(durationInFrames))
  const clampedAlignment = Math.max(0, Math.min(1, alignment ?? 0.5))
  const leftPortion = Math.floor(safeDuration * clampedAlignment)
  const rightPortion = safeDuration - leftPortion
  return { leftPortion, rightPortion }
}

function getMaxTransitionDurationForHandles(
  leftClip: ProjectItem,
  rightClip: ProjectItem,
  alignment: number | undefined,
): number {
  const maxByClipDuration = Math.floor(
    Math.min(leftClip.durationInFrames, rightClip.durationInFrames) - 1,
  )
  if (maxByClipDuration < 1) return 0

  const outgoingTailHandle = getAvailableHandle(leftClip, 'end')
  const incomingHeadHandle = getAvailableHandle(rightClip, 'start')

  const canFitDuration = (duration: number): boolean => {
    const portions = getTransitionPortions(duration, alignment)
    return portions.rightPortion <= outgoingTailHandle && portions.leftPortion <= incomingHeadHandle
  }

  let low = 1
  let high = maxByClipDuration
  let best = 0

  while (low <= high) {
    const mid = Math.floor((low + high) / 2)
    if (canFitDuration(mid)) {
      best = mid
      low = mid + 1
    } else {
      high = mid - 1
    }
  }

  return best
}

function rippleTrackItems(
  items: ProjectItem[],
  anchorId: string,
  trackId: string,
  originalFrom: number,
  delta: number,
): void {
  for (const item of items) {
    if (item.id === anchorId) continue
    if (item.trackId !== trackId) continue
    if (item.from > originalFrom) {
      item.from += delta
    }
  }
}

function migrateTimelineTransitionsToCutCentered(
  timeline: Pick<ProjectTimeline, 'items' | 'transitions'>,
): Pick<ProjectTimeline, 'items' | 'transitions'> {
  const originalTransitions = timeline.transitions ?? []
  if (originalTransitions.length === 0) {
    return { items: timeline.items, transitions: timeline.transitions }
  }

  const items = timeline.items.map((item) => ({ ...item }))
  const itemById = new Map(items.map((item) => [item.id, item]))
  const sortedTransitions = [...originalTransitions].sort((a, b) => {
    if (a.trackId !== b.trackId) return a.trackId.localeCompare(b.trackId)
    const aRight = itemById.get(a.rightClipId)?.from ?? 0
    const bRight = itemById.get(b.rightClipId)?.from ?? 0
    if (aRight !== bRight) return aRight - bRight
    return a.id.localeCompare(b.id)
  })

  const migratedTransitions: ProjectTransition[] = []

  for (const transition of sortedTransitions) {
    const leftClip = itemById.get(transition.leftClipId)
    const rightClip = itemById.get(transition.rightClipId)
    if (!leftClip || !rightClip) {
      migratedTransitions.push(transition)
      continue
    }

    const originalRightFrom = rightClip.from
    const leftEnd = leftClip.from + leftClip.durationInFrames
    const overlap = Math.max(0, leftEnd - rightClip.from)
    const managedLinkedAudioPair =
      overlap > 1 ? getManagedLinkedAudioPair(items, leftClip, rightClip) : null

    if (overlap > 1) {
      rightClip.from += overlap
      rippleTrackItems(items, rightClip.id, rightClip.trackId, originalRightFrom, overlap)

      if (managedLinkedAudioPair) {
        const originalRightAudioFrom = managedLinkedAudioPair.rightAudio.from
        managedLinkedAudioPair.rightAudio.from += overlap
        rippleTrackItems(
          items,
          managedLinkedAudioPair.rightAudio.id,
          managedLinkedAudioPair.rightAudio.trackId,
          originalRightAudioFrom,
          overlap,
        )
      }
    }

    const cutAligned = Math.abs(leftClip.from + leftClip.durationInFrames - rightClip.from) <= 1
    if (!cutAligned) {
      migratedTransitions.push(transition)
      continue
    }

    const maxDuration = getMaxTransitionDurationForHandles(
      leftClip,
      rightClip,
      transition.alignment,
    )
    if (maxDuration < 1) {
      continue
    }

    migratedTransitions.push(
      transition.durationInFrames > maxDuration
        ? { ...transition, durationInFrames: maxDuration }
        : transition,
    )
  }

  return {
    items,
    transitions: migratedTransitions,
  }
}

function renumberTrackOrders(tracks: ProjectTimeline['tracks']): ProjectTimeline['tracks'] {
  return tracks
    .map((track, index) => ({ track, index }))
    .sort((left, right) => {
      const leftOrder = left.track.order ?? left.index
      const rightOrder = right.track.order ?? right.index
      if (leftOrder !== rightOrder) return leftOrder - rightOrder
      return left.index - right.index
    })
    .map(({ track }, index) => ({
      ...track,
      order: index,
    }))
}

function backfillOriginIds(items: ProjectTimeline['items']): ProjectTimeline['items'] {
  return items.map((item) =>
    item.originId
      ? item
      : {
          ...item,
          originId: item.id,
        },
  )
}

function migrateTimelineIdentityFields(timeline: ProjectTimeline): ProjectTimeline {
  return {
    ...timeline,
    tracks: renumberTrackOrders(timeline.tracks),
    items: backfillOriginIds(timeline.items),
    compositions: timeline.compositions?.map((composition) => ({
      ...composition,
      tracks: renumberTrackOrders(composition.tracks),
      items: backfillOriginIds(composition.items),
    })),
  }
}

const migrations: Record<number, Migration> = {
  2: {
    version: 2,
    description: 'Fix track height from 80px to 64px (constants consistency)',
    migrate: (project: Project): Project => {
      if (!project.timeline?.tracks) {
        return project
      }

      const updatedTracks = project.timeline.tracks.map((track) => {
        if (track.height === 80) {
          return { ...track, height: TRACK_HEIGHT_V2_TARGET }
        }
        return track
      })

      return {
        ...project,
        timeline: {
          ...project.timeline,
          tracks: updatedTracks,
        },
      }
    },
  },

  3: {
    version: 3,
    description: 'Add alignment default (0.5) to transitions for asymmetric timing',
    migrate: (project: Project): Project => {
      if (!project.timeline?.transitions) {
        return project
      }

      const updatedTransitions = project.timeline.transitions.map((t) => ({
        ...t,
        alignment: t.alignment ?? 0.5,
      }))

      return {
        ...project,
        timeline: {
          ...project.timeline,
          transitions: updatedTransitions,
        },
      }
    },
  },
  4: {
    version: 4,
    description: 'Increase track height from 64px to 80px for 3-row clip layout',
    migrate: (project: Project): Project => {
      if (!project.timeline?.tracks) {
        return project
      }

      const updatedTracks = project.timeline.tracks.map((track) => {
        if (track.height === 64) {
          return { ...track, height: TRACK_HEIGHT_V4_TARGET }
        }
        return track
      })

      return {
        ...project,
        timeline: {
          ...project.timeline,
          tracks: updatedTracks,
        },
      }
    },
  },

  5: {
    version: 5,
    description: 'Convert transitions from virtual-window model to FCP-style overlap model',
    migrate: (project: Project): Project => {
      if (!project.timeline?.transitions || project.timeline.transitions.length === 0) {
        return project
      }

      const items = [...(project.timeline.items ?? [])]
      const transitions = [...project.timeline.transitions]
      const itemsById = new Map(items.map((item) => [item.id, item]))

      const updatedTransitions = []

      for (const transition of transitions) {
        const leftClip = itemsById.get(transition.leftClipId)
        const rightClip = itemsById.get(transition.rightClipId)
        if (!leftClip || !rightClip) {
          updatedTransitions.push(transition)
          continue
        }

        const leftEnd = leftClip.from + leftClip.durationInFrames
        const isAdjacent = Math.abs(leftEnd - rightClip.from) <= 1
        if (!isAdjacent) {
          updatedTransitions.push(transition)
          continue
        }

        let duration = transition.durationInFrames
        const maxByClip = Math.min(leftClip.durationInFrames, rightClip.durationInFrames) - 1
        if (duration > maxByClip) {
          duration = Math.max(1, maxByClip)
        }

        if (duration < 1) {
          continue
        }

        rightClip.from -= duration

        const originalRightFrom = rightClip.from + duration
        for (const item of items) {
          if (item.id === rightClip.id) continue
          if (item.trackId !== rightClip.trackId) continue
          if (item.from > originalRightFrom) {
            item.from -= duration
          }
        }

        updatedTransitions.push(
          duration !== transition.durationInFrames
            ? { ...transition, durationInFrames: duration }
            : transition,
        )
      }

      return {
        ...project,
        timeline: {
          ...project.timeline,
          items,
          transitions: updatedTransitions,
        },
      }
    },
  },

  6: {
    version: 6,
    description:
      'Migrate legacy effects (CSS filters, glitch, halftone, vignette, color grading) to GPU shader effects',
    migrate: (project: Project): Project => {
      if (!project.timeline?.items) {
        return project
      }

      const updatedItems = project.timeline.items.map((item) => {
        const effects = (item as Record<string, unknown>).effects as
          | Array<{ id: string; effect: Record<string, unknown>; enabled: boolean }>
          | undefined

        if (!effects || effects.length === 0) {
          return item
        }

        const convertedEffects: Array<{
          id: string
          effect: Record<string, unknown>
          enabled: boolean
        }> = []

        for (const entry of effects) {
          const effect = entry.effect
          const type = effect.type as string

          if (type === 'gpu-effect') {
            convertedEffects.push(entry)
            continue
          }

          if (type === 'css-filter') {
            const filter = effect.filter as string
            const value = effect.value as number
            let gpuEffect: Record<string, unknown> | null = null

            switch (filter) {
              case 'brightness':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-brightness',
                  params: { amount: (value - 100) / 100 },
                }
                break
              case 'contrast':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-contrast',
                  params: { amount: value / 100 },
                }
                break
              case 'saturate':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-saturation',
                  params: { amount: value / 100 },
                }
                break
              case 'blur':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-gaussian-blur',
                  params: { radius: value, samples: 5 },
                }
                break
              case 'hue-rotate':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-hue-shift',
                  params: { shift: value / 360 },
                }
                break
              case 'grayscale':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-grayscale',
                  params: { amount: value / 100 },
                }
                break
              case 'sepia':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-sepia',
                  params: { amount: value / 100 },
                }
                break
              case 'invert':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-invert',
                  params: {},
                }
                break
              default:
                convertedEffects.push(entry)
                continue
            }

            convertedEffects.push({ id: entry.id, effect: gpuEffect, enabled: entry.enabled })
            continue
          }

          if (type === 'glitch') {
            const variant = effect.variant as string
            const intensity = effect.intensity as number
            let gpuEffect: Record<string, unknown> | null = null

            switch (variant) {
              case 'rgb-split':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-rgb-split',
                  params: { amount: intensity * 0.05, angle: 0 },
                }
                break
              case 'scanlines':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-scanlines',
                  params: { density: 5, opacity: intensity },
                }
                break
              case 'color-glitch':
                gpuEffect = {
                  type: 'gpu-effect',
                  gpuEffectType: 'gpu-color-glitch',
                  params: { intensity, speed: 1 },
                }
                break
              default:
                convertedEffects.push(entry)
                continue
            }

            convertedEffects.push({ id: entry.id, effect: gpuEffect, enabled: entry.enabled })
            continue
          }

          if (type === 'canvas-effect' && effect.variant === 'halftone') {
            const gpuEffect = {
              type: 'gpu-effect',
              gpuEffectType: 'gpu-halftone',
              params: {
                patternType: effect.patternType,
                dotSize: effect.dotSize,
                spacing: effect.spacing,
                angle: effect.angle,
                intensity: effect.intensity,
                invert: effect.inverted ?? false,
              },
            }
            convertedEffects.push({ id: entry.id, effect: gpuEffect, enabled: entry.enabled })
            continue
          }

          if (type === 'overlay-effect' && effect.variant === 'vignette') {
            const gpuEffect = {
              type: 'gpu-effect',
              gpuEffectType: 'gpu-vignette',
              params: {
                amount: effect.intensity,
                size: effect.size ?? 0.5,
                softness: effect.softness ?? 0.5,
                roundness: 1,
              },
            }
            convertedEffects.push({ id: entry.id, effect: gpuEffect, enabled: entry.enabled })
            continue
          }

          if (type === 'color-grading') {
            const variant = effect.variant as string

            if (variant === 'lut') {
              continue
            }

            if (variant === 'curves') {
              const gpuEffect = {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-curves',
                params: {
                  shadows: effect.shadows,
                  midtones: effect.midtones,
                  highlights: effect.highlights,
                  contrast: effect.contrast,
                  red: effect.red,
                  green: effect.green,
                  blue: effect.blue,
                },
              }
              convertedEffects.push({ id: entry.id, effect: gpuEffect, enabled: entry.enabled })
              continue
            }

            if (variant === 'wheels') {
              const gpuEffect = {
                type: 'gpu-effect',
                gpuEffectType: 'gpu-color-wheels',
                params: {
                  shadowsHue: effect.shadowsHue,
                  shadowsAmount: effect.shadowsAmount,
                  midtonesHue: effect.midtonesHue,
                  midtonesAmount: effect.midtonesAmount,
                  highlightsHue: effect.highlightsHue,
                  highlightsAmount: effect.highlightsAmount,
                  temperature: effect.temperature,
                  tint: effect.tint,
                  saturation: effect.saturation,
                },
              }
              convertedEffects.push({ id: entry.id, effect: gpuEffect, enabled: entry.enabled })
              continue
            }
          }

          convertedEffects.push(entry)
        }

        return {
          ...item,
          effects: convertedEffects,
        }
      })

      return {
        ...project,
        timeline: {
          ...project.timeline,
          items: updatedItems,
        },
      }
    },
  },

  7: {
    version: 7,
    description: 'Add blend mode, masks, and corner pin fields to timeline items',
    migrate: (project: Project): Project => project,
  },

  8: {
    version: 8,
    description: 'Convert legacy overlap transitions back to cut-centered handle-based transitions',
    migrate: (project: Project): Project => {
      if (!project.timeline) {
        return project
      }

      const rootTimeline = migrateTimelineTransitionsToCutCentered({
        items: project.timeline.items ?? [],
        transitions: project.timeline.transitions,
      })

      const compositions = project.timeline.compositions?.map((composition) => {
        const migrated = migrateTimelineTransitionsToCutCentered({
          items: composition.items ?? [],
          transitions: composition.transitions,
        })

        return {
          ...composition,
          items: migrated.items,
          transitions: migrated.transitions,
        }
      })

      return {
        ...project,
        timeline: {
          ...project.timeline,
          items: rootTimeline.items,
          transitions: rootTimeline.transitions,
          compositions,
        },
      }
    },
  },

  9: {
    version: 9,
    description: 'Renumber legacy track orders and backfill missing originId fields',
    migrate: (project: Project): Project => {
      if (!project.timeline) {
        return project
      }

      return {
        ...project,
        timeline: migrateTimelineIdentityFields(project.timeline),
      }
    },
  },
  10: {
    version: 10,
    description:
      'Introduce project-scoped masterBusDb (split from per-device monitor volume). Defaults to 0 dB = unity.',
    migrate: (project: Project): Project => {
      if (!project.timeline) return project
      if (typeof project.timeline.masterBusDb === 'number') return project
      return {
        ...project,
        timeline: {
          ...project.timeline,
          masterBusDb: 0,
        },
      }
    },
  },
  11: {
    version: 11,
    description:
      'Convert gpu-gradient-map from fixed shadow/mid/highlight colors to preset + custom stops',
    migrate: (project: Project): Project => {
      if (!project.timeline) return project

      const convertItem = (item: unknown): unknown => {
        const record = item as Record<string, unknown>
        const effects = record.effects as
          | Array<{ id: string; effect: Record<string, unknown>; enabled: boolean }>
          | undefined
        if (!effects || effects.length === 0) return item

        let changed = false
        const nextEffects = effects.map((entry) => {
          const effect = entry.effect
          if (effect?.type !== 'gpu-effect' || effect.gpuEffectType !== 'gpu-gradient-map') {
            return entry
          }
          const params = (effect.params ?? {}) as Record<string, unknown>
          if ('preset' in params || 'customStops' in params) return entry

          const shadow = typeof params.shadowColor === 'string' ? params.shadowColor : '#241634'
          const mid = typeof params.midColor === 'string' ? params.midColor : '#c2456b'
          const high = typeof params.highlightColor === 'string' ? params.highlightColor : '#ffd9a0'
          const mix = typeof params.mix === 'number' ? params.mix : 1
          changed = true
          return {
            ...entry,
            effect: {
              ...effect,
              params: { preset: 'custom', customStops: `${shadow}, ${mid}, ${high}`, mix },
            },
          }
        })
        return changed ? { ...record, effects: nextEffects } : item
      }

      const timeline = project.timeline
      return {
        ...project,
        timeline: {
          ...timeline,
          items: timeline.items?.map(convertItem) ?? timeline.items,
          compositions:
            timeline.compositions?.map((composition) => ({
              ...composition,
              items: composition.items?.map(convertItem) ?? composition.items,
            })) ?? timeline.compositions,
        },
      } as Project
    },
  },
  12: {
    version: 12,
    description: 'Sanitize motion-text specs (textMotion) on text items',
    migrate: (project: Project): Project => {
      if (!project.timeline) return project

      const convertItem = (item: unknown): unknown => {
        const record = item as Record<string, unknown>
        if (record.type !== 'text' || record.textMotion === undefined) return item
        return { ...record, textMotion: sanitizeTextMotion(record.textMotion) }
      }

      const timeline = project.timeline
      return {
        ...project,
        timeline: {
          ...timeline,
          items: timeline.items?.map(convertItem) ?? timeline.items,
          compositions:
            timeline.compositions?.map((composition) => ({
              ...composition,
              items: composition.items?.map(convertItem) ?? composition.items,
            })) ?? timeline.compositions,
        },
      } as Project
    },
  },
  13: {
    version: 13,
    description: 'Add topLevelSequenceIds for standalone timeline tabs (multi-timeline)',
    migrate: (project: Project): Project => project,
  },
  14: {
    version: 14,
    description: 'Add sequence vs composite-2d composition editor kind',
    migrate: (project: Project): Project => {
      if (!project.timeline?.compositions) return project
      return {
        ...project,
        timeline: {
          ...project.timeline,
          compositions: project.timeline.compositions.map((composition) => ({
            ...composition,
            editorKind: composition.editorKind === 'composite-2d' ? 'composite-2d' : 'sequence',
          })),
        },
      }
    },
  },
  15: {
    version: 15,
    description: 'Version animation records for vector Position and Scale lanes',
    migrate: (project: Project): Project => {
      if (!project.timeline) return project

      const markKeyframes = (
        keyframes: ProjectTimeline['keyframes'],
      ): ProjectTimeline['keyframes'] =>
        keyframes?.map((itemKeyframes) => ({ ...itemKeyframes, animationVersion: 2 }))

      return {
        ...project,
        timeline: {
          ...project.timeline,
          keyframes: markKeyframes(project.timeline.keyframes),
          compositions: project.timeline.compositions?.map((composition) => ({
            ...composition,
            keyframes: markKeyframes(composition.keyframes),
          })),
        },
      }
    },
  },
}

export function getMigrationsToApply(fromVersion: number, toVersion: number): Migration[] {
  const result: Migration[] = []

  for (let v = fromVersion + 1; v <= toVersion; v++) {
    const migration = migrations[v]
    if (migration) {
      result.push(migration)
    }
  }

  return result
}
