import { useTranslation } from 'react-i18next'
import type { DirectLinkableProperty } from '@/types/keyframe'
import { getExpressionPresets, type ExpressionPresetGroup } from './dopesheet-expression-catalog'

const PRESET_GROUPS: readonly ExpressionPresetGroup[] = ['Adjust', 'Motion', 'Timing']

interface DopesheetExpressionPresetsMenuProps {
  property: DirectLinkableProperty
  onSelect: (source: string) => void
}

export function DopesheetExpressionPresetsMenu({
  property,
  onSelect,
}: DopesheetExpressionPresetsMenuProps) {
  const { t } = useTranslation()
  const presets = getExpressionPresets(property)

  return (
    <select
      aria-label={t('expressions.editor.presetsLabel')}
      defaultValue=""
      className="h-7 min-w-0 max-w-48 shrink-0 rounded-md border border-border bg-background px-2 text-[10px] text-muted-foreground outline-none hover:text-foreground focus:border-ring"
      onChange={(event) => {
        onSelect(event.currentTarget.value)
        event.currentTarget.value = ''
      }}
    >
      <option value="" disabled>
        {t('expressions.editor.presets')}
      </option>
      {PRESET_GROUPS.map((group) => {
        const groupedPresets = presets.filter((preset) => preset.group === group)
        if (groupedPresets.length === 0) return null
        return (
          <optgroup key={group} label={t(`expressions.presets.groups.${group.toLowerCase()}`)}>
            {groupedPresets.map((preset) => (
              <option
                key={preset.key}
                value={preset.source}
                title={t(`${preset.key}.description`, preset.values)}
              >
                {t(`${preset.key}.label`)}
              </option>
            ))}
          </optgroup>
        )
      })}
    </select>
  )
}
