import type { DocPageContent } from '../docs-content'

const page = {
  order: 19.5,
  slug: 'interchange-collect',
  title: 'Interchange & Collect Project Files',
  description:
    'Exchange timelines via OTIO, FCPXML, EDL, AAF, and After Effects ExtendScript JSON, or archive projects with Collect Project Files.',
  category: 'Output',
  related: ['export', 'render-queue', 'workspaces'],
  sections: [
    {
      title: 'Editorial Interchange',
      blocks: [
        {
          kind: 'table',
          headers: ['Format', 'Use case'],
          rows: [
            ['OpenTimelineIO (`.otio`)', 'Modern cross-NLE timeline exchange with cuts, markers, and metadata.'],
            ['Final Cut Pro XML 1.10 (`.fcpxml`)', 'Round-trip timelines with Final Cut Pro and DaVinci Resolve.'],
            ['CMX 3600 EDL (`.edl`)', 'Classic conform cut lists for finishing and color houses.'],
            ['Audio-stem AAF (`.aaf`)', 'Deliver multi-track audio stems to Pro Tools or Logic Pro.'],
            ['After Effects ExtendScript JSON', 'Import compositions exported via the bundled `ae-export-bridge.jsx` script.'],
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Use **Tools** in the toolbar to import timelines, captions, or After Effects compositions, and **Export** to export timelines or captions — or run `editor interchange export|import` from the CLI.',
        },
      ],
    },
    {
      title: 'Collect Project Files',
      blocks: [
        {
          kind: 'list',
          items: [
            'Open **Collect Project Files** to package the project JSON alongside all referenced media, LUTs, and fonts into one self-contained folder.',
            'Paths are rewritten relatively so the collected archive opens cleanly on another macOS or Windows machine without missing media.',
          ],
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
