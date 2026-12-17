import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { createLogger } from '@/shared/logging/logger'
import { splitAtSceneCuts } from './split'

const logger = createLogger('SplitAtSceneCuts')

export async function splitAtSceneCutsFromMenu(clipId: string): Promise<void> {
  const progress = toast.loading(i18n.t('timeline.sceneDetection.detectingScenes'))
  try {
    const count = await splitAtSceneCuts(clipId)
    if (count > 0) toast.success(i18n.t('timeline.sceneDetection.splitAtScenes', { count }))
    else toast.info(i18n.t('timeline.sceneDetection.noScenesDetected'))
  } catch (error) {
    logger.warn('Splitting at the scene cuts failed', error)
    toast.error(i18n.t('timeline.sceneDetection.failed'))
  } finally {
    toast.dismiss(progress)
  }
}
