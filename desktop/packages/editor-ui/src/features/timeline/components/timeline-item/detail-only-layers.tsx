import type { ReactNode } from 'react'

interface DetailOnlyLayersProps {
  isCompactShell: boolean
  children: ReactNode
}

export function DetailOnlyLayers({ isCompactShell, children }: DetailOnlyLayersProps) {
  if (isCompactShell) return null
  return children
}
