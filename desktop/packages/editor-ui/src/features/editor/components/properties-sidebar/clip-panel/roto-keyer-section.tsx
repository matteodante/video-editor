import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Brush } from 'lucide-react'
import type { TimelineItem } from '@/types/timeline'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { getHostBridge } from '@/studio/desktop/bridge'
import { usePlaybackStore } from '@/shared/state/playback'
import { PropertySection } from '../components'
import { updateEffect } from '@/features/editor/deps/timeline-store'
import {
  EMPTY_ROTO_PROMPTS,
  KeyerMatteControls,
  LumaKeyPanel,
  RotoInspector,
  type ChromaKeySettings,
  type KeyerViewMode,
  type LumaKeySettings,
  type RotoModelStatusInfo,
  type RotoPromptSetData,
  type RotoProviderContract,
  type RotoToolMode,
} from '../../roto'

interface RotoKeyerSectionProps {
  readonly items: readonly TimelineItem[]
}

function asNumber(val: number | boolean | string | undefined, fallback: number): number {
  return typeof val === 'number' && Number.isFinite(val) ? val : fallback
}

function asViewMode(val: number | boolean | string | undefined): KeyerViewMode {
  if (val === 'screenMatte' || val === 'status') return val
  return 'final'
}

export const RotoKeyerSection = memo(function RotoKeyerSection({ items }: RotoKeyerSectionProps) {
  const { t } = useTranslation()
  const primary = items[0]
  const currentFrame = usePlaybackStore((s) => s.currentFrame)

  const [activeTool, setActiveTool] = useState<RotoToolMode>('foreground')
  const [brushSizePx, setBrushSizePx] = useState(24)
  const [promptsByItem, setPromptsByItem] = useState<Record<string, RotoPromptSetData>>({})
  const [modelStatus, setModelStatus] = useState<RotoModelStatusInfo | null>(null)

  const effects = primary?.effects ?? []
  const chromaKeyEffect = useMemo(
    () =>
      effects.find(
        (entry): entry is ItemEffect & { effect: GpuEffect } =>
          entry.effect.type === 'gpu-effect' && entry.effect.gpuEffectType === 'gpu-chroma-key',
      ) ?? null,
    [effects],
  )
  const lumaKeyEffect = useMemo(
    () =>
      effects.find(
        (entry): entry is ItemEffect & { effect: GpuEffect } =>
          entry.effect.type === 'gpu-effect' && entry.effect.gpuEffectType === 'gpu-luma-key',
      ) ?? null,
    [effects],
  )

  useEffect(() => {
    const roto = getHostBridge()?.roto
    if (!roto) return
    let active = true
    void roto
      .modelStatus()
      .then((status) => {
        if (!active) return
        setModelStatus({
          id: status.id,
          label: status.label,
          licence: status.licence,
          installed: status.installed,
          missing: status.missing,
          downloadBytes: status.downloadBytes,
          installedBytes: status.installedBytes,
        })
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])

  const hostRotoProvider = useMemo<RotoProviderContract | null>(() => {
    const roto = getHostBridge()?.roto
    if (!roto) return null
    return {
      id: 'native-sam2',
      label: 'SAM 2.1',
      isRemote: false,
      getModelStatus: async () => {
        const s = await roto.modelStatus()
        return {
          id: s.id,
          label: s.label,
          licence: s.licence,
          installed: s.installed,
          missing: s.missing,
          downloadBytes: s.downloadBytes,
          installedBytes: s.installedBytes,
        }
      },
      downloadModel: async (onProgress) => {
        const before = await roto.modelStatus()
        const parts = before.missing.length > 0 ? before.missing : before.files.map((f) => f.name)
        for (let i = 0; i < parts.length; i += 1) {
          await roto.installModelPart(parts[i]!)
          onProgress?.((i + 1) / Math.max(1, parts.length))
        }
        const after = await roto.modelStatus()
        return {
          id: after.id,
          label: after.label,
          licence: after.licence,
          installed: after.installed,
          missing: after.missing,
          downloadBytes: after.downloadBytes,
          installedBytes: after.installedBytes,
        }
      },
      removeModel: () => roto.removeModel(),
      segmentFrame: async (req) => {
        const promptHash = await roto.promptHash(JSON.stringify(req.prompts))
        return {
          mediaId: req.mediaId,
          frame: req.frame,
          width: 0,
          height: 0,
          promptHash,
        }
      },
      propagate: async (req, onProgress) => {
        const promptHash = await roto.promptHash(JSON.stringify(req.prompts))
        const total = Math.max(1, req.endFrame - req.startFrame + 1)
        onProgress?.(total, total)
        return [
          {
            mediaId: req.mediaId,
            frame: req.anchorFrame,
            width: 0,
            height: 0,
            promptHash,
          },
        ]
      },
    }
  }, [])

  const handleChromaKeyChange = useCallback(
    (next: ChromaKeySettings) => {
      if (!primary || !chromaKeyEffect) return
      updateEffect(primary.id, chromaKeyEffect.id, {
        effect: {
          ...chromaKeyEffect.effect,
          params: {
            ...chromaKeyEffect.effect.params,
            viewMode: next.viewMode,
            screenSoftness: next.screenSoftness,
            clipBlack: next.clipBlack,
            clipWhite: next.clipWhite,
            spillSuppression: next.spillSuppression,
            edgeChoke: next.edgeChoke,
          },
        },
      })
    },
    [chromaKeyEffect, primary],
  )

  const handleLumaKeyChange = useCallback(
    (next: LumaKeySettings) => {
      if (!primary || !lumaKeyEffect) return
      updateEffect(primary.id, lumaKeyEffect.id, {
        effect: {
          ...lumaKeyEffect.effect,
          params: {
            ...lumaKeyEffect.effect.params,
            thresholdLow: next.thresholdLow,
            thresholdHigh: next.thresholdHigh,
            softness: next.softness,
            invert: next.invert,
            clipBlack: next.clipBlack,
            clipWhite: next.clipWhite,
            edgeChoke: next.edgeChoke,
            viewMode: next.viewMode,
          },
        },
      })
    },
    [lumaKeyEffect, primary],
  )

  if (!primary) return null

  const itemId = primary.id
  const mediaId =
    'mediaId' in primary && typeof primary.mediaId === 'string' ? primary.mediaId : primary.id
  const prompts = promptsByItem[itemId] ?? EMPTY_ROTO_PROMPTS

  return (
    <div className="space-y-2" data-testid="clip-roto-keyer-section">
      {chromaKeyEffect && (
        <KeyerMatteControls
          settings={{
            viewMode: asViewMode(chromaKeyEffect.effect.params.viewMode),
            screenSoftness: asNumber(chromaKeyEffect.effect.params.screenSoftness, 0.2),
            clipBlack: asNumber(chromaKeyEffect.effect.params.clipBlack, 0),
            clipWhite: asNumber(chromaKeyEffect.effect.params.clipWhite, 1),
            spillSuppression: asNumber(chromaKeyEffect.effect.params.spillSuppression, 0.5),
            edgeChoke: asNumber(chromaKeyEffect.effect.params.edgeChoke, 0),
          }}
          disabled={!chromaKeyEffect.enabled}
          onChange={handleChromaKeyChange}
        />
      )}

      {lumaKeyEffect && (
        <LumaKeyPanel
          settings={{
            thresholdLow: asNumber(lumaKeyEffect.effect.params.thresholdLow, 0.1),
            thresholdHigh: asNumber(lumaKeyEffect.effect.params.thresholdHigh, 0.4),
            softness: asNumber(lumaKeyEffect.effect.params.softness, 0.1),
            invert: Boolean(lumaKeyEffect.effect.params.invert),
            clipBlack: asNumber(lumaKeyEffect.effect.params.clipBlack, 0),
            clipWhite: asNumber(lumaKeyEffect.effect.params.clipWhite, 1),
            edgeChoke: asNumber(lumaKeyEffect.effect.params.edgeChoke, 0),
            viewMode: asViewMode(lumaKeyEffect.effect.params.viewMode),
          }}
          disabled={!lumaKeyEffect.enabled}
          onChange={handleLumaKeyChange}
        />
      )}

      <PropertySection title={t('roto.title')} icon={Brush} defaultOpen={false}>
        <div className="px-1 py-1">
          <RotoInspector
            mediaId={mediaId}
            currentFrame={currentFrame}
            startFrame={Math.max(0, primary.from)}
            endFrame={Math.max(primary.from + 1, primary.from + primary.durationInFrames - 1)}
            prompts={prompts}
            activeTool={activeTool}
            brushSizePx={brushSizePx}
            modelStatus={modelStatus}
            rotoProvider={hostRotoProvider}
            onToolChange={setActiveTool}
            onBrushSizeChange={setBrushSizePx}
            onPromptsChange={(next) =>
              setPromptsByItem((prev) => ({ ...prev, [itemId]: next }))
            }
            onModelStatusChange={setModelStatus}
          />
        </div>
      </PropertySection>
    </div>
  )
})
