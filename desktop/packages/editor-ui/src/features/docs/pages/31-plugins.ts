import type { DocPageContent } from '../docs-content'

const page = {
  order: 13.8,
  slug: 'plugins',
  title: 'Plugins (OpenFX, WASM & Audio)',
  description:
    'Scan and host crash-isolated OpenFX 1.5 effects, sandboxed WASM effects, and out-of-process CLAP, VST3, and AudioUnit audio plugins.',
  category: 'Creative Tools',
  related: ['effects-color', 'audio', 'settings'],
  sections: [
    {
      title: 'OpenFX 1.5 Video Effects',
      blocks: [
        {
          kind: 'list',
          items: [
            'Open **Plugins** in the toolbar to scan standard system `.ofx.bundle` directories.',
            'Every OpenFX plugin runs inside an isolated `editor-ofx-worker` subprocess over shared-memory float32 buffers, so a third-party crash never takes down the editor.',
            'Installed OpenFX plugins appear in the Effects picker and expose their parameters directly in the Effects inspector.',
          ],
        },
      ],
    },
    {
      title: 'Sandboxed WASM Video Effects',
      blocks: [
        {
          kind: 'list',
          items: [
            'Load portable `.wasm` image effects executed inside a strict `wasmtime` sandbox with zero filesystem or network access and per-frame fuel and memory caps.',
          ],
        },
      ],
    },
    {
      title: 'CLAP, VST3 & AudioUnit Audio Plugins',
      blocks: [
        {
          kind: 'list',
          items: [
            'Scan installed **CLAP 1.2**, **VST3**, and macOS **AudioUnit** plugins from the **Plugins** dialog and insert them on any Audio Mixer track or submix bus.',
            'Audio plugins run out-of-process in `editor-audio-worker` with automatic per-bus Plugin Delay Compensation (PDC), parameter control, and native plugin editor windows.',
          ],
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
