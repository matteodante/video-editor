export type DesktopMicrophoneAccess =
  | 'granted'
  | 'denied'
  | 'restricted'
  | 'not-determined'
  | 'unknown'

export async function askDesktopMicrophone(): Promise<DesktopMicrophoneAccess | null> {
  if (typeof window === 'undefined') return null
  const hostRequest = window.editorHost?.audio?.requestMicrophone
  if (!hostRequest) return null
  try {
    return (await hostRequest()) as DesktopMicrophoneAccess
  } catch {
    return null
  }
}

export function isMicrophoneBlockedBySystem(access: DesktopMicrophoneAccess | null): boolean {
  return access === 'denied' || access === 'restricted'
}
