import { vi } from 'vitest'

/** In-memory subset used for model lookup, size inspection and removal. */
export function mockModelCaches(
  buckets: Record<string, readonly (string | { url: string; contentLength: number })[]>,
) {
  const caches = new Map<string, Map<string, Response>>()
  for (const [name, entries] of Object.entries(buckets)) {
    const cache = new Map<string, Response>()
    for (const entry of entries) {
      const url = typeof entry === 'string' ? entry : entry.url
      const headers =
        typeof entry === 'string' ? undefined : { 'content-length': String(entry.contentLength) }
      cache.set(url, new Response(null, { headers }))
    }
    caches.set(name, cache)
  }

  vi.stubGlobal('caches', {
    has: async (name: string) => caches.has(name),
    open: async (name: string) => {
      const cache = caches.get(name)
      if (!cache) throw new Error('Unexpected cache access')
      return {
        keys: async () => Array.from(cache.keys(), (url) => new Request(url)),
        match: async (request: Request) => cache.get(request.url),
        delete: async (request: Request) => cache.delete(request.url),
      }
    },
  })
  return { listUrls: (name: string) => Array.from(caches.get(name)?.keys() ?? []) }
}
