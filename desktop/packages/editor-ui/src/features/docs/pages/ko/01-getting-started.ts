import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: '시작하기',
  description:
    'Editor가 무엇인지, 시스템 요구 사항이 무엇인지, 실행부터 내보내기까지 첫 편집을 어떻게 하는지 알아봐요.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Editor란',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor는 네이티브 Rust, GPU, FFmpeg 엔진으로 동작하는 **로컬 우선** 데스크톱 동영상 편집기예요. 계정도, 업로드도, 서버 렌더링도 필요 없어요. 편집, 효과, 색 보정, AI 도구, 내보내기까지 모두 내 컴퓨터의 GPU와 CPU로 로컬에서 처리해요.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: '미디어는 내 기기 밖으로 나가지 않아요. Editor는 원본 파일을 연결만 해 두고, 프로젝트, 캐시, 내보낸 파일은 디스크에서 직접 고른 **작업 공간 폴더**에 저장해요.',
        },
      ],
    },
    {
      title: '시스템 요구 사항',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor는 GPU 가속 합성 및 하드웨어 디코딩/인코딩을 사용하는 데스크톱 운영체제에서 네이티브로 실행돼요.',
        },
        {
          kind: 'table',
          headers: ['플랫폼', '요구 사항'],
          rows: [
            ['macOS', 'Apple Silicon(M 시리즈), Metal 및 VideoToolbox 하드웨어 가속'],
            ['Windows', '64비트 Windows, 최신 드라이버가 설치된 DirectX 12 GPU(D3D11VA / 하드웨어 인코딩)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: '네이티브 엔진이 GPU에서 디코딩과 합성을 처리하고 프로젝트와 캐시를 선택한 작업 공간 폴더에 바로 저장해요. Windows에서는 GPU 드라이버를 최신 상태로 유지하고 캐시와 내보내기를 위한 디스크 여유 공간을 확보하세요.',
        },
      ],
    },
    {
      title: '첫 편집 해 보기',
      blocks: [
        {
          kind: 'steps',
          items: [
            '앱을 실행하고 안내가 나오면 로컬 디스크에서 읽고 쓸 수 있는 **작업 공간 폴더**를 선택하세요.',
            '프로젝트 페이지에서 **새 프로젝트**를 선택하고 편집에 쓸 해상도와 프레임 속도를 설정하세요.',
            '**미디어** 탭을 열고 **가져오기**로 파일을 추가하거나, 미디어를 라이브러리에 바로 끌어다 놓으세요.',
            '미디어 패널에서 클립을 타임라인 트랙으로 끌어다 놓으세요.',
            '`Space`를 눌러 재생하고, `Left`와 `Right`로 한 프레임씩 이동하세요.',
            '작업하는 동안 `Cmd+S` / `Ctrl+S`로 저장하고, 마치면 **내보내기**를 선택해 완성된 영상을 렌더링하세요.',
          ],
        },
      ],
    },
    {
      title: '설정이 제대로 되었는지 확인하기',
      blocks: [
        {
          kind: 'list',
          items: [
            '작업 공간 선택 창이 열리고, 일반 폴더(보호된 시스템 위치가 아닌 폴더)를 받아들여요.',
            '가져온 미디어가 미디어 패널에 썸네일이 있는 카드로 나타나요.',
            '`Space`를 누르면 타임라인에서 재생이 시작돼요.',
            '내보내기가 열리고, 사전 점검에서 진행을 막는 문제가 보고되지 않아요.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: '어느 단계든 실패한다면 **문제 해결** 페이지에서 해당 증상을 찾아보세요.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
