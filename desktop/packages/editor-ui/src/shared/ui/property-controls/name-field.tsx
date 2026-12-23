import type { InputHTMLAttributes } from 'react'
import { useTypedText } from './use-typed-text'

interface NameFieldProps extends Omit<
  InputHTMLAttributes<HTMLInputElement>,
  'type' | 'value' | 'onChange' | 'onBlur' | 'onKeyDown'
> {
  name: string
  onRename: (name: string) => void
}

/** The name of something, stored as one undo step. An emptied name and Escape bring back the old one. */
export function NameField({ name, onRename, ...props }: NameFieldProps) {
  const typed = useTypedText(name, (text) => {
    const next = text.trim()
    if (!next || next === name) return false
    onRename(next)
    return true
  })

  return (
    <input
      {...props}
      type="text"
      value={typed.draft ?? name}
      onChange={(event) => typed.type(event.target.value)}
      onBlur={typed.leave}
      onKeyDown={(event) => {
        if (event.key === 'Escape') typed.drop()
        if (event.key === 'Enter' || event.key === 'Escape') event.currentTarget.blur()
      }}
    />
  )
}
