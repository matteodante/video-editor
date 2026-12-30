import { i18n } from '@/i18n'

type ImportProblem = 'read' | 'copy' | 'save' | 'empty' | 'unsupported'

export function importProblem(file: string, reason: ImportProblem): string {
  return `${file} — ${i18n.t(`media.importFeedback.${reason}`)}`
}

export function importSummary(
  imported: number,
  duplicates: string[],
  codecs: string[],
  errors: string[],
): string {
  if (!duplicates.length && !codecs.length && !errors.length) return ''
  const parts: string[] = []
  if (imported) parts.push(i18n.t('media.importFeedback.imported', { count: imported }))
  if (duplicates.length) {
    parts.push(i18n.t('media.importFeedback.duplicates', { files: duplicates.join(', ') }))
  }
  if (codecs.length) {
    parts.push(i18n.t('media.importFeedback.codecs', { codecs: [...new Set(codecs)].join(', ') }))
  }
  return [...parts, ...errors].join(' ')
}
