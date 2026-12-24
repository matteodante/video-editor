import type { ComponentProps, SyntheticEvent } from 'react'
import { NameField } from './name-field'

const keepFromRow = (event: SyntheticEvent) => event.stopPropagation()

/** The field that takes the place of a name while it is changed: `onClose` runs when it is left. */
export function InlineNameField({
  onClose,
  ...props
}: ComponentProps<typeof NameField> & { onClose: () => void }) {
  return (
    <span className="contents" onBlur={onClose}>
      <NameField
        {...props}
        autoFocus
        onFocus={(event) => event.currentTarget.select()}
        onMouseDown={keepFromRow}
        onClick={keepFromRow}
        onDoubleClick={keepFromRow}
      />
    </span>
  )
}
