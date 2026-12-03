import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Per iniziare',
  description:
    'Che cos’è Editor, i requisiti di sistema e il tuo primo montaggio, dall’avvio all’esportazione.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Che cos’è Editor',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor è un editor video desktop **local-first** basato su un motore nativo in Rust, GPU e FFmpeg: niente account, niente caricamenti, niente rendering su un server. Montaggio, effetti, colore, strumenti IA ed esportazione funzionano localmente sul tuo computer, con la tua GPU e la tua CPU.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'I tuoi media restano sul tuo dispositivo. Editor si collega ai file originali e scrive progetti, cache ed esportazioni in una **cartella dello spazio di lavoro** che scegli tu sul disco.',
        },
      ],
    },
    {
      title: 'Requisiti di sistema',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor gira in modo nativo su desktop con compositing accelerato su GPU e decodifica e codifica hardware.',
        },
        {
          kind: 'table',
          headers: ['Piattaforma', 'Requisiti'],
          rows: [
            ['macOS', 'Apple silicon (serie M), accelerazione hardware Metal e VideoToolbox'],
            ['Windows', 'Windows a 64 bit, GPU DirectX 12 con driver aggiornati (D3D11VA / codifica hardware)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Il motore nativo decodifica e compone su GPU e salva progetti e cache direttamente nella cartella dello spazio di lavoro scelta. Tieni aggiornati i driver della GPU su Windows e lascia spazio libero su disco per cache ed esportazioni.',
        },
      ],
    },
    {
      title: 'Il tuo primo montaggio',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Avvia l’app e, quando richiesto, scegli una **cartella dello spazio di lavoro** su un disco locale in cui puoi leggere e scrivere.',
            'Nella pagina Progetti scegli **Nuovo progetto** e imposta risoluzione e frequenza fotogrammi del montaggio.',
            'Apri la scheda **Media** e usa **Importa** per aggiungere i file, oppure trascina i media direttamente nella libreria.',
            'Trascina una clip dal pannello Media su una traccia della timeline.',
            'Premi `Space` per riprodurre e usa `Left` e `Right` per avanzare di un fotogramma alla volta.',
            'Salva con `Cmd+S` / `Ctrl+S` mentre lavori, poi scegli **Esporta** per renderizzare il video finito.',
          ],
        },
      ],
    },
    {
      title: 'Verifica che tutto funzioni',
      blocks: [
        {
          kind: 'list',
          items: [
            'Il selettore dello spazio di lavoro si apre e accetta una cartella normale (non un percorso di sistema protetto).',
            'I media importati compaiono come schede nel pannello Media, con le miniature.',
            'La riproduzione parte dalla timeline quando premi `Space`.',
            'L’esportazione si apre e il controllo preliminare non segnala problemi bloccanti.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Se un passaggio non riesce, consulta la pagina **Risoluzione dei problemi** per il sintomo corrispondente.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
