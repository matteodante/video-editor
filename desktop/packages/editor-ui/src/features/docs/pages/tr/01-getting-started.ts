import type { DocPageContent } from '../../docs-content'

const page = {
  order: 1,
  slug: 'getting-started',
  title: 'Başlarken',
  description:
    'Editor nedir, sistem gereksinimleri nelerdir ve ilk kurgunuz açılıştan dışa aktarmaya kadar nasıl yapılır.',
  category: 'Start',
  related: ['concepts', 'workspaces', 'export'],
  sections: [
    {
      title: 'Editor nedir',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor, yerel Rust, GPU ve FFmpeg motoruyla çalışan **local-first** bir masaüstü video düzenleyicidir. Hesap, yükleme ya da sunucuda render yoktur. Kurgu, efektler, renk, YZ araçları ve dışa aktarma, GPU ve CPU kullanılarak tümüyle kendi bilgisayarınızda çalışır.',
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Medyanız cihazınızda kalır. Editor orijinal dosyalara bağlantı kurar; projeleri, önbellekleri ve dışa aktarmaları diskte sizin seçtiğiniz bir **çalışma alanı klasörüne** yazar.',
        },
      ],
    },
    {
      title: 'Sistem gereksinimleri',
      blocks: [
        {
          kind: 'paragraph',
          text: 'Editor, GPU hızlandırmalı birleştirme ve donanım kod çözme/kodlama ile masaüstü işletim sistemlerinde yerel olarak çalışır.',
        },
        {
          kind: 'table',
          headers: ['Platform', 'Gereksinimler'],
          rows: [
            ['macOS', 'Apple silicon (M serisi), Metal ve VideoToolbox donanım hızlandırma'],
            ['Windows', '64 bit Windows, güncel sürücülü DirectX 12 GPU (D3D11VA / donanım kodlama)'],
          ],
        },
        {
          kind: 'note',
          tone: 'info',
          text: 'Yerel motor, kod çözme ve birleştirme işlemlerini GPU üzerinde yürütür; projeleri ve önbellekleri doğrudan seçtiğiniz çalışma alanı klasörüne kaydeder. Windows üzerinde GPU sürücülerinizi güncel tutun ve önbellek ile dışa aktarmalar için boş disk alanı bırakın.',
        },
      ],
    },
    {
      title: 'İlk kurgunuz',
      blocks: [
        {
          kind: 'steps',
          items: [
            'Uygulamayı başlatın ve istendiğinde yerel diskte okuyup yazabileceğiniz bir **çalışma alanı klasörü** seçin.',
            'Projeler sayfasında **Yeni Proje** düğmesini seçin ve kurgunun çözünürlüğünü ile kare hızını belirleyin.',
            '**Medya** sekmesini açın ve dosya eklemek için **İçe aktar** düğmesini kullanın; medyayı doğrudan kitaplığa da sürükleyebilirsiniz.',
            'Medya panelinden bir klibi zaman çizelgesindeki bir parçaya sürükleyin.',
            'Oynatmak için `Space` tuşuna basın; kare kare ilerlemek için `Left` ve `Right` tuşlarını kullanın.',
            'Çalışırken `Cmd+S` / `Ctrl+S` ile kaydedin; bitmiş videoyu oluşturmak için **Dışa Aktar** seçeneğini kullanın.',
          ],
        },
      ],
    },
    {
      title: 'Kurulumun çalıştığını doğrulayın',
      blocks: [
        {
          kind: 'list',
          items: [
            'Çalışma alanı seçici açılır ve sıradan bir klasörü kabul eder (korumalı bir sistem konumunu kabul etmez).',
            'İçe aktarılan medya, Medya panelinde küçük resimleriyle kartlar olarak görünür.',
            '`Space` tuşuna bastığınızda oynatma zaman çizelgesinden başlar.',
            'Dışa aktarma ekranı açılır ve ön kontrol, engelleyici bir sorun bildirmez.',
          ],
        },
        {
          kind: 'note',
          tone: 'tip',
          text: 'Adımlardan biri başarısız olursa, uygun belirtiyi bulmak için **Sorun Giderme** sayfasına bakın.',
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
