import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Primeros pasos',
  description:
    'Qué es Editor, requisitos del sistema y tu primera edición, desde el arranque hasta la exportación.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Qué es Editor',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor es un editor de vídeo de escritorio **local-first** con un motor nativo en Rust, GPU y FFmpeg: sin cuenta, sin subidas y sin renderizado en servidor. La edición, los efectos, el color, las herramientas de IA y la exportación funcionan en tu propio equipo con tu GPU y tu CPU.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Tus archivos multimedia se quedan en tu dispositivo. Editor enlaza los archivos originales y escribe proyectos, cachés y exportaciones en una **carpeta de espacio de trabajo** que tú eliges en el disco.',
        },
      ],
    },
    {
      title: 'Requisitos del sistema',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor funciona de forma nativa en sistemas de escritorio con composición acelerada por GPU y decodificación y codificación por hardware.',
        },
        {
          kind: 'table',
          headers: ['Plataforma', 'Requisitos'],
          rows: [
            ['macOS', 'Apple silicon (serie M), aceleración por hardware con Metal y VideoToolbox'],
            ['Windows', 'Windows de 64 bits, GPU compatible con DirectX 12 y controladores al día (D3D11VA / codificación por hardware)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'El motor nativo decodifica y compone en la GPU y guarda los proyectos y cachés directamente en la carpeta de espacio de trabajo que elijas. Mantén actualizados los controladores de la GPU en Windows y deja espacio libre en disco para cachés y exportaciones.',
        },
      ],
    },
    {
      title: 'Tu primera edición',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Abre la aplicación y, cuando te lo pida, elige una **carpeta de espacio de trabajo** en un disco local en el que puedas leer y escribir.',
            'En la página de Proyectos, elige **Nuevo proyecto** y define la resolución y la velocidad de fotogramas de la edición.',
            'Abre la pestaña **Medios** y usa **Importar** para añadir archivos, o arrastra los medios directamente a la biblioteca.',
            'Arrastra un clip desde el panel de Medios a una pista de la línea de tiempo.',
            'Pulsa `Space` para reproducir y usa `Left` y `Right` para avanzar o retroceder un fotograma cada vez.',
            'Guarda con `Cmd+S` / `Ctrl+S` mientras trabajas y elige **Exportar** para renderizar el vídeo terminado.',
          ],
        },
      ],
    },
    {
      title: 'Comprueba que tu configuración funciona',
      blocks: [
        {
          kind: 'list',
          items: [
            'El selector de espacio de trabajo se abre y acepta una carpeta normal (no una ubicación protegida del sistema).',
            'Los medios importados aparecen como tarjetas con miniaturas en el panel de Medios.',
            'La reproducción arranca desde la línea de tiempo al pulsar `Space`.',
            'Exportar se abre y la comprobación previa no informa de ningún problema bloqueante.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Si algún paso falla, consulta la página de **Solución de problemas** para ver el síntoma que corresponda.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
