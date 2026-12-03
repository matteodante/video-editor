import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: '快速入门',
  description:
    '了解 Editor 是什么、系统要求有哪些，以及从启动到导出的第一次剪辑。',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Editor 是什么',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor 是一款**本地优先**的桌面视频编辑器，采用原生 Rust、GPU 和 FFmpeg 引擎，无需账号，无需上传，也没有服务器渲染。剪辑、效果、调色、AI 工具和导出都在你自己的电脑上运行，使用的是你的 GPU 和 CPU。',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: '你的媒体始终留在自己的设备上。Editor 只链接原始文件，并把项目、缓存和导出文件写入你在磁盘上选择的**工作区文件夹**。',
        },
      ],
    },
    {
      title: '系统要求',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor 原生运行在桌面操作系统上，支持 GPU 加速合成与硬件编解码。',
        },
        {
          kind: 'table',
          headers: ['平台', '要求'],
          rows: [
            ['macOS', 'Apple silicon（M 系列），支持 Metal 与 VideoToolbox 硬件加速'],
            ['Windows', '64 位 Windows，支持 DirectX 12 的 GPU 并安装最新驱动（D3D11VA / 硬件编码）'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: '原生引擎在 GPU 上完成解码与合成，并将项目和缓存直接保存在你选择的工作区文件夹中。在 Windows 上请保持 GPU 驱动为最新版本，并为缓存和导出预留足够的磁盘空间。',
        },
      ],
    },
    {
      title: '你的第一次剪辑',
      blocks: [
        {
          kind: 'steps',
          items: [
            '启动应用，出现提示时在本地磁盘上选择一个你可读写的**工作区文件夹**。',
            '在“项目”页面点击**新建项目**，设置这次剪辑的分辨率和帧率。',
            '打开**媒体**标签页，点击**导入**添加文件，或直接把媒体拖进媒体库。',
            '把媒体面板中的片段拖到时间线的轨道上。',
            '按 `Space` 播放，按 `Left` 和 `Right` 逐帧前进或后退。',
            '剪辑过程中随时按 `Cmd+S` / `Ctrl+S` 保存，完成后点击**导出**渲染成片。',
          ],
        },
      ],
    },
    {
      title: '确认设置正常',
      blocks: [
        {
          kind: 'list',
          items: [
            '工作区选择器能够打开，并接受普通文件夹（而不是受保护的系统位置）。',
            '导入的媒体会在媒体面板中显示为带缩略图的卡片。',
            '按 `Space` 后，时间线开始播放。',
            '导出面板能够打开，且预检未报告任何阻止导出的问题。',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: '如果任何一步失败，请在**故障排除**页面查找对应的症状。',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
