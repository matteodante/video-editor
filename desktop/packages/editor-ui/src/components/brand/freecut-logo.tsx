import { getBrandExtension } from '@/extensions'

interface FreeCutLogoProps {
  variant?: 'full' | 'icon'
  size?: 'sm' | 'md' | 'lg'
  className?: string
}

export function FreeCutLogo({ variant = 'full', size = 'md', className }: FreeCutLogoProps) {
  const { Logo } = getBrandExtension()
  return <Logo variant={variant} size={size} className={className} />
}
