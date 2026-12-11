import { ArrowLeft } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { cn } from '@/shared/ui/cn'
import type { DirectLinkableProperty } from '@/types/keyframe'
import {
  EXPRESSION_GUIDE_ITEMS,
  EXPRESSION_GUIDE_SECTIONS,
  getExpressionPresets,
  type ExpressionGuideSectionId,
} from './dopesheet-expression-catalog'

interface DopesheetExpressionGuideProps {
  property: DirectLinkableProperty
  onApplyPreset: (source: string) => void
  onClose: () => void
}

export function DopesheetExpressionGuide({
  property,
  onApplyPreset,
  onClose,
}: DopesheetExpressionGuideProps) {
  const { t } = useTranslation()
  const [activeSection, setActiveSection] = useState<ExpressionGuideSectionId>('basics')
  const presets = getExpressionPresets(property)

  return (
    <div
      className="flex min-h-0 flex-1 flex-col overflow-hidden rounded border border-border/70 bg-background/60"
      role="region"
      aria-label={t('expressions.editor.guide')}
    >
      <div className="flex min-h-6 flex-shrink-0 flex-wrap items-center gap-y-0.5 border-b border-border/60 px-1 py-0.5">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="h-5 shrink-0 gap-1 whitespace-nowrap px-1.5 text-[9px]"
          onClick={onClose}
          aria-label={t('expressions.editor.closeGuide')}
        >
          <ArrowLeft className="h-2.5 w-2.5 shrink-0" />
          {t('expressions.editor.syntax')}
        </Button>
        <div className="ml-1 flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto" role="tablist">
          {EXPRESSION_GUIDE_SECTIONS.map((section) => (
            <button
              key={section.id}
              type="button"
              role="tab"
              aria-selected={activeSection === section.id}
              className={cn(
                'h-5 shrink-0 whitespace-nowrap rounded px-1.5 text-[8px] text-muted-foreground hover:bg-accent hover:text-foreground',
                activeSection === section.id && 'bg-accent text-foreground',
              )}
              onClick={() => setActiveSection(section.id)}
            >
              {t(`expressions.guide.sections.${section.id}`)}
            </button>
          ))}
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-1.5" role="tabpanel">
        {activeSection === 'recipes' ? (
          <div className="grid grid-cols-2 gap-1">
            {presets.map((preset) => (
              <button
                key={preset.key}
                type="button"
                className="min-w-0 rounded border border-border/60 bg-background/70 px-1.5 py-1 text-left hover:border-sky-500/50 hover:bg-sky-500/5"
                title={`${t(`${preset.key}.description`, preset.values)}\n${preset.source}`}
                onClick={() => onApplyPreset(preset.source)}
              >
                <span className="block truncate text-[9px] text-foreground">
                  {t(`${preset.key}.label`)}
                </span>
                <span className="block truncate font-mono text-[8px] text-muted-foreground">
                  {preset.source}
                </span>
              </button>
            ))}
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-1">
            {EXPRESSION_GUIDE_ITEMS[activeSection].map((item) => {
              const description = t(`expressions.reference.${item.id}.description`)
              return (
                <div
                  key={item.id}
                  className="min-w-0 rounded border border-border/60 bg-background/70 px-1.5 py-1"
                  title={description}
                >
                  <div className="flex items-baseline gap-1">
                    <span className="shrink-0 text-[8px] font-medium text-foreground">
                      {t(`expressions.reference.${item.id}.title`)}
                    </span>
                    <code className="truncate text-[8px] text-sky-300">
                      {'syntax' in item ? item.syntax : t(item.syntaxKey)}
                    </code>
                  </div>
                  <div className="truncate text-[8px] text-muted-foreground">{description}</div>
                </div>
              )
            })}
          </div>
        )}
      </div>
    </div>
  )
}
