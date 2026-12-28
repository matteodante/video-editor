import type { DocPageContent } from '../docs-content'

const page = {
  order: 18,
  slug: 'export',
  title: 'Exporting',
  description:
    'Render video or audio natively via GPU and hardware encoders, choose formats and range, and clear preflight warnings.',
  category: 'Output',
  related: ['render-queue', 'text-captions-subtitles', 'troubleshooting'],
  sections: [
    {
      title: 'Set up an export',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Open **Export** (`Ctrl+Shift+E`) and choose **Export Video** or **Export Audio**.',
            'Render the whole project, or the current in/out range when you only need a section.',
            'Set **Resolution** and **Quality** to match the goal: a quick review, a shareable file, or a final master.',
            'Clear any preflight warnings, then render.',
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Higher resolution and quality take longer and produce larger files.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'When a project has more than the Main timeline, a **Sequence** menu at the top of the dialog picks which timeline to export — at its own resolution and range.',
        },
      ],
    },
    {
      title: 'Formats',
      blocks: [
        {
          kind: 'table',
          headers: ['Output', 'Formats'],
          rows: [
            ['Delivery video', 'MP4 / MOV: 10-bit HEVC Main 10 (SDR + HDR PQ/HLG), H.264, AV1 (NVENC / AMF / SVT-AV1)'],
            [
              'Mastering & Alpha',
              'Apple ProRes 422 / 422 HQ / ProRes 4444 (10-bit alpha, macOS), WebM VP9 Alpha, Avid DNxHR HQ / HQX / 444',
            ],
            ['Image sequences', 'OpenEXR (`16f` / `32f` RGBA) and PNG (`8` / `16`-bit RGBA) with optional WAV sidecar'],
            ['Audio codecs', 'AAC, Opus, PCM (16-bit / 24-bit), or None'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Available hardware encoders depend on your platform (VideoToolbox on Apple silicon macOS, NVENC / AMF / MediaFoundation on Windows). The sticky footer keeps **Export** and **Add to queue** pinned at compact window heights and 125%/150% DPI.',
        },
      ],
    },
    {
      title: 'Subtitles',
      blocks: [
        {
          kind: 'paragraph',
          text: 'When a video export has a transcript, the **Subtitles** control chooses how captions are included.',
        },
        {
          kind: 'table',
          headers: ['Mode', 'What it does'],
          rows: [
            ['**Off**', 'No captions in the exported video.'],
            ['**Burn in**', 'Captions are drawn into the frame, so they show in every player.'],
            [
              '**Sidecar** `.srt`',
              'Clean video plus a separate `.srt` subtitle file downloaded alongside it.',
            ],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Some players hide subtitle tracks by default, so viewers may need to enable them.',
        },
      ],
    },
    {
      title: 'Preflight checks',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Preflight runs before rendering and flags common blockers: an empty range, missing media, an unavailable codec, a worker-export fallback, a large file, or a long render.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'For a quick sanity check, export a short in/out range first before committing to the full render.',
        },
      ],
    },
    {
      title: 'Render and download',
      blocks: [
        {
          kind: 'list',
          items: [
            'Progress moves through preparing, rendering, encoding, and finalizing, and you can **Cancel** at any time.',
            'Native hardware export runs in the engine process while keeping UI controls responsive.',
            'The output file is written directly to the location you choose (or your project exports folder).',
          ],
        },
        {
          kind: 'note',
          tone: 'warning',
          text: 'Keep the project open until the export finishes. To batch several renders, add them to the **Render queue** instead of exporting one at a time.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
