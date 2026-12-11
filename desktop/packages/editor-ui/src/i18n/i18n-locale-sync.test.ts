import { afterAll, describe, expect, it, vi } from 'vitest'

describe('UX-10: i18n startup locale synchronization', () => {
  const originalNavigator = Object.getOwnPropertyDescriptor(globalThis, 'navigator')

  afterAll(() => {
    if (originalNavigator) {
      Object.defineProperty(globalThis, 'navigator', originalNavigator)
    }
    vi.resetModules()
  })

  it('calls changeLanguage for non-English initial OS locale so resolvedLanguage matches active locale', async () => {
    vi.resetModules()
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: { language: 'it-IT', languages: ['it-IT', 'it'] },
    })

    const { i18n, i18nReady } = await import('./index')
    await i18nReady

    expect(i18n.resolvedLanguage).toBe('it')
    expect(i18n.language).toBe('it')
  })
})
