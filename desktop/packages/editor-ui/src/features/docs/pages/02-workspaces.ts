import type { DocPageContent } from '../docs-content'

const page = {
  order: 2,
  slug: 'workspaces',
  title: 'Workspaces and Storage',
  description:
    'How the workspace folder works, where files live, permissions, and cache maintenance.',
  category: 'Start',
  related: ['concepts', 'projects', 'troubleshooting'],
  sections: [
    {
      title: 'The workspace model',
      blocks: [
        {
          kind: 'list',
          items: [
            'A **workspace** is a single folder on disk that Editor reads from and writes to.',
            'Everything Editor generates lives there: project files, media metadata, thumbnails, waveforms, transcripts, scene data, AI assets, caches, and exports.',
            'Imported source media is not copied into the workspace — Editor records a link to each file where it already sits on disk.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Because the workspace is a real folder, you can back it up, sync it, or move it like any other directory.',
        },
      ],
    },
    {
      title: 'Choosing and switching workspaces',
      blocks: [
        {
          kind: 'list',
          items: [
            'On first launch Editor asks you to pick a workspace before the editor opens.',
            'Pick a normal folder you own — for example a folder in Documents. Avoid protected system locations.',
            'Use the **Workspaces** control to add, switch between, or remove known workspaces.',
            'Switching changes which folder Editor uses; it does not move your source media.',
          ],
        },
      ],
    },
    {
      title: 'Relinking and folder access',
      blocks: [
        {
          kind: 'paragraph',
          text: 'The native app reads folders you selected directly from disk. If a workspace folder was moved, renamed, or becomes temporarily inaccessible, reconnect or pick a new location.',
        },
        {
          kind: 'list',
          items: [
            'When Editor shows **Reconnect your workspace**, choose **Reconnect** and select the same folder.',
            'If access is denied, check operating system folder permissions or pick the folder again.',
            'If the folder was moved, renamed, or deleted, choose a different folder instead.',
          ],
        },
      ],
    },
    {
      title: 'Missing media',
      blocks: [
        {
          kind: 'list',
          items: [
            'Missing Media means Editor cannot currently read one or more linked source files.',
            'Use **Grant Access** when macOS or Windows needs renewed permission for a file location.',
            'Use **Locate** or **Locate Folder** when a file or its folder was moved.',
            'Use **Browse Another Folder** to point Editor at a new copy of the media.',
          ],
        },
        {
          kind: 'note',
          tone: 'warning',
          text: 'Use **Work Offline** only when you plan to relink the files later; clips stay as broken references until then.',
        },
      ],
    },
    {
      title: 'Moving projects and clearing caches',
      blocks: [
        {
          kind: 'list',
          items: [
            'Use **Export Project** to package a project and its media into a portable bundle another workspace can import.',
            'Project cache actions clear regenerated data such as waveforms, filmstrips, GIF frames, and decoded audio.',
            'Storage settings also let you regenerate thumbnails, generate missing proxies, and delete proxies.',
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Clearing caches never deletes your source media; Editor regenerates previews when the project needs them.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
