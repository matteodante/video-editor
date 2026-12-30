import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import type { ExportPreflightSeverity } from '../utils/export-preflight'
import { ExportPreflightPanel } from './export-preflight-panel'

vi.mock('react-i18next')

it('puts blocking errors ahead of other checks and offers to expand the list', () => {
  const severities: ExportPreflightSeverity[] = ['info', 'info', 'warning', 'info', 'error']
  const html = renderToStaticMarkup(<ExportPreflightPanel preflight={{
    canExport: false, predictedRenderPath: 'worker', estimatedDurationSeconds: 1,
    checks: severities.map((severity, index) => ({
      severity, id: String(index), titleKey: 'title-' + severity, detailKey: 'detail-' + index,
    })),
  }} />)
  expect(html).toContain('title-error')
  expect(html.indexOf('title-error')).toBeLessThan(html.indexOf('title-warning'))
  expect(html).toContain('export.preflight.showAll')
  expect(html).not.toContain('detail-3')
})

it.each(SUPPORTED_LANGUAGE_CODES)('translates dialog actions and download counts in %s', (lang) => {
  const t = localeTranslator(lang)
  for (const key of ['export.preflight.showAll', 'export.preflight.showLess', 'export.renderQueue.exportsLoadError']) {
    expect(t(key)).not.toBe(key)
  }
  expect(t('projects.card.actions', { name: 'Test Project' })).toContain('Test Project')
  const progress = t('transcription.download.loadedProgress', { loaded: '7 MB', total: '12 MB' })
  expect(progress).toContain('7 MB')
  expect(progress).toContain('12 MB')
})
