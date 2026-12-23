import { useEffect } from 'react'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { onDomainEvent } from '@/shared/utils/domain-events'

export function useTransitionBreakageNotifications() {
  useEffect(() => {
    return onDomainEvent('timeline.transitionBreakagesDetected', ({ breakages }) => {
      if (breakages.length === 0) return
      toast.warning(i18n.t('timeline.transitionsRemoved', { count: breakages.length }))
    })
  }, [])
}
