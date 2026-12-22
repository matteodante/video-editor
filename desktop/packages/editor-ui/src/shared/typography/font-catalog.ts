export interface FontCatalogEntry {
  value: string
  label: string
  family: string
  weights: readonly number[]
}

export const DEFAULT_TEXT_FONT_FAMILY = 'Inter'

export const FONT_CATALOG: readonly FontCatalogEntry[] = [
  {
    value: 'Inter',
    label: 'Inter',
    family: 'Inter',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Roboto',
    label: 'Roboto',
    family: 'Roboto',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Montserrat',
    label: 'Montserrat',
    family: 'Montserrat',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Oswald',
    label: 'Oswald',
    family: 'Oswald',
    weights: [200, 300, 400, 500, 600, 700],
  },
  {
    value: 'Playfair Display',
    label: 'Playfair Display',
    family: 'Playfair Display',
    weights: [400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Poppins',
    label: 'Poppins',
    family: 'Poppins',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Open Sans',
    label: 'Open Sans',
    family: 'Open Sans',
    weights: [300, 400, 500, 600, 700, 800],
  },
  {
    value: 'Lato',
    label: 'Lato',
    family: 'Lato',
    weights: [100, 300, 400, 700, 900],
  },
  {
    value: 'Raleway',
    label: 'Raleway',
    family: 'Raleway',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Nunito',
    label: 'Nunito',
    family: 'Nunito',
    weights: [200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Merriweather',
    label: 'Merriweather',
    family: 'Merriweather',
    weights: [300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'DM Sans',
    label: 'DM Sans',
    family: 'DM Sans',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Work Sans',
    label: 'Work Sans',
    family: 'Work Sans',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Fira Sans',
    label: 'Fira Sans',
    family: 'Fira Sans',
    weights: [100, 200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Space Grotesk',
    label: 'Space Grotesk',
    family: 'Space Grotesk',
    weights: [300, 400, 500, 600, 700],
  },
  {
    value: 'Bricolage Grotesque',
    label: 'Bricolage Grotesque',
    family: 'Bricolage Grotesque',
    weights: [200, 300, 400, 500, 600, 700, 800],
  },
  {
    value: 'Bebas Neue',
    label: 'Bebas Neue',
    family: 'Bebas Neue',
    weights: [400],
  },
  {
    value: 'Anton',
    label: 'Anton',
    family: 'Anton',
    weights: [400],
  },
  {
    value: 'Source Code Pro',
    label: 'Source Code Pro',
    family: 'Source Code Pro',
    weights: [200, 300, 400, 500, 600, 700, 800, 900],
  },
  {
    value: 'Roboto Mono',
    label: 'Roboto Mono',
    family: 'Roboto Mono',
    weights: [100, 200, 300, 400, 500, 600, 700],
  },
  {
    value: 'Dancing Script',
    label: 'Dancing Script',
    family: 'Dancing Script',
    weights: [400, 500, 600, 700],
  },
]
