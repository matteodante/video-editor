import type { DocPageContent } from '../docs-content'

const page = {
  order: 21,
  slug: 'settings',
  title: 'Settings',
  description:
    'The General, Timeline, AI, Storage and Privacy tabs, plus where language and shortcuts are set.',
  category: 'Reference',
  related: ['keyboard-shortcuts', 'workspaces'],
  sections: [
    {
      title: 'The tabs',
      blocks: [
        {
          kind: 'table',
          headers: ['Tab', 'What you set'],
          rows: [
            [
              'General',
              'Auto-save on/off and interval (5–30 min); undo history depth (10–200 steps); interface sounds (on/off, volume, sound theme).',
            ],
            [
              'Timeline',
              'Snap by default; show waveforms and filmstrips; extract filmstrips on import.',
            ],
            ['AI', 'Caption sample interval (seconds or frames); default caption style.'],
            [
              'Storage',
              'Generate missing proxies; clear project cache; regenerate thumbnails; delete proxies; manage Local AI.',
            ],
            [
              'Privacy',
              'Crash reports and anonymous usage statistics when enabled by the host build (both off until you allow them).',
            ],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Clearing the project cache removes regenerated data (waveforms, filmstrips, GIF frames, decoded audio); it never deletes source media. Use **Reset** in the dialog header to restore defaults.',
        },
      ],
    },
    {
      title: 'New versions',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Unsigned desktop builds do not auto-update silently. When a host distribution includes an update check, it runs only on explicit startup preferences and links to the official download page rather than changing files on disk.',
        },
      ],
    },
    {
      title: 'Interface sounds',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor can play subtle synthesized interface sounds — short cues that confirm actions like selecting, confirming, toggling, and deleting. They are **off by default**, opt-in, and never affect exported audio.',
        },
        {
          kind: 'steps',
          items: [
            'Open **Settings** and go to the **General** tab.',
            'Turn on **Interface sounds**.',
            'Set **Sound volume** to taste (0–100%).',
            'Pick a **Sound theme** — **Signature**, **Velvet**, or **Crisp** — and use the **Preview** button to audition it.',
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Sounds are suppressed while the preview is playing, so they never bleed into the audio you are monitoring; exports are silent by design. Turning the toggle on plays a short confirmation.',
        },
      ],
    },
    {
      title: 'Crash reports and usage statistics',
      blocks: [
        {
          kind: 'paragraph',
          text: "Editor sends nothing about you or your work unless you allow it. The first time it opens it asks, in a card in the bottom-left corner, whether to send **crash reports** and **anonymous usage statistics**; until you answer, and after **Don't allow**, nothing is sent. Change either one at any time in **Settings › Privacy**.",
        },
        {
          kind: 'table',
          headers: ['Report', 'What is sent', 'Where'],
          rows: [
            [
              'Crash reports',
              "The error, where it happened in the editor's code, the version and the operating system. Paths and file names are removed from messages before they leave.",
              'Sentry, in the EU',
            ],
            [
              'Usage statistics',
              'That the app was opened, a project created (its size and frame rate), an export finished (its format, size and length), or an AI agent connected, when enabled by the host distribution, under a random installation id that is forgotten when you switch statistics off.',
              'EU telemetry host (when configured)',
            ],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Never sent: your footage, frames, file and folder names, project names or your account. Your IP address is not stored. Your preference stays in your desktop profile folder.',
        },
      ],
    },
    {
      title: 'Customizing keyboard shortcuts',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Keyboard shortcuts are fully customizable, but the editor is its own dialog opened from the **Keyboard** button in the toolbar — not this Settings dialog. It has an interactive on-screen keyboard, search and **Custom** / **Conflicts** / **Unassigned** filters, record-to-rebind, alternate bindings, per-command and **Reset All** defaults, conflict detection, and JSON preset **Import** / **Export**.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'See the **Keyboard shortcuts** page for the full command list and a step-by-step rebinding walkthrough.',
        },
      ],
    },
    {
      title: 'Set elsewhere',
      blocks: [
        {
          kind: 'list',
          items: [
            'Interface **language** is a separate control in the toolbar, not part of this dialog; Editor ships in 10 languages.',
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Open Settings → Appearance to pick a dark workspace preset or customize surface and accent colors (stored locally with automatic button contrast).',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
