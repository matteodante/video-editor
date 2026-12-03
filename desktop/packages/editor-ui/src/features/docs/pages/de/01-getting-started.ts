import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Erste Schritte',
  description:
    'Was Editor ist, Systemanforderungen und dein erster Schnitt vom Start bis zum Export.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Was Editor ist',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor ist ein **Local-first**-Desktop-Videoeditor mit einer nativen Rust-, GPU- und FFmpeg-Engine – ohne Konto, ohne Upload und ohne Server-Rendering. Schnitt, Effekte, Farbe, KI-Werkzeuge und Export laufen komplett lokal auf deinem eigenen Rechner mit deiner GPU und CPU.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Deine Medien bleiben auf deinem Gerät. Editor verknüpft die Originaldateien und schreibt Projekte, Caches und Exporte in einen **Arbeitsbereich-Ordner**, den du auf der Festplatte auswählst.',
        },
      ],
    },
    {
      title: 'Systemanforderungen',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor läuft nativ auf Desktop-Betriebssystemen mit GPU-beschleunigtem Compositing und Hardware-De- und -Encodierung.',
        },
        {
          kind: 'table',
          headers: ['Plattform', 'Anforderungen'],
          rows: [
            ['macOS', 'Apple Silicon (M-Serie), Metal- und VideoToolbox-Hardwarebeschleunigung'],
            ['Windows', '64-Bit-Windows, DirectX-12-GPU mit aktuellen Treibern (D3D11VA / Hardware-Encoding)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Die native Engine decodiert und rendert auf der GPU und speichert Projekte und Caches direkt in deinem gewählten Arbeitsbereich-Ordner. Halte GPU-Treiber unter Windows aktuell und sorge für freien Speicherplatz für Caches und Exporte.',
        },
      ],
    },
    {
      title: 'Dein erster Schnitt',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Starte die App und wähle, wenn du dazu aufgefordert wirst, einen **Arbeitsbereich-Ordner** auf einem lokalen Laufwerk, den du lesen und beschreiben kannst.',
            'Wähle auf der Projektseite **Neues Projekt** und lege Auflösung und Bildrate für den Schnitt fest.',
            'Öffne den Tab **Medien** und füge mit **Importieren** Dateien hinzu, oder ziehe Medien direkt in die Bibliothek.',
            'Ziehe einen Clip aus dem Medien-Panel auf eine Spur der Zeitleiste.',
            'Drücke `Space` zum Abspielen und nutze `Left` und `Right`, um bildweise vor- und zurückzugehen.',
            'Speichere beim Arbeiten mit `Cmd+S` / `Ctrl+S` und wähle dann **Exportieren**, um das fertige Video zu rendern.',
          ],
        },
      ],
    },
    {
      title: 'Prüfen, ob dein Setup funktioniert',
      blocks: [
        {
          kind: 'list',
          items: [
            'Die Arbeitsbereich-Auswahl öffnet sich und akzeptiert einen normalen Ordner (keinen geschützten Systemort).',
            'Importierte Medien erscheinen als Karten mit Vorschaubildern im Medien-Panel.',
            'Die Wiedergabe startet in der Zeitleiste, wenn du `Space` drückst.',
            'Der Export öffnet sich und die Vorabprüfung meldet keine blockierenden Probleme.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Wenn ein Schritt fehlschlägt, findest du auf der Seite **Fehlerbehebung** das passende Symptom.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
