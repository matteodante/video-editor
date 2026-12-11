import type { DocPageContent } from '../docs-content'

const page = {
  order: 13,
  slug: 'effects-color',
  title: 'Effects and Color',
  description:
    'Add and stack GPU effects, grade with wheels and curves, read scopes, apply LUTs, and isolate corrections.',
  category: 'Creative Tools',
  related: ['keyframes', 'shapes-masks', 'properties', 'plugins'],
  sections: [
    {
      title: 'Add and manage effects',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Select a clip and open the **Effects** section in Properties.',
            'Use **Add Effect**, then search or pick from a category. You can also add built-in **Presets** or your own saved presets.',
            'Reorder the stack with **Move up** and **Move down** — order changes how effects combine.',
            'Disable, reset, or remove an effect from its panel; numeric parameters can be keyframed.',
          ],
        },
      ],
    },
    {
      title: 'The effect catalog',
      blocks: [
        {
          kind: 'table',
          headers: ['Category', 'Effects'],
          rows: [
            [
              'Color',
              'Brightness, Contrast, Exposure, Saturation, Vibrance, Hue Shift, Temperature, Levels, Curves, Hue Curves, Shot Color Match, Color Wheels, Gradient Map, LUT',
            ],
            ['Blur', 'Gaussian, Box, Motion, Radial, Zoom, Compound Blur'],
            [
              'Distort & Warp',
              'Puppet Pin, Mesh Warp, Bezier Warp, Liquify, Displacement Map, Pixelate, RGB Split, Twirl, Wave, Bulge/Pinch, Kaleidoscope, Mirror, Fluted Glass, Ripple Glass, Glass Mosaic, Blocks, Droste',
            ],
            [
              'Stylize',
              'Vignette, Film Grain, Sharpen, Glow, Scanlines, CRT, VHS, Halftone, Dither, ASCII, Ink, Pixel Sort, Block Glitch, Color Glitch',
            ],
            ['Keying & Roto', 'Upgraded Chroma Key, Luma Key, Set Matte, and opt-in SAM 2.1 AI Roto'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'All built-in effects run natively on the GPU (Metal on macOS, DX12 on Windows) alongside crash-isolated OpenFX 1.5 and sandboxed WASM plugins.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: '**ASCII** can render its own characters: set **Character Set** to **Custom**, type your **Custom Characters** (the ramp goes densest to lightest), and choose a **Font** (Monospace, Courier, Consolas, or Lucida Console). Built-in sets include ASCII Ramp, Dense, Binary, and Symbols.',
        },
      ],
    },
    {
      title: 'Color inputs and the eyedropper',
      blocks: [
        {
          kind: 'list',
          items: [
            'Every color control accepts a **hex** value; type it directly into the field (it updates the preview as you go).',
            'Where transparency is supported, the field takes 8-digit hex (`#rrggbbaa`) and the picker adds an alpha slider.',
            'Click the **eyedropper** (pipette) to sample a color from anywhere in the app or preview; a magnifier loupe follows the cursor so you can land on the exact pixel, then click to apply.',
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'The eyedropper is a built-in in-app sampler (not the browser native one) and needs no permission prompt. The same tool backs the wheels in the Color workspace.',
        },
      ],
    },
    {
      title: 'Grade in the Color workspace',
      blocks: [
        {
          kind: 'list',
          items: [
            'Switch to the **Color** workspace (`Alt+2`) and select a clip; the wheels and curves are ready even before a grade exists.',
            '**Color Wheels** adjust Shadows, Midtones, Highlights, and Offset, with white-balance pickers and auto balance.',
            '**Curves** edit the Master, Red, Green, and Blue channels; click a curve to add a point and double-click a point to remove it.',
            'Compare with **Before**, **After**, and **Split**, and copy a look between clips with **Copy Grade** and **Paste Grade**.',
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: '**Bypass grade** previews the ungraded image but never affects exports.',
        },
      ],
    },
    {
      title: 'Read the scopes',
      blocks: [
        {
          kind: 'table',
          headers: ['Scope', 'Shows'],
          rows: [
            ['Waveform', 'Luminance and color distribution, top to bottom'],
            ['RGB Parade', 'The red, green, and blue channels side by side'],
            ['Vectorscope', 'Hue and saturation'],
            ['Histogram', 'The spread of tones'],
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Toggle the scopes with **Show Color Scopes**. Waveform and Histogram also offer RGB, single-channel, and luma (Y) views.',
        },
      ],
    },
    {
      title: 'Secondary Color, Keyers, OCIO ACES 2.0 & HDR',
      blocks: [
        {
          kind: 'list',
          items: [
            '**Hue Curves**: Shape **Hue vs Hue**, **Hue vs Saturation**, **Hue vs Luminance**, and **Luminance vs Saturation** curves for targeted secondary grading.',
            '**Shot Color Match**: Pick any reference clip and frame to match exposure and color balance across shots automatically.',
            '**Chroma Key, Luma Key & AI Roto**: Refine green/blue screens with matte preview and spill suppression, or use the opt-in Apache-2.0 **SAM 2.1** AI Roto provider in the Roto/Keyer inspector section.',
            '**OpenColorIO & Float32 HDR**: Configure pinned ACES 2.0 configs (or local `.ocio` files) and optional `float32` (`Rgba32Float`) scene-linear compositing in **Project Settings → Color Management**, then toggle **HDR** view on macOS EDR or Windows scRGB displays.',
            '**LUTs & Adjustment Layers**: Import `.cube` 3D LUTs directly via native file pickers, isolate looks with **Power Windows**, or grade multiple tracks with an **Adjustment Layer**.',
          ],
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
