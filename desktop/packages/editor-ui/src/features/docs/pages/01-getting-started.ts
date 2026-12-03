import type { DocPageContent } from '../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Getting Started',
  description:
    'What Editor is, system requirements, and your first edit from launch to export.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'What Editor is',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor is a **local-first** desktop video editor powered by a native Rust, GPU, and FFmpeg engine — there is no account, upload, or server render. Editing, effects, color, AI tools, and export all run on your own machine using your GPU and CPU.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Your media stays on your device. Editor links to the original files and writes projects, caches, and exports to a **workspace folder** you choose on disk.',
        },
      ],
    },
    {
      title: 'System requirements',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor runs natively on desktop operating systems with GPU-accelerated compositing and video hardware encode/decode.',
        },
        {
          kind: 'table',
          headers: ['Platform', 'Requirements'],
          rows: [
            ['macOS', 'Apple silicon (M-series), Metal and VideoToolbox hardware acceleration'],
            ['Windows', '64-bit Windows, DirectX 12 GPU with current drivers (D3D11VA / hardware encode)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'The native engine decodes and composites on the GPU and stores projects and caches directly in your chosen workspace folder. Keep GPU drivers current on Windows and leave free disk space for caches and exports.',
        },
      ],
    },
    {
      title: 'Your first edit',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Launch the app and, when prompted, pick a **workspace folder** on a local disk you can read and write.',
            'On the Projects page, choose **New Project** and set the resolution and frame rate for the edit.',
            'Open the **Media** tab and use **Import** to add files, or drag media straight into the library.',
            'Drag a clip from the Media panel onto a timeline track.',
            'Press `Space` to play, and use `Left` and `Right` to step one frame at a time.',
            'Save with `Cmd+S` / `Ctrl+S` as you work, then choose **Export** to render the finished video.',
          ],
        },
      ],
    },
    {
      title: 'Confirm your setup works',
      blocks: [
        {
          kind: 'list',
          items: [
            'The workspace picker opens and accepts a normal folder (not a protected system location).',
            'Imported media appears as cards in the Media panel with thumbnails.',
            'Playback starts from the timeline when you press `Space`.',
            'Export opens and the preflight check reports no blocking problems.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'If any step fails, see the **Troubleshooting** page for the matching symptom.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
