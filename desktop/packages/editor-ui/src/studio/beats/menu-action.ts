import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { createLogger } from '@/shared/logging/logger'
import { markBeats, selectBeatFrames, type BeatMarkMode } from './mark'

const logger = createLogger('MarkBeats')

export async function markBeatsFromMenu(
  clipId: string,
  mode: BeatMarkMode = 'beats',
): Promise<void> {
  const progress = toast.loading(
    i18n.t('timeline.itemActions.beatsAnalysing', { defaultValue: 'Finding the beats…' }),
  )
  try {
    const found = await markBeats(clipId, mode)
    toast.dismiss(progress)
    if (found.beats.length === 0) {
      toast.info(
        i18n.t('timeline.itemActions.beatsNone', {
          defaultValue: 'No beat found in this clip',
        }),
      )
      return
    }
    const selected = selectBeatFrames(found, mode)
    if (selected.length === 0) {
      if (mode === 'bars') {
        toast.info(
          i18n.t('timeline.itemActions.beatsBarsNone', {
            defaultValue: 'No bar starts found in this clip',
          }),
        )
      } else {
        toast.info(
          i18n.t('timeline.itemActions.beatsStrongNone', {
            defaultValue: 'No strong beats found in this clip',
          }),
        )
      }
      return
    }
    toast.success(
      i18n.t('timeline.itemActions.beatsMarked', {
        count: selected.length,
        defaultValue: 'Marked {{count}} beats',
      }),
    )
  } catch (error) {
    toast.dismiss(progress)
    logger.warn('Mark beats failed', error)
    toast.error(
      i18n.t('timeline.itemActions.beatsFailed', {
        defaultValue: 'Could not find the beats of this clip',
      }),
    )
  }
}
