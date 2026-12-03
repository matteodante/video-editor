import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Eye, MessageSquareText, Palette, Sparkles, Type } from 'lucide-react'
import { cn } from '@/shared/ui/cn'
import type { SceneMatchSignals } from '../utils/rank'

const TEXT_TIER_STRONG = 0.5
const TEXT_TIER_GOOD = 0.4
const TEXT_TIER_FAIR = 0.3

const IMAGE_TIER_STRONG = 0.3
const IMAGE_TIER_GOOD = 0.25
const IMAGE_TIER_FAIR = 0.22

type Tier = 'strong' | 'good' | 'fair'

function scoreTier(
  score: number,
  thresholds: { strong: number; good: number; fair: number },
): Tier | null {
  if (score >= thresholds.strong) return 'strong'
  if (score >= thresholds.good) return 'good'
  if (score >= thresholds.fair) return 'fair'
  return null
}

function tierLabel(tier: Tier, t: (key: string) => string): string {
  switch (tier) {
    case 'strong':
      return t('sceneBrowser.matchTiers.strong')
    case 'good':
      return t('sceneBrowser.matchTiers.good')
    case 'fair':
      return t('sceneBrowser.matchTiers.fair')
  }
}

function calibratedFraction(score: number, floor: number, ceiling: number): number {
  if (ceiling <= floor) return 0
  return Math.max(0, Math.min(1, (score - floor) / (ceiling - floor)))
}

function textFraction(score: number): number {
  return calibratedFraction(score, TEXT_TIER_FAIR, 0.6)
}

function imageFraction(score: number): number {
  return calibratedFraction(score, IMAGE_TIER_FAIR, 0.35)
}

interface SceneMatchBadgesProps {
  signals: SceneMatchSignals
  score: number
  rank?: 'top' | 'default'
  className?: string
}

export const SceneMatchBadges = memo(function SceneMatchBadges({
  signals,
  score,
  rank = 'default',
  className,
}: SceneMatchBadgesProps) {
  const { t } = useTranslation()
  const chips: React.ReactNode[] = []
  const isTopRank = rank === 'top'

  if (signals.ranker === 'keyword' && signals.keywordMatched) {
    chips.push(
      <Chip
        key="keyword"
        tone="keyword"
        icon={<Type className="h-2.5 w-2.5" />}
        label={t('sceneBrowser.match.keyword')}
        hint={t('sceneBrowser.match.keywordHint', { score: score.toFixed(2) })}
      />,
    )
  }

  if (signals.ranker === 'semantic') {
    const textScore = signals.textScore
    const imageScore = signals.imageScore
    const textTier =
      typeof textScore === 'number'
        ? scoreTier(textScore, {
            strong: TEXT_TIER_STRONG,
            good: TEXT_TIER_GOOD,
            fair: TEXT_TIER_FAIR,
          })
        : null
    const imageTier =
      typeof imageScore === 'number'
        ? scoreTier(imageScore, {
            strong: IMAGE_TIER_STRONG,
            good: IMAGE_TIER_GOOD,
            fair: IMAGE_TIER_FAIR,
          })
        : null

    if (textTier) {
      chips.push(
        <Chip
          key="semantic-text"
          tone="text"
          icon={<MessageSquareText className="h-2.5 w-2.5" />}
          label={t('sceneBrowser.match.meaningWithTier', { tier: tierLabel(textTier, t) })}
          hint={t('sceneBrowser.match.textEmbeddingHint', { score: (textScore ?? 0).toFixed(3) })}
        />,
      )
    }
    if (imageTier) {
      chips.push(
        <Chip
          key="semantic-image"
          tone="visual"
          icon={<Eye className="h-2.5 w-2.5" />}
          label={t('sceneBrowser.match.visualWithTier', { tier: tierLabel(imageTier, t) })}
          hint={t('sceneBrowser.match.clipHint', { score: (imageScore ?? 0).toFixed(3) })}
        />,
      )
    }
    if (signals.colorMatch) {
      chips.push(
        <Chip
          key="semantic-color"
          tone="palette"
          icon={<Palette className="h-2.5 w-2.5" />}
          label={t('sceneBrowser.match.colorWithName', { color: signals.colorMatch })}
          hint={t('sceneBrowser.match.paletteColorHint', { color: signals.colorMatch })}
        />,
      )
    }
    if (typeof signals.paletteDistance === 'number') {
      chips.push(
        <Chip
          key="palette-similar"
          tone="palette"
          icon={<Palette className="h-2.5 w-2.5" />}
          label={t('sceneBrowser.match.paletteDistance', {
            distance: signals.paletteDistance.toFixed(1),
          })}
          hint={t('sceneBrowser.match.paletteDistanceHint')}
        />,
      )
    }

    if (!textTier && !imageTier && !signals.colorMatch && signals.paletteDistance === undefined) {
      chips.push(
        <Chip
          key="semantic-weak"
          tone="text"
          icon={<Sparkles className="h-2.5 w-2.5" />}
          label={t('sceneBrowser.match.belowThreshold')}
          hint={t('sceneBrowser.match.cosineHint', { score: score.toFixed(3) })}
        />,
      )
    }
  }

  if (chips.length === 0 && !isTopRank) return null

  return (
    <div className={cn('flex flex-wrap items-center gap-1', className)}>
      {isTopRank && (
        <Chip
          tone="top"
          icon={<Sparkles className="h-2.5 w-2.5" />}
          label={t('sceneBrowser.match.top')}
          hint={t('sceneBrowser.match.topHint')}
        />
      )}
      {chips}
    </div>
  )
})

interface ChipProps {
  tone: 'keyword' | 'text' | 'visual' | 'top' | 'palette'
  icon: React.ReactNode
  label: string
  hint?: string
}

function Chip({ tone, icon, label, hint }: ChipProps) {
  const cls = (() => {
    switch (tone) {
      case 'keyword':
        return 'bg-amber-400/15 text-amber-300 border-amber-400/30'
      case 'text':
        return 'bg-sky-400/15 text-sky-300 border-sky-400/30'
      case 'visual':
        return 'bg-purple-400/15 text-purple-300 border-purple-400/30'
      case 'palette':
        return 'bg-emerald-400/15 text-emerald-300 border-emerald-400/30'
      case 'top':
        return 'bg-primary/15 text-primary border-primary/40'
    }
  })()

  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded-full border px-1.5 py-[1px] text-[9.5px] font-medium leading-none',
        cls,
      )}
      title={hint}
    >
      {icon}
      {label}
    </span>
  )
}

export const SceneMatchStrength = memo(function SceneMatchStrength({
  signals,
  score,
}: {
  signals: SceneMatchSignals
  score: number
}) {
  if (signals.ranker === 'keyword') {
    return (
      <div className="h-0.5 w-full overflow-hidden rounded-full bg-amber-400/10">
        <div
          className="h-full bg-amber-400/70"
          style={{ width: `${Math.max(20, Math.min(100, score * 100))}%` }}
        />
      </div>
    )
  }

  const hasTextScore = typeof signals.textScore === 'number'
  const hasImageScore = typeof signals.imageScore === 'number'

  if (!hasTextScore && !hasImageScore) return null

  const textPct = hasTextScore ? textFraction(signals.textScore!) : 0
  const imagePct = hasImageScore ? imageFraction(signals.imageScore!) : 0

  return (
    <div className="flex h-0.5 w-full gap-0.5">
      <div className="flex-1 overflow-hidden rounded-full bg-sky-400/10">
        <div className="h-full bg-sky-400/70" style={{ width: `${textPct * 100}%` }} />
      </div>
      <div className="flex-1 overflow-hidden rounded-full bg-purple-400/10">
        <div className="h-full bg-purple-400/70" style={{ width: `${imagePct * 100}%` }} />
      </div>
    </div>
  )
})
