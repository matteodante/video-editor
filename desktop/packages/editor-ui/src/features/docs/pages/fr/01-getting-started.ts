import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Prise en main',
  description:
    'Ce qu’est Editor, la configuration requise et votre premier montage, du lancement à l’exportation.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Ce qu’est Editor',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor est un éditeur vidéo de bureau **local-first** doté d’un moteur natif Rust, GPU et FFmpeg : pas de compte, pas de téléversement, pas de rendu sur un serveur. Le montage, les effets, l’étalonnage, les outils d’IA et l’exportation s’exécutent localement sur votre machine, avec votre GPU et votre CPU.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Vos médias restent sur votre appareil. Editor crée un lien vers les fichiers d’origine et écrit les projets, les caches et les exports dans un **dossier d’espace de travail** que vous choisissez sur le disque.',
        },
      ],
    },
    {
      title: 'Configuration requise',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor fonctionne nativement sur ordinateur avec composition accélérée par GPU et décodage/encodage matériel.',
        },
        {
          kind: 'table',
          headers: ['Plateforme', 'Configuration'],
          rows: [
            ['macOS', 'Apple silicon (série M), accélération matérielle Metal et VideoToolbox'],
            ['Windows', 'Windows 64 bits, GPU DirectX 12 avec pilotes à jour (D3D11VA / encodage matériel)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Le moteur natif décode et compose sur le GPU et enregistre les projets et caches directement dans votre dossier d’espace de travail. Gardez les pilotes GPU à jour sous Windows et prévoyez de l’espace disque libre pour les caches et les exports.',
        },
      ],
    },
    {
      title: 'Votre premier montage',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Lancez l’application et, lorsque demandé, choisissez un **dossier d’espace de travail** sur un disque local en lecture et en écriture.',
            'Sur la page Projets, choisissez **Nouveau projet** et définissez la résolution et la cadence d’images du montage.',
            'Ouvrez l’onglet **Médias** et utilisez **Importer** pour ajouter des fichiers, ou glissez les médias directement dans la bibliothèque.',
            'Glissez un clip du panneau Médias vers une piste de la timeline.',
            'Appuyez sur `Space` pour lire, et sur `Left` et `Right` pour avancer ou reculer d’une image à la fois.',
            'Enregistrez avec `Cmd+S` / `Ctrl+S` au fil du travail, puis choisissez **Exporter** pour rendre la vidéo terminée.',
          ],
        },
      ],
    },
    {
      title: 'Vérifier que votre configuration fonctionne',
      blocks: [
        {
          kind: 'list',
          items: [
            'Le sélecteur d’espace de travail s’ouvre et accepte un dossier ordinaire (pas un emplacement système protégé).',
            'Les médias importés apparaissent sous forme de cartes avec vignettes dans le panneau Médias.',
            'La lecture démarre depuis la timeline quand vous appuyez sur `Space`.',
            'L’exportation s’ouvre et la vérification préalable ne signale aucun problème bloquant.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Si une étape échoue, consultez la page **Dépannage** pour trouver le symptôme correspondant.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
