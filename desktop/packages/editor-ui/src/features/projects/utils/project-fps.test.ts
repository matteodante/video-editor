import { expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import type { Project } from '@/types/project'
import { projectRetime } from './project-fps'
import { createProjectObject } from './project-helpers'

function example(fps: number): Project {
  const project = createProjectObject({ name: 'Frame rate', width: 1920, height: 1080, fps }, 'rate')
  project.timeline = {
    tracks: [],
    items: [
      { id: 'a', type: 'text', label: 'A', trackId: 'v1', from: 60, durationInFrames: 1500 },
      { id: 'b', type: 'text', label: 'B', trackId: 'v2', from: 0, durationInFrames: 500 },
    ],
  }
  return project
}

it('uses the last frame boundary across tracks even when saved duration is stale', () => {
  expect(projectRetime(example(60), 30)).toEqual({ frames: 1560, before: 26, after: 52 })
  expect(projectRetime(example(60), 60000 / 1001)?.after).toBeCloseTo(26.026, 6)
})

it('does not request confirmation for an empty timeline or the same rate', () => {
  expect(projectRetime({ ...example(60), timeline: undefined }, 30)).toBeNull()
  expect(projectRetime(example(59.94), 60000 / 1001)).toBeNull()
})

it.each(SUPPORTED_LANGUAGE_CODES)('shows both durations and the vertical preset in %s', (lang) => {
  const t = localeTranslator(lang)
  const consent = t('projects.form.confirmRetime', { frames: 1560, before: 26, after: 52 })
  for (const value of ['1560', '26', '52']) expect(consent).toContain(value)
  const edit = t('projects.card.editSettings')
  const vertical = t('export.settings.socialVertical', { edit })
  for (const value of [edit, '9:16', 'Shorts / TikTok / Reels']) expect(vertical).toContain(value)
  for (const key of ['outputSquare', 'outputLandscape', 'outputPortrait', 'socialNoCrop']) {
    expect(t('export.settings.' + key)).not.toBe('export.settings.' + key)
  }
})
