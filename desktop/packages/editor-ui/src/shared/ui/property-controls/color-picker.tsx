import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type KeyboardEvent,
} from 'react'
import { Pipette, RotateCcw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { HexAlphaColorPicker, HexColorPicker } from 'react-colorful'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { AppEyedropperOverlay } from './app-eyedropper'
import { PropertyRow } from './property-row'

const NON_HEX_CHARS = /[^0-9a-fA-F]/g

const LEGACY_CSS_COLOR_HEX: Readonly<Record<string, string>> = {
  'oklch(0.65 0.20 250)': '#3B82F6',
  'oklch(0.65 0.20 30)': '#EF4444',
  'oklch(0.70 0.20 140)': '#22C55E',
  'oklch(0.70 0.18 85)': '#F59E0B',
  'oklch(0.60 0.20 310)': '#A855F7',
  'oklch(0.70 0.15 180)': '#06B6D4',
}

const resolvedCssColorCache = new Map<string, string>()
let cachedColorCtx: CanvasRenderingContext2D | null | undefined

function getColorCanvasContext(): CanvasRenderingContext2D | null {
  if (typeof document === 'undefined') return null
  if (cachedColorCtx !== undefined) return cachedColorCtx
  const canvas = document.createElement('canvas')
  canvas.width = 1
  canvas.height = 1
  cachedColorCtx = canvas.getContext('2d', { willReadFrequently: true })
  return cachedColorCtx
}

function isSupportedCssColor(ctx: CanvasRenderingContext2D, value: string): boolean {
  // A detached canvas can resolve currentColor to black without the caller's context.
  if (/\bcurrentcolor\b|\bvar\(/i.test(value)) return false
  ctx.fillStyle = '#010203'
  ctx.fillStyle = value
  const first = ctx.fillStyle
  ctx.fillStyle = '#fefdfc'
  ctx.fillStyle = value
  return first === ctx.fillStyle
}

function resolveHexForPicker(color: string, allowAlpha = false): string {
  const trimmed = color.trim()
  if (!trimmed) return ''
  if (trimmed.startsWith('#')) return trimmed
  const mapped = Object.hasOwn(LEGACY_CSS_COLOR_HEX, trimmed) && LEGACY_CSS_COLOR_HEX[trimmed]
  if (mapped) return mapped
  const key = `${allowAlpha ? 'a:' : 'o:'}${trimmed}`
  const cached = resolvedCssColorCache.get(key)
  if (cached !== undefined) return cached
  const ctx = getColorCanvasContext()
  if (!ctx || !isSupportedCssColor(ctx, trimmed)) return ''
  ctx.clearRect(0, 0, 1, 1)
  ctx.fillRect(0, 0, 1, 1)
  const data = ctx.getImageData(0, 0, 1, 1).data
  const toHex = (n: number) => n.toString(16).padStart(2, '0')
  const rgb = `#${toHex(data[0]!)}${toHex(data[1]!)}${toHex(data[2]!)}`
  const alpha = data[3]!
  const hex = alpha === 0
    ? (allowAlpha ? '#00000000' : '')
    : allowAlpha && alpha < 255 ? rgb + toHex(alpha) : rgb
  if (resolvedCssColorCache.size > 256) resolvedCssColorCache.clear()
  resolvedCssColorCache.set(key, hex)
  return hex
}

function normalizeHexDraft(color: string, maxDigits: number): string {
  const hex = resolveHexForPicker(color, maxDigits === 8)
  return hex.startsWith('#') ? hex.slice(1).replace(NON_HEX_CHARS, '').slice(0, maxDigits) : ''
}

function isCompleteHex(draft: string, allowAlpha: boolean): boolean {
  if (draft.length === 3 || draft.length === 6) return true
  return allowAlpha && (draft.length === 4 || draft.length === 8)
}

function withPreservedAlpha(pickedHex: string, current: string): string {
  const digits = current.startsWith('#') ? current.slice(1) : ''
  if (digits.length === 8) return pickedHex + digits.slice(6)
  if (digits.length === 4) {
    const a = digits.slice(3)
    return pickedHex + a + a
  }
  return pickedHex
}

interface HexInputProps {
  color: string
  onLiveChange: (color: string) => void
  onCommit: (color: string) => void
  onCancel: () => void
  allowAlpha?: boolean
  disabled?: boolean
  className?: string
}

function HexInput({
  color,
  onLiveChange,
  onCommit,
  onCancel,
  allowAlpha,
  disabled,
  className,
}: HexInputProps) {
  const maxDigits = allowAlpha ? 8 : 6
  const [draft, setDraft] = useState(() => normalizeHexDraft(color, maxDigits))
  const isFocusedRef = useRef(false)
  const skipBlurCommitRef = useRef(false)
  const editedRef = useRef(false)

  useEffect(() => {
    if (!isFocusedRef.current) setDraft(normalizeHexDraft(color, maxDigits))
  }, [color, maxDigits])

  const handleChange = useCallback(
    (e: ChangeEvent<HTMLInputElement>) => {
      const next = e.target.value.replace(NON_HEX_CHARS, '').slice(0, maxDigits)
      editedRef.current = true
      setDraft(next)
      if (isCompleteHex(next, !!allowAlpha)) onLiveChange(`#${next}`)
      // `#123` on the way to `#1234ab` is not a choice: closing the picker now must not store it.
      else onCancel()
    },
    [onCancel, onLiveChange, allowAlpha, maxDigits],
  )

  const commit = useCallback(() => {
    if (!editedRef.current) return
    editedRef.current = false
    if (isCompleteHex(draft, !!allowAlpha)) {
      onCommit(`#${draft}`)
      return
    }
    onCancel()
    setDraft(normalizeHexDraft(color, maxDigits))
  }, [draft, color, onCancel, onCommit, allowAlpha, maxDigits])

  const handleKeyDown = useCallback(
    (e: KeyboardEvent<HTMLInputElement>) => {
      if (e.key === 'Enter') {
        e.preventDefault()
        commit()
        skipBlurCommitRef.current = true
        e.currentTarget.blur()
      } else if (e.key === 'Escape') {
        if (editedRef.current) onCancel()
        editedRef.current = false
        setDraft(normalizeHexDraft(color, maxDigits))
        skipBlurCommitRef.current = true
        e.currentTarget.blur()
      }
    },
    [commit, color, maxDigits, onCancel],
  )

  return (
    <input
      type="text"
      value={draft}
      onChange={handleChange}
      onFocus={() => {
        isFocusedRef.current = true
      }}
      onBlur={() => {
        isFocusedRef.current = false
        if (skipBlurCommitRef.current) {
          skipBlurCommitRef.current = false
          return
        }
        commit()
      }}
      onKeyDown={handleKeyDown}
      disabled={disabled}
      spellCheck={false}
      autoCapitalize="characters"
      autoComplete="off"
      className={className}
    />
  )
}

interface ColorPickerProps {
  color: string
  onChange: (color: string) => void
  onLiveChange?: (color: string) => void
  /** Takes the live colour back. Without it, the colour from before the edit is sent as a live one. */
  onLiveCancel?: () => void
  onReset?: () => void
  defaultColor?: string
  disabled?: boolean
  presets?: string[]
  label?: string
  ariaLabel?: string
  allowAlpha?: boolean
  /** The selected things have different colours: none is shown until one is chosen for all. */
  mixed?: boolean
}

export const ColorPicker = memo(function ColorPicker({
  color,
  onChange,
  onLiveChange,
  onLiveCancel,
  onReset,
  defaultColor,
  disabled,
  presets,
  label,
  ariaLabel,
  allowAlpha,
  mixed = false,
}: ColorPickerProps) {
  const { t } = useTranslation()
  const [localColor, setLocalColor] = useState(color)
  const [isOpen, setIsOpen] = useState(false)
  const [picking, setPicking] = useState(false)
  const touchedRef = useRef(false)
  const colorBeforeRef = useRef(color)
  const [chosen, setChosen] = useState(false)
  const showsMixed = mixed && !chosen
  const PickerSurface = allowAlpha ? HexAlphaColorPicker : HexColorPicker

  useEffect(() => {
    setLocalColor(color)
    setChosen(false)
  }, [color, mixed])

  const handleColorChange = useCallback(
    (newColor: string) => {
      if (!touchedRef.current) colorBeforeRef.current = color
      touchedRef.current = true
      setChosen(true)
      setLocalColor(newColor)
      onLiveChange?.(newColor)
    },
    [color, onLiveChange],
  )

  const handleCommit = useCallback(() => {
    if (!touchedRef.current) return
    touchedRef.current = false
    onChange(localColor)
  }, [localColor, onChange])

  const commitColor = useCallback(
    (newColor: string) => {
      touchedRef.current = false
      setChosen(true)
      setLocalColor(newColor)
      onChange(newColor)
    },
    [onChange],
  )

  /** The blur of a field that closes the picker comes after the picker has stored the same colour. */
  const commitHex = useCallback(
    (hex: string) => {
      if (touchedRef.current) commitColor(hex)
    },
    [commitColor],
  )

  const cancelHex = useCallback(() => {
    // Nothing was shown live before the code typed was complete.
    if (!touchedRef.current) return
    touchedRef.current = false
    setChosen(false)
    setLocalColor(colorBeforeRef.current)
    if (onLiveCancel) onLiveCancel()
    else onLiveChange?.(colorBeforeRef.current)
  }, [onLiveCancel, onLiveChange])

  const handleClose = useCallback(() => {
    handleCommit()
    setIsOpen(false)
  }, [handleCommit])

  const handlePresetClick = useCallback(
    (preset: string) => {
      touchedRef.current = false
      setChosen(true)
      setLocalColor(preset)
      onChange(preset)
    },
    [onChange],
  )

  const handleEyeDropper = useCallback(() => {
    setIsOpen(false)
    setPicking(true)
  }, [])

  const handlePicked = useCallback(
    (picked: string | null) => {
      setPicking(false)
      if (!picked) return
      const current = showsMixed ? '' : resolveHexForPicker(localColor, true)
      commitColor(allowAlpha ? withPreservedAlpha(picked, current) : picked)
    },
    [commitColor, allowAlpha, localColor, showsMixed],
  )

  const pickerContent = (
    <div className="flex items-center gap-1 w-full">
      <Popover
        open={isOpen && !disabled}
        onOpenChange={(open) => (open ? setIsOpen(true) : handleClose())}
      >
        <PopoverTrigger asChild>
          <button
            type="button"
            className={`flex-shrink-0 ${disabled ? 'opacity-50 cursor-not-allowed' : ''}`}
            disabled={disabled}
            aria-label={ariaLabel ?? label}
            title={t('common.openColorPicker')}
          >
            <div
              className="w-6 h-6 rounded border border-border"
              style={{
                background: showsMixed
                  ? 'linear-gradient(135deg, #808080 50%, #d0d0d0 50%)'
                  : localColor,
              }}
            />
          </button>
        </PopoverTrigger>
        <PopoverContent
          align="start"
          collisionPadding={8}
          className="p-2"
          onOpenAutoFocus={(event) => event.preventDefault()}
          onEscapeKeyDown={(event) => {
            // A code being typed takes back its own draft and leaves the picker open.
            if (event.target instanceof HTMLInputElement) event.preventDefault()
            else cancelHex()
          }}
        >
          {/* Preset color swatches */}
          {presets && presets.length > 0 && (
            <div className="flex gap-1 mb-2">
              {presets.map((preset) => (
                <button
                  key={preset}
                  type="button"
                  onClick={() => handlePresetClick(preset)}
                  className="w-6 h-6 rounded border border-border hover:ring-1 hover:ring-ring transition-[transform,box-shadow] duration-150 active:scale-90"
                  style={{ backgroundColor: preset }}
                  title={preset}
                />
              ))}
            </div>
          )}
          {/* Full color picker */}
          <PickerSurface color={showsMixed ? '' : resolveHexForPicker(localColor, allowAlpha)} onChange={handleColorChange} />
          {/* Editable hex field */}
          <label className="mt-2 flex items-center gap-0.5 bg-input border border-border rounded px-2 py-1 text-xs font-mono uppercase focus-within:ring-1 focus-within:ring-ring">
            <span className="text-muted-foreground select-none">#</span>
            <HexInput
              color={showsMixed ? '' : localColor}
              onLiveChange={handleColorChange}
              onCommit={commitHex}
              onCancel={cancelHex}
              allowAlpha={allowAlpha}
              className="min-w-0 flex-1 bg-transparent uppercase text-foreground outline-none"
            />
          </label>
        </PopoverContent>
      </Popover>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="h-6 w-6 flex-shrink-0"
        onClick={handleEyeDropper}
        disabled={disabled}
        title={t('common.pickColorFromApp')}
      >
        <Pipette className="w-3.5 h-3.5" />
      </Button>
      <label
        className={`flex min-w-0 flex-1 items-center gap-0.5 rounded px-1 py-0.5 text-xs font-mono uppercase hover:bg-muted/40 focus-within:bg-muted/60 focus-within:ring-1 focus-within:ring-ring ${disabled ? 'opacity-50 cursor-not-allowed' : ''}`}
      >
        <span className="text-muted-foreground select-none">#</span>
        <HexInput
          color={showsMixed ? '' : localColor}
          onLiveChange={handleColorChange}
          onCommit={commitHex}
          onCancel={cancelHex}
          allowAlpha={allowAlpha}
          disabled={disabled}
          className="min-w-0 flex-1 bg-transparent uppercase text-foreground outline-none"
        />
      </label>

      {onReset && defaultColor && color !== defaultColor && !disabled && (
        <Button
          variant="ghost"
          size="icon"
          className="h-7 w-7 flex-shrink-0"
          onClick={() => {
            touchedRef.current = false
            onReset()
          }}
          title={t('common.reset')}
        >
          <RotateCcw className="w-3.5 h-3.5" />
        </Button>
      )}

      {picking && <AppEyedropperOverlay onResolve={handlePicked} />}
    </div>
  )

  if (label) {
    return <PropertyRow label={label}>{pickerContent}</PropertyRow>
  }

  return pickerContent
})
