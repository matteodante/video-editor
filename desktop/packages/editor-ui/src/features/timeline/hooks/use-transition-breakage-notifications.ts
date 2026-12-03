import { useEffect } from 'react'
import { toast } from 'sonner'
import { onDomainEvent } from '@/shared/utils/domain-events'
import type { TransitionBreakage } from '@/types/transition'

export function useTransitionBreakageNotifications() {
  useEffect(() => {
    return onDomainEvent('timeline.transitionBreakagesDetected', ({ breakages }) => {
      if (breakages.length === 0) return
      showBreakageNotification(breakages)
    })
  }, [])
}

function showBreakageNotification(breakages: TransitionBreakage[]) {
  if (breakages.length === 1) {
    const breakage = breakages[0]!
    toast.warning(breakage.message)
  } else {
    toast.warning(`${breakages.length} transitions removed due to clip changes`)
  }
}
