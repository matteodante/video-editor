type FontWeightLoader = () => Promise<unknown>

interface BundledCatalogFont {
  cssFamily: string
  weights: ReadonlyMap<number, FontWeightLoader>
}

function bundled(cssFamily: string, weights: Record<number, FontWeightLoader>): BundledCatalogFont {
  return {
    cssFamily,
    weights: new Map(Object.entries(weights).map(([weight, load]) => [Number(weight), load])),
  }
}

export const CATALOG_FONT_SOURCES: ReadonlyMap<string, BundledCatalogFont> = new Map([
  [
    'Inter',
    bundled('Inter', {
      100: () => import('@fontsource/inter/100.css'),
      200: () => import('@fontsource/inter/200.css'),
      300: () => import('@fontsource/inter/300.css'),
      400: () => import('@fontsource/inter/400.css'),
      500: () => import('@fontsource/inter/500.css'),
      600: () => import('@fontsource/inter/600.css'),
      700: () => import('@fontsource/inter/700.css'),
      800: () => import('@fontsource/inter/800.css'),
      900: () => import('@fontsource/inter/900.css'),
    }),
  ],
  [
    'Roboto',
    bundled('Roboto', {
      100: () => import('@fontsource/roboto/100.css'),
      200: () => import('@fontsource/roboto/200.css'),
      300: () => import('@fontsource/roboto/300.css'),
      400: () => import('@fontsource/roboto/400.css'),
      500: () => import('@fontsource/roboto/500.css'),
      600: () => import('@fontsource/roboto/600.css'),
      700: () => import('@fontsource/roboto/700.css'),
      800: () => import('@fontsource/roboto/800.css'),
      900: () => import('@fontsource/roboto/900.css'),
    }),
  ],
  [
    'Montserrat',
    bundled('Montserrat', {
      100: () => import('@fontsource/montserrat/100.css'),
      200: () => import('@fontsource/montserrat/200.css'),
      300: () => import('@fontsource/montserrat/300.css'),
      400: () => import('@fontsource/montserrat/400.css'),
      500: () => import('@fontsource/montserrat/500.css'),
      600: () => import('@fontsource/montserrat/600.css'),
      700: () => import('@fontsource/montserrat/700.css'),
      800: () => import('@fontsource/montserrat/800.css'),
      900: () => import('@fontsource/montserrat/900.css'),
    }),
  ],
  [
    'Oswald',
    bundled('Oswald', {
      200: () => import('@fontsource/oswald/200.css'),
      300: () => import('@fontsource/oswald/300.css'),
      400: () => import('@fontsource/oswald/400.css'),
      500: () => import('@fontsource/oswald/500.css'),
      600: () => import('@fontsource/oswald/600.css'),
      700: () => import('@fontsource/oswald/700.css'),
    }),
  ],
  [
    'Playfair Display',
    bundled('Playfair Display', {
      400: () => import('@fontsource/playfair-display/400.css'),
      500: () => import('@fontsource/playfair-display/500.css'),
      600: () => import('@fontsource/playfair-display/600.css'),
      700: () => import('@fontsource/playfair-display/700.css'),
      800: () => import('@fontsource/playfair-display/800.css'),
      900: () => import('@fontsource/playfair-display/900.css'),
    }),
  ],
  [
    'Poppins',
    bundled('Poppins', {
      100: () => import('@fontsource/poppins/100.css'),
      200: () => import('@fontsource/poppins/200.css'),
      300: () => import('@fontsource/poppins/300.css'),
      400: () => import('@fontsource/poppins/400.css'),
      500: () => import('@fontsource/poppins/500.css'),
      600: () => import('@fontsource/poppins/600.css'),
      700: () => import('@fontsource/poppins/700.css'),
      800: () => import('@fontsource/poppins/800.css'),
      900: () => import('@fontsource/poppins/900.css'),
    }),
  ],
  [
    'Open Sans',
    bundled('Open Sans', {
      300: () => import('@fontsource/open-sans/300.css'),
      400: () => import('@fontsource/open-sans/400.css'),
      500: () => import('@fontsource/open-sans/500.css'),
      600: () => import('@fontsource/open-sans/600.css'),
      700: () => import('@fontsource/open-sans/700.css'),
      800: () => import('@fontsource/open-sans/800.css'),
    }),
  ],
  [
    'Lato',
    bundled('Lato', {
      100: () => import('@fontsource/lato/100.css'),
      300: () => import('@fontsource/lato/300.css'),
      400: () => import('@fontsource/lato/400.css'),
      700: () => import('@fontsource/lato/700.css'),
      900: () => import('@fontsource/lato/900.css'),
    }),
  ],
  [
    'Raleway',
    bundled('Raleway', {
      100: () => import('@fontsource/raleway/100.css'),
      200: () => import('@fontsource/raleway/200.css'),
      300: () => import('@fontsource/raleway/300.css'),
      400: () => import('@fontsource/raleway/400.css'),
      500: () => import('@fontsource/raleway/500.css'),
      600: () => import('@fontsource/raleway/600.css'),
      700: () => import('@fontsource/raleway/700.css'),
      800: () => import('@fontsource/raleway/800.css'),
      900: () => import('@fontsource/raleway/900.css'),
    }),
  ],
  [
    'Nunito',
    bundled('Nunito', {
      200: () => import('@fontsource/nunito/200.css'),
      300: () => import('@fontsource/nunito/300.css'),
      400: () => import('@fontsource/nunito/400.css'),
      500: () => import('@fontsource/nunito/500.css'),
      600: () => import('@fontsource/nunito/600.css'),
      700: () => import('@fontsource/nunito/700.css'),
      800: () => import('@fontsource/nunito/800.css'),
      900: () => import('@fontsource/nunito/900.css'),
    }),
  ],
  [
    'Merriweather',
    bundled('Merriweather', {
      300: () => import('@fontsource/merriweather/300.css'),
      400: () => import('@fontsource/merriweather/400.css'),
      500: () => import('@fontsource/merriweather/500.css'),
      600: () => import('@fontsource/merriweather/600.css'),
      700: () => import('@fontsource/merriweather/700.css'),
      800: () => import('@fontsource/merriweather/800.css'),
      900: () => import('@fontsource/merriweather/900.css'),
    }),
  ],
  [
    'DM Sans',
    bundled('DM Sans', {
      100: () => import('@fontsource/dm-sans/100.css'),
      200: () => import('@fontsource/dm-sans/200.css'),
      300: () => import('@fontsource/dm-sans/300.css'),
      400: () => import('@fontsource/dm-sans/400.css'),
      500: () => import('@fontsource/dm-sans/500.css'),
      600: () => import('@fontsource/dm-sans/600.css'),
      700: () => import('@fontsource/dm-sans/700.css'),
      800: () => import('@fontsource/dm-sans/800.css'),
      900: () => import('@fontsource/dm-sans/900.css'),
    }),
  ],
  [
    'Work Sans',
    bundled('Work Sans', {
      100: () => import('@fontsource/work-sans/100.css'),
      200: () => import('@fontsource/work-sans/200.css'),
      300: () => import('@fontsource/work-sans/300.css'),
      400: () => import('@fontsource/work-sans/400.css'),
      500: () => import('@fontsource/work-sans/500.css'),
      600: () => import('@fontsource/work-sans/600.css'),
      700: () => import('@fontsource/work-sans/700.css'),
      800: () => import('@fontsource/work-sans/800.css'),
      900: () => import('@fontsource/work-sans/900.css'),
    }),
  ],
  [
    'Fira Sans',
    bundled('Fira Sans', {
      100: () => import('@fontsource/fira-sans/100.css'),
      200: () => import('@fontsource/fira-sans/200.css'),
      300: () => import('@fontsource/fira-sans/300.css'),
      400: () => import('@fontsource/fira-sans/400.css'),
      500: () => import('@fontsource/fira-sans/500.css'),
      600: () => import('@fontsource/fira-sans/600.css'),
      700: () => import('@fontsource/fira-sans/700.css'),
      800: () => import('@fontsource/fira-sans/800.css'),
      900: () => import('@fontsource/fira-sans/900.css'),
    }),
  ],
  [
    'Space Grotesk',
    bundled('Space Grotesk', {
      300: () => import('@fontsource/space-grotesk/300.css'),
      400: () => import('@fontsource/space-grotesk/400.css'),
      500: () => import('@fontsource/space-grotesk/500.css'),
      600: () => import('@fontsource/space-grotesk/600.css'),
      700: () => import('@fontsource/space-grotesk/700.css'),
    }),
  ],
  [
    'Bricolage Grotesque',
    bundled('Bricolage Grotesque', {
      200: () => import('@fontsource/bricolage-grotesque/200.css'),
      300: () => import('@fontsource/bricolage-grotesque/300.css'),
      400: () => import('@fontsource/bricolage-grotesque/400.css'),
      500: () => import('@fontsource/bricolage-grotesque/500.css'),
      600: () => import('@fontsource/bricolage-grotesque/600.css'),
      700: () => import('@fontsource/bricolage-grotesque/700.css'),
      800: () => import('@fontsource/bricolage-grotesque/800.css'),
    }),
  ],
  [
    'Bebas Neue',
    bundled('Bebas Neue', {
      400: () => import('@fontsource/bebas-neue/400.css'),
    }),
  ],
  [
    'Anton',
    bundled('Anton', {
      400: () => import('@fontsource/anton/400.css'),
    }),
  ],
  [
    'Source Code Pro',
    bundled('Source Code Pro', {
      200: () => import('@fontsource/source-code-pro/200.css'),
      300: () => import('@fontsource/source-code-pro/300.css'),
      400: () => import('@fontsource/source-code-pro/400.css'),
      500: () => import('@fontsource/source-code-pro/500.css'),
      600: () => import('@fontsource/source-code-pro/600.css'),
      700: () => import('@fontsource/source-code-pro/700.css'),
      800: () => import('@fontsource/source-code-pro/800.css'),
      900: () => import('@fontsource/source-code-pro/900.css'),
    }),
  ],
  [
    'Roboto Mono',
    bundled('Roboto Mono', {
      100: () => import('@fontsource/roboto-mono/100.css'),
      200: () => import('@fontsource/roboto-mono/200.css'),
      300: () => import('@fontsource/roboto-mono/300.css'),
      400: () => import('@fontsource/roboto-mono/400.css'),
      500: () => import('@fontsource/roboto-mono/500.css'),
      600: () => import('@fontsource/roboto-mono/600.css'),
      700: () => import('@fontsource/roboto-mono/700.css'),
    }),
  ],
  [
    'Dancing Script',
    bundled('Dancing Script', {
      400: () => import('@fontsource/dancing-script/400.css'),
      500: () => import('@fontsource/dancing-script/500.css'),
      600: () => import('@fontsource/dancing-script/600.css'),
      700: () => import('@fontsource/dancing-script/700.css'),
    }),
  ],
])
