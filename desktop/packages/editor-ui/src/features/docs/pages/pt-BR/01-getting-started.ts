import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Primeiros passos',
  description:
    'O que é o Editor, os requisitos do sistema e sua primeira edição, do início à exportação.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'O que é o Editor',
      blocks: [
        {
          kind: 'paragraph',
          text: 'O Editor é um editor de vídeo para desktop **local-first** com motor nativo em Rust, GPU e FFmpeg — sem conta, sem upload e sem renderização em servidor. Edição, efeitos, cor, ferramentas de IA e exportação rodam localmente na sua máquina, usando sua GPU e sua CPU.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Suas mídias ficam no seu dispositivo. O Editor cria vínculos com os arquivos originais e grava projetos, caches e exportações em uma **pasta de área de trabalho** escolhida por você no disco.',
        },
      ],
    },
    {
      title: 'Requisitos do sistema',
      blocks: [
        {
          kind: 'paragraph',
          text: 'O Editor roda nativamente em sistemas desktop com composição acelerada por GPU e decodificação e codificação por hardware.',
        },
        {
          kind: 'table',
          headers: ['Plataforma', 'Requisitos'],
          rows: [
            ['macOS', 'Apple silicon (série M), aceleração por hardware Metal e VideoToolbox'],
            ['Windows', 'Windows 64 bits, GPU DirectX 12 com drivers atualizados (D3D11VA / codificação por hardware)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'O motor nativo decodifica e compõe na GPU e salva projetos e caches diretamente na pasta de área de trabalho escolhida. Mantenha os drivers da GPU atualizados no Windows e reserve espaço livre em disco para caches e exportações.',
        },
      ],
    },
    {
      title: 'Sua primeira edição',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Abra o aplicativo e, quando solicitado, escolha uma **pasta de área de trabalho** em um disco local em que você possa ler e gravar.',
            'Na página Projetos, escolha **Novo projeto** e defina a resolução e a taxa de quadros da edição.',
            'Abra a aba **Mídia** e use **Importar** para adicionar arquivos, ou arraste as mídias direto para a biblioteca.',
            'Arraste um clipe do painel Mídia para uma faixa da linha do tempo.',
            'Pressione `Space` para reproduzir e use `Left` e `Right` para avançar ou voltar um quadro por vez.',
            'Salve com `Cmd+S` / `Ctrl+S` enquanto trabalha e depois escolha **Exportar** para renderizar o vídeo final.',
          ],
        },
      ],
    },
    {
      title: 'Confirme que sua configuração funciona',
      blocks: [
        {
          kind: 'list',
          items: [
            'O seletor de área de trabalho abre e aceita uma pasta comum (não um local protegido do sistema).',
            'As mídias importadas aparecem como cartões, com miniaturas, no painel Mídia.',
            'A reprodução começa na linha do tempo quando você pressiona `Space`.',
            'A exportação abre e a verificação prévia não indica nenhum problema impeditivo.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Se alguma etapa falhar, consulte a página **Solução de problemas** para ver o sintoma correspondente.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
