import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Clapperboard } from 'lucide-react'
import { toast } from 'sonner'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { PropertyRow, PropertySection, SliderInput } from '@/shared/ui/property-controls'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { getActiveSessionCompositionId } from '@/features/timeline/stores/session-store'
import { updateClipsTogether } from '@/studio/presets/batch-update'
import { isFeatureShown } from '@/studio/feature-switches'
import type { VideoItem } from '@/types/timeline'
import { clipLookFrom, hasLookCube } from './clip-look'
import { useLooksStore } from './store'
import { LooksLibraryDialog } from './LooksLibraryDialog'
import { DEFAULT_LOOK_INTENSITY, lookIntensityPercent, type ClipLook } from './types'

const NONE = 'none'

const MANAGE = 'manage'

export function LooksSection({ items }: { items: readonly VideoItem[] }) {
  if (!isFeatureShown('looks') || items.length === 0) return null
  return <LooksGroup items={items} />
}

function LooksGroup({ items }: { items: readonly VideoItem[] }) {
  const { t } = useTranslation()
  return (
    <PropertySection title={t('presets.looks.title')} icon={Clapperboard}>
      <LooksControls items={items} />
    </PropertySection>
  )
}

const MIXED = 'mixed'

function ignoreLiveChange() {}

function lookIdOf(item: VideoItem): string | undefined {
  const id = item.look?.id
  return typeof id === 'string' && id.length > 0 ? id : undefined
}

function openScope(): string {
  const projectId = useProjectStore.getState().currentProject?.id
  return JSON.stringify([projectId, getActiveSessionCompositionId()])
}

function LooksControls({ items }: { items: readonly VideoItem[] }) {
  const { t } = useTranslation()
  const looks = useLooksStore((state) => state.looks)
  const load = useLooksStore((state) => state.load)
  const report = useLooksStore((state) => state.report)
  const [libraryOpen, setLibraryOpen] = useState(false)
  const latestChoice = useRef(0)

  useEffect(() => {
    void load()
  }, [load])

  const ids = new Set(items.map(lookIdOf))
  const mixed = ids.size > 1
  const selectedId = mixed ? undefined : [...ids][0]
  const withLook = items.filter((item) => lookIdOf(item) !== undefined)
  const selected = withLook[0]?.look
  const missingIds = [...ids].filter(
    (id): id is string => id !== undefined && !looks.some((entry) => entry.id === id),
  )

  const choose = async (value: string) => {
    if (value === MANAGE) {
      setLibraryOpen(true)
      return
    }
    const choice = ++latestChoice.current
    if (value === NONE) {
      updateClipsTogether(
        'SET_LOOK',
        items.map((item) => ({ id: item.id, updates: { look: undefined } })),
      )
      return
    }
    const entry = looks.find((candidate) => candidate.id === value)
    if (!entry) return
    const scope = openScope()
    const isStale = () => choice !== latestChoice.current || scope !== openScope()
    let look: ClipLook
    try {
      look = await clipLookFrom(entry, DEFAULT_LOOK_INTENSITY)
    } catch {
      if (isStale()) return
      report({ code: 'read' })
      toast.error(t('presets.looks.error.read'))
      return
    }
    // Reading the table took a moment: a later choice wins, and clip ids repeat across compositions.
    if (isStale()) return
    const { itemById } = useItemsStore.getState()
    updateClipsTogether(
      'SET_LOOK',
      items
        .map(({ id }) => itemById[id])
        .filter((item): item is VideoItem => item?.type === 'video')
        .map((item) => ({
        id: item.id,
        updates: {
          look:
            lookIdOf(item) === undefined
              ? look
              : { ...look, intensity: lookIntensityPercent(item.look) / 100 },
        },
      })),
    )
  }

  const setIntensity = (percent: number) => {
    const intensity = percent / 100
    const missingEntries = new Map<string, (typeof looks)[number]>()
    for (const item of withLook) {
      const id = lookIdOf(item)
      if (!id || hasLookCube(item.look) || missingEntries.has(id)) continue
      const entry = looks.find((candidate) => candidate.id === id)
      if (entry) missingEntries.set(id, entry)
    }
    if (missingEntries.size === 0) {
      updateClipsTogether(
        'SET_LOOK_INTENSITY',
        withLook.map((item) => ({
          id: item.id,
          updates: {
            look: { ...item.look, id: lookIdOf(item) as string, intensity },
          },
        })),
      )
      return
    }
    const choice = ++latestChoice.current
    const scope = openScope()
    const isStale = () => choice !== latestChoice.current || scope !== openScope()
    void (async () => {
      const hydrated = new Map<string, ClipLook>()
      for (const [id, entry] of missingEntries) {
        try {
          hydrated.set(id, await clipLookFrom(entry, intensity))
        } catch {
          if (isStale()) return
          report({ code: 'read' })
          toast.error(t('presets.looks.error.read'))
        }
      }
      if (isStale()) return
      const { itemById } = useItemsStore.getState()
      updateClipsTogether(
        'SET_LOOK_INTENSITY',
        withLook
          .map(({ id }) => itemById[id])
          .filter((item): item is VideoItem => item?.type === 'video' && lookIdOf(item) !== undefined)
          .map((item) => {
            const id = lookIdOf(item) as string
            const loaded = hydrated.get(id)
            return {
              id: item.id,
              updates: {
                look: loaded
                  ? { ...item.look, ...loaded, intensity }
                  : { ...item.look, id, intensity },
              },
            }
          }),
      )
    })()
  }

  return (
    <div className="space-y-2 text-xs" data-testid="looks-section">
      <PropertyRow label={t('presets.looks.title')}>
        <Select value={mixed ? MIXED : (selectedId ?? NONE)} onValueChange={(value) => void choose(value)}>
          <SelectTrigger
            className="h-7 text-xs flex-1 min-w-0"
            aria-label={t('presets.looks.title')}
            data-testid="look-select"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NONE} className="text-xs">
              {t('presets.looks.unset')}
            </SelectItem>
            {looks.map((entry) => (
              <SelectItem key={entry.id} value={entry.id} className="text-xs">
                {entry.name}
              </SelectItem>
            ))}
            {mixed && (
              <SelectItem value={MIXED} className="text-xs" disabled>
                {t('presets.mixed')}
              </SelectItem>
            )}
            {missingIds.map((id) => (
              <SelectItem key={id} value={id} className="text-xs" disabled>
                {t('presets.looks.missing')}
              </SelectItem>
            ))}
            <SelectItem value={MANAGE} className="text-xs" data-testid="look-manage">
              {t('presets.looks.manage')}
            </SelectItem>
          </SelectContent>
        </Select>
      </PropertyRow>
      <PropertyRow label={t('presets.looks.intensity')}>
        <SliderInput
          value={lookIntensityPercent(selected)}
          onChange={setIntensity}
          // One undo step for a whole drag.
          onLiveChange={ignoreLiveChange}
          min={0}
          max={100}
          step={1}
          unit="%"
          disabled={withLook.length === 0}
          className="flex-1 min-w-0"
        />
      </PropertyRow>
      <LooksLibraryDialog open={libraryOpen} onOpenChange={setLibraryOpen} />
    </div>
  )
}
