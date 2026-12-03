import { afterEach, describe, expect, it, vi } from 'vitest'
import { askDesktopMicrophone, isMicrophoneBlockedBySystem } from './microphone'

describe('askDesktopMicrophone', () => {
  const originalWindow = (globalThis as { window?: unknown }).window

  afterEach(() => {
    if (originalWindow === undefined) {
      delete (globalThis as { window?: unknown }).window
    } else {
      ;(globalThis as { window?: unknown }).window = originalWindow
    }
  })

  it('prefers window.editorHost.audio.requestMicrophone when available', async () => {
    const requestMicrophone = vi.fn(async () => 'granted' as const)
    const legacyRequest = vi.fn(async () => 'denied' as const)
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { audio: { requestMicrophone } },
      dronecleanDesktop: { microphone: { request: legacyRequest } },
    }

    await expect(askDesktopMicrophone()).resolves.toBe('granted')
    expect(requestMicrophone).toHaveBeenCalledTimes(1)
    expect(legacyRequest).not.toHaveBeenCalled()
  })

  it('returns denied from editorHost and null when editorHost rejects or is absent', async () => {
    ;(globalThis as { window?: unknown }).window = {
      editorHost: { audio: { requestMicrophone: async () => 'denied' as const } },
    }
    await expect(askDesktopMicrophone()).resolves.toBe('denied')

    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        audio: {
          requestMicrophone: async () => {
            throw new Error('ipc failed')
          },
        },
      },
    }
    await expect(askDesktopMicrophone()).resolves.toBeNull()

    ;(globalThis as { window?: unknown }).window = {}
    await expect(askDesktopMicrophone()).resolves.toBeNull()
  })
})

describe('isMicrophoneBlockedBySystem', () => {
  it('returns true only for denied and restricted', () => {
    expect(isMicrophoneBlockedBySystem('denied')).toBe(true)
    expect(isMicrophoneBlockedBySystem('restricted')).toBe(true)
    expect(isMicrophoneBlockedBySystem('granted')).toBe(false)
    expect(isMicrophoneBlockedBySystem('not-determined')).toBe(false)
    expect(isMicrophoneBlockedBySystem('unknown')).toBe(false)
    expect(isMicrophoneBlockedBySystem(null)).toBe(false)
  })
})
