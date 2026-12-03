import { useSyncExternalStore } from 'react'
import type { BrandExtension, EditorExtensions, LogoProps } from '@editor/host-bridge'
import { applyI18nOverrides } from './i18n'

function DefaultLogo({ variant = 'full', size = 'md', className = '' }: LogoProps) {
  const heightClass = size === 'sm' ? 'h-5 text-sm' : size === 'lg' ? 'h-8 text-xl' : 'h-6 text-base'
  return (
    <span className={`inline-flex items-center gap-2 font-semibold tracking-tight select-none ${heightClass} ${className}`}>
      <span className="inline-flex h-5 w-5 items-center justify-center rounded bg-primary text-[11px] font-bold text-primary-foreground">
        VE
      </span>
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
