/** Opt-in build exclusions. Pass the same list as DesktopShellOptions.disabledOptionalFeatures. */
export function optionalAi(features) {
  const stub = '\0editor:disabled-kokoro'
  return {
    name: 'editor-optional-ai',
    enforce: 'pre',
    config(config) {
      // The editor public directory contains only the MOSS runtime. Hosts with their own
      // public directory should keep it and omit the editor's public assets from staging.
      if (features.includes('moss-tts') && typeof config.publicDir === 'string' &&
          config.publicDir.replaceAll('\\', '/').replace(/\/$/, '').endsWith('/editor-ui/public')) {
        return { publicDir: false }
      }
    },
    resolveId(id, importer) {
      if (features.includes('kokoro-tts') && id === './kokoro-runtime' &&
          importer?.replaceAll('\\', '/').endsWith('/kokoro-tts-service.ts')) return stub
    },
    load(id) {
      if (id === stub) return "export async function loadKokoro() { throw new Error('Speech engine excluded') }"
    },
  }
}

/** Filter for hosts that stage the shared public directory separately with fs.cp. */
export function optionalAiPublicFilter(features) {
  return (source) => !features.includes('moss-tts') || !source.split(/[\\/]/).includes('moss-tts')
}
