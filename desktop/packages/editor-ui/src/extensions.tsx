import { useSyncExternalStore } from 'react'
import type { BrandExtension, EditorExtensions, LogoProps } from '@editor/host-bridge'
import { applyI18nOverrides } from './i18n'

function DefaultLogo({ variant = 'full', size = 'md', className = '' }: LogoProps) {
  const heightClass = size === 'sm' ? 'h-5 text-sm' : size === 'lg' ? 'h-8 text-xl' : 'h-6 text-base'
  return (
    <span className={`inline-flex items-center gap-2 font-semibold tracking-tight select-none ${heightClass} ${className}`}>
      <svg viewBox="0 0 96 96" className="h-full w-auto shrink-0" role="img" aria-label="Video Editor">
        <rect width="96" height="96" rx="15" className="fill-primary" />
        <path className="fill-primary-foreground" d="M10 19h15l8 34 14-34h16L38 77H24zm59 0h17v13H63zM59 41h27v13H53zM49 63h37v14H43z" />
      </svg>
      {variant === 'full' && <span>Video Editor</span>}
    </span>
  )
}

const DEFAULT_BRAND: BrandExtension = {
  appName: 'Video Editor',
  Logo: DefaultLogo,
}

let currentExtensions: EditorExtensions = {}
const listeners = new Set<() => void>()

export function setEditorExtensions(extensions: EditorExtensions): void {
  currentExtensions = extensions
  applyI18nOverrides(extensions.i18nOverrides)
  if (typeof document !== 'undefined') {
    const vars = extensions.brand?.themeVars
    if (vars) {
      for (const [name, value] of Object.entries(vars)) {
        document.documentElement.style.setProperty(name, value)
      }
    }
    if (extensions.brand?.appName) {
      document.title = extensions.brand.appName
    }
  }
  for (const listener of listeners) listener()
}

export function getEditorExtensions(): EditorExtensions {
  return currentExtensions
}

export function getBrandExtension(): BrandExtension {
  return {
    ...DEFAULT_BRAND,
    ...currentExtensions.brand,
  }
}

export function useEditorExtensions(): EditorExtensions {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    () => currentExtensions,
    () => currentExtensions,
  )
}
