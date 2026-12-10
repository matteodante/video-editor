import { useSessionStore } from '@/features/editor/deps/timeline-store'

/** Run several timeline edits as one undo step and one session command. */
export function editInOneStep(type: string, payload: Record<string, unknown>, run: () => void): void {
  const session = useSessionStore.getState()
  session.beginTransaction()
  try {
    run()
  } finally {
    session.commitTransaction({ type, payload })
  }
}
