import { afterEach, describe, expect, it } from 'vitest'
import { changeAppLanguage } from '@/i18n'
import { makeTimelineAudioItem, makeTimelineVideoItem } from '../../test-helpers'
import { resolveDefaultPreCompName } from './composition-precomp-actions'

describe('compound clip default naming (#10)', () => {
  afterEach(async () => {
    await changeAppLanguage('en')
  })

  it('uses the clip label when precomposing a single clip', () => {
    const video = makeTimelineVideoItem({ label: 'Alpine Shot' })
    expect(resolveDefaultPreCompName([video], 16)).toBe('Alpine Shot')
  })

  it('uses the visual clip label when precomposing a linked A/V pair', () => {
    const video = makeTimelineVideoItem({ id: 'v1', label: 'Interview Cam A', linkedGroupId: 'grp-1' })
    const audio = makeTimelineAudioItem({ id: 'a1', label: 'Interview Audio', linkedGroupId: 'grp-1' })
    expect(resolveDefaultPreCompName([audio, video], 16)).toBe('Interview Cam A')
  })

  it('uses a translated numbered default when multiple unlinked clips are selected', async () => {
    const v1 = makeTimelineVideoItem({ id: 'v1', label: 'Shot A' })
    const v2 = makeTimelineVideoItem({ id: 'v2', label: 'Shot B' })
    expect(resolveDefaultPreCompName([v1, v2], 2)).toBe('Compound Clip 3')

    await changeAppLanguage('it')
    expect(resolveDefaultPreCompName([v1, v2], 2)).toBe('Clip composta 3')
  })
})
