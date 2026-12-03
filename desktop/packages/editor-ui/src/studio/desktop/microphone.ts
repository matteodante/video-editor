export type DesktopMicrophoneAccess =
  | 'granted'
  | 'denied'
  | 'restricted'
  | 'not-determined'
  | 'unknown'

interface MicrophoneBridge {
  request(): Promise<DesktopMicrophoneAccess>
}

export async function askDesktopMicrophone(): Promise<DesktopMicrophoneAccess | null> {
  if (typeof window === 'undefined') return null
  const hostRequest = window.editorHost?.audio?.requestMicrophone
  if (hostRequest) {
    try {
      return (await hostRequest()) as DesktopMicrophoneAccess
    } catch {
      return null
    }
  }
  const bridge = (
    window.dronecleanDesktop as { readonly microphone?: MicrophoneBridge } | undefined
  )?.microphone
  if (!bridge) return null
  try {
    return await bridge.request()
  } catch {
    return null
  }
}

export function isMicrophoneBlockedBySystem(access: DesktopMicrophoneAccess | null): boolean {
  return access === 'denied' || access === 'restricted'
}
