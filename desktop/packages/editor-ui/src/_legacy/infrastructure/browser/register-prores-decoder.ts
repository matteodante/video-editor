let registerPromise: Promise<void> | null = null

export function ensureProResDecoderRegistered(): Promise<void> {
  if (!registerPromise) {
    registerPromise = import('@mediabunny/prores')
      .then(({ registerProresDecoder }) => {
        registerProresDecoder()
      })
      .catch((error: unknown) => {
        registerPromise = null
        throw error
      })
  }
  return registerPromise
}
