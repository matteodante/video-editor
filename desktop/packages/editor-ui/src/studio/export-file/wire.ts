const SCHEME = 'droneclean-export'
const HOST = 'file'
const ID_PATTERN = /^[A-Za-z0-9_-]{1,64}$/

export const EXPORT_URL_SCHEME = SCHEME

function checkedId(id: string): string {
  if (!ID_PATTERN.test(id)) throw new Error(`invalid export id: ${JSON.stringify(id)}`)
  return id
}

export function exportBeginUrl(id: string): string {
  return `${SCHEME}://${HOST}/${checkedId(id)}/begin`
}

export function exportWriteUrl(id: string, position: number): string {
  if (!Number.isSafeInteger(position) || position < 0) throw new Error(`invalid write position: ${position}`)
  return `${SCHEME}://${HOST}/${checkedId(id)}/write?position=${position}`
}

type ShellAnswer<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly message: string }

export interface ExportFileBridge {
  choose(request: {
    readonly suggestedName: string
    readonly extension: string
    readonly title?: string
    readonly native?: true
  }): Promise<ShellAnswer<{ readonly id: string; readonly path: string; readonly name: string } | null>>
  commit(request: {
    readonly id: string
    readonly sidecar?: { readonly content: string }
  }): Promise<ShellAnswer<{ readonly path: string; readonly size: number }>>
  discard(request: { readonly id: string }): Promise<ShellAnswer<null>>
}
