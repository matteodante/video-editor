import { loadFont as nativeLoadFont, loadFonts as nativeLoadFonts } from '@/shared/typography/fonts'

export function loadFont(fontName: string): string {
  return nativeLoadFont(fontName)
}

export function loadFonts(fontNames: string[]): string[] {
  return nativeLoadFonts(fontNames)
}
