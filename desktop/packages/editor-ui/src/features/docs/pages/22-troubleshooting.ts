import type { DocPageContent } from '../docs-content'

const page = {
  order: 22,
  slug: 'troubleshooting',
  title: 'Troubleshooting',
  description: 'Fixes for workspace, media, native GPU, local AI, and export problems.',
  category: 'Reference',
  related: ['workspaces', 'export'],
  sections: [
    {
      title: 'Workspaces and permissions',
      blocks: [
        {
          kind: 'table',
          headers: ['Symptom', 'Fix'],
          rows: [
            [
              'Workspace folder cannot be opened',
              'Choose a local folder you own (for example inside Documents) and confirm OS folder permissions.',
            ],
            [
              'Permission denied',
              'Choose a normal folder you can edit, then allow read and write access.',
            ],
            [
              'Asked to reconnect on reopen',
              'Choose **Reconnect** for the same folder; if it moved, pick a different folder.',
            ],
          ],
        },
      ],
    },
    {
      title: 'Media and import',
      blocks: [
        {
          kind: 'table',
          headers: ['Symptom', 'Fix'],
          rows: [
            [
              'Missing Media',
              'Relink with **Grant Access**, **Locate**, **Locate Folder**, or **Browse Another Folder**.',
            ],
            [
              'Import failed or unsupported codec',
              'Check **Media info** to verify stream codecs, or transcode the file to standard H.264/HEVC/ProRes first.',
            ],
            [
              'Import from URL fails',
              'Make sure the link points at the media file itself, not a page that embeds it.',
            ],
            [
              'Stale previews or waveforms',
              'Regenerate thumbnails or proxies, or clear the project cache in Storage settings.',
            ],
          ],
        },
        {
          kind: 'note',
          tone: 'warning',
          text: 'Use **Work Offline** only when you intend to relink the files later — clips stay as broken references until then.',
        },
      ],
    },
    {
      title: 'GPU rendering and local AI',
      blocks: [
        {
          kind: 'table',
          headers: ['Symptom', 'Fix'],
          rows: [
            [
              'Effects, scopes, or preview unavailable',
              'Update your GPU drivers and restart the app so Metal (macOS) or DX12 (Windows) initializes cleanly.',
            ],
            [
              'A model download is slow or fails',
              'Keep the app open, retry on a stable connection, and clear the **Local AI Model Cache** if a download is corrupt.',
            ],
            ['Out of memory during AI work', 'Use **Unload Local Models** to release runtimes.'],
            ['LUT import fails', 'Ensure the file is a valid `.cube` 1D or 3D LUT within standard domain bounds.'],
          ],
        },
      ],
    },
    {
      title: 'Export',
      blocks: [
        {
          kind: 'table',
          headers: ['Symptom', 'Fix'],
          rows: [
            [
              'Codec unavailable in preflight',
              'Choose a codec supported on your platform (`hevc` / `h264`, or `prores` on macOS).',
            ],
            [
              'Hardware export stalls or drops frames',
              'Close heavy GPU background apps, verify disk space, and retry with a shorter range first.',
            ],
            [
              'Large or slow export',
              'Export a shorter in/out range, lower resolution or quality, and free disk space first.',
            ],
            [
              'Export will not start',
              'Clear any blocking preflight warning, then try a short range to confirm the pipeline works.',
            ],
          ],
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
