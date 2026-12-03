import { useEffect, useState } from 'react'

const CODE_FOR_PUNCTUATION_TOKEN: Record<string, string> = {
  backquote: 'Backquote',
  minus: 'Minus',
  equal: 'Equal',
  bracketleft: 'BracketLeft',
  bracketright: 'BracketRight',
  backslash: 'Backslash',
  semicolon: 'Semicolon',
  quote: 'Quote',
  comma: 'Comma',
  period: 'Period',
  slash: 'Slash',
}

function codeForToken(token: string): string | null {
  if (/^[a-z]$/.test(token)) return `Key${token.toUpperCase()}`
  if (/^[0-9]$/.test(token)) return `Digit${token}`
  return CODE_FOR_PUNCTUATION_TOKEN[token] ?? null
}

interface KeyboardLayoutApi {
  getLayoutMap?: () => Promise<Map<string, string>>
}

export interface KeyboardLayoutLabels {
  labelForToken: (token: string) => string | null
  isNativeLayout: boolean
}

export function useKeyboardLayoutLabels(): KeyboardLayoutLabels {
  const [layoutMap, setLayoutMap] = useState<Map<string, string> | null>(null)

  useEffect(() => {
    const keyboard = (navigator as Navigator & { keyboard?: KeyboardLayoutApi }).keyboard
    if (!keyboard?.getLayoutMap) {
      return
    }

    let cancelled = false
    keyboard
      .getLayoutMap()
      .then((map) => {
        if (!cancelled) setLayoutMap(map)
      })
      .catch(() => {
        // Layout unavailable (permission policy, non-secure context) — keep US labels.
      })

    return () => {
      cancelled = true
    }
  }, [])

  return {
    isNativeLayout: layoutMap !== null,
    labelForToken: (token) => {
      if (!layoutMap) return null
      const code = codeForToken(token)
      if (!code) return null
      const label = layoutMap.get(code)
      if (!label) return null
      return label.length === 1 ? label.toUpperCase() : label
    },
  }
}
