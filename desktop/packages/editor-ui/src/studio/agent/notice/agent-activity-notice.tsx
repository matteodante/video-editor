import { useEffect } from 'react'
import i18n from 'i18next'
import { createLogger } from '@/shared/logging/logger'
import { useTimelineCommandStore } from '@/features/timeline/stores/timeline-command-store'
import {
  createAgentActivityNotice,
  type NoticePhase,
  type NoticeToast,
} from './agent-activity'

const log = createLogger('AgentNotice')

export function agentNoticeMessage(count: number): string {
  return i18n.t('editor.agentNotice.edits', {
    count,
    defaultValue_one: 'Agent: {{count}} edit',
    defaultValue_other: 'Agent: {{count}} edits',
  })
}

const pageToast: NoticeToast = {
  show(id: string, message: string, phase: NoticePhase) {
    window.dispatchEvent(new Event('freecut:ensure-toaster'))
    void import('sonner')
      .then(({ toast }) => {
        const options = { id, duration: Infinity }
        if (phase === 'end') toast.success(message, options)
        else toast(message, options)
      })
      .catch((error: unknown) => log.warn('Failed to show the agent activity notice', error))
  },
  dismiss(id: string) {
    void import('sonner')
      .then(({ toast }) => toast.dismiss(id))
      .catch((error: unknown) => log.warn('Failed to clear the agent activity notice', error))
  },
}

export function AgentActivityNotice(): null {
  useEffect(() => {
    const notice = createAgentActivityNotice({
      store: useTimelineCommandStore,
      toast: pageToast,
      message: agentNoticeMessage,
    })
    const stop = notice.start()
    const onUserInput = (event: Event) => {
      if (event.isTrusted) notice.userAction()
    }
    document.addEventListener('pointerdown', onUserInput, true)
    document.addEventListener('keydown', onUserInput, true)
    return () => {
      document.removeEventListener('pointerdown', onUserInput, true)
      document.removeEventListener('keydown', onUserInput, true)
      stop()
    }
  }, [])
  return null
}
