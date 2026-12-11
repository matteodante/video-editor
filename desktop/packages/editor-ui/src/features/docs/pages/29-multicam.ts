import type { DocPageContent } from '../docs-content'

const page = {
  order: 9.5,
  slug: 'multicam',
  title: 'Multicam Editing',
  description:
    'Sync camera angles by audio FFT or timecode, cut live in a multi-angle grid, and flatten losslessly.',
  category: 'Core Editing',
  related: ['source-monitor', 'timeline', 'editing-tools'],
  sections: [
    {
      title: 'Create and sync a multicam sequence',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Select two or more camera angles and open **Multicam** from the toolbar.',
            'Choose **Audio FFT** synchronization to align angles automatically from scratch audio, or **Timecode** sync when cameras share timecode.',
            'Create the multicam sequence and open it in the live multi-angle viewer.',
          ],
        },
      ],
    },
    {
      title: 'Live switching and flatten',
      blocks: [
        {
          kind: 'list',
          items: [
            'Switch between **2×2** and **3×3** live GPU angle grids while playing back in real time.',
            'Click an angle (or press its angle shortcut) to record live cut points on the timeline.',
            'Use **Flatten Multicam** to commit your switched edit back into standard video and audio tracks cleanly — flattening is lossless and fully undoable.',
          ],
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
