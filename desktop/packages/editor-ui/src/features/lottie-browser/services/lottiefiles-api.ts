import { requireFeature } from '@/shared/utils/host-policy'
import type { MediaAttribution } from '@/types/storage'

const ENDPOINT = 'https://graphql.lottiefiles.com/2022-08'

const LOTTIEFILES_LICENSE = 'Lottie Simple License (FL 9.13.21)'

export type LottieBrowseCategory = 'featured' | 'popular' | 'recent'

export interface LottieFilesAnimation {
  id: string
  name: string
  lottieUrl: string
  imageUrl: string | null
  bgColor: string | null
  author: string | null
  authorPath: string | null
}

export interface LottiePage {
  items: LottieFilesAnimation[]
  endCursor: string | null
  hasNextPage: boolean
  totalCount: number
}

interface RawNode {
  id: number | string
  name: string | null
  lottieUrl: string | null
  imageUrl: string | null
  bgColor: string | null
  createdBy: { name: string | null; username: string | null } | null
}

interface RawConnection {
  totalCount?: number
  pageInfo: { hasNextPage: boolean; endCursor: string | null }
  edges: Array<{ node: RawNode }>
}

const NODE_FIELDS = `
  id
  name
  lottieUrl
  imageUrl
  bgColor
  createdBy { name username }
`

export function offsetToCursor(offset: number): string {
  return btoa(`arrayconnection:${offset}`)
}

function rootField(category: LottieBrowseCategory, isSearch: boolean): string {
  if (isSearch) return 'searchPublicAnimations'
  if (category === 'popular') return 'popularPublicAnimations'
  if (category === 'recent') return 'recentPublicAnimations'
  return 'featuredPublicAnimations'
}

function buildQuery(field: string, isSearch: boolean): string {
  const varDefs = isSearch
    ? '($first: Int!, $after: String, $query: String!)'
    : '($first: Int!, $after: String)'
  const args = isSearch
    ? 'query: $query, first: $first, after: $after'
    : 'first: $first, after: $after'
  return `query LottieBrowse${varDefs} {
    ${field}(${args}) {
      totalCount
      pageInfo { hasNextPage endCursor }
      edges { node { ${NODE_FIELDS} } }
    }
  }`
}

function mapNode(node: RawNode): LottieFilesAnimation | null {
  if (!node.lottieUrl) return null
  return {
    id: String(node.id),
    name: node.name?.trim() || 'Untitled',
    lottieUrl: node.lottieUrl,
    imageUrl: node.imageUrl ?? null,
    bgColor: node.bgColor ?? null,
    author: node.createdBy?.name?.trim() || null,
    authorPath: node.createdBy?.username ?? null,
  }
}

export async function fetchLottieAnimations(params: {
  category: LottieBrowseCategory
  query?: string
  after?: string | null
  first?: number
  signal?: AbortSignal
}): Promise<LottiePage> {
  requireFeature('lottie-online')
  const trimmed = params.query?.trim() ?? ''
  const isSearch = trimmed.length > 0
  const field = rootField(params.category, isSearch)

  const variables: Record<string, unknown> = {
    first: params.first ?? 30,
    after: params.after ?? null,
  }
  if (isSearch) variables.query = trimmed

  const response = await fetch(ENDPOINT, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ query: buildQuery(field, isSearch), variables }),
    signal: params.signal,
  })

  if (!response.ok) {
    throw new Error(`LottieFiles request failed (${response.status})`)
  }

  const json = (await response.json()) as {
    data?: Record<string, RawConnection | null | undefined>
    errors?: Array<{ message: string }>
  }

  if (json.errors?.length) {
    throw new Error(json.errors[0]?.message ?? 'LottieFiles returned an error')
  }

  const connection = json.data?.[field]
  if (!connection) {
    return { items: [], endCursor: null, hasNextPage: false, totalCount: 0 }
  }

  const items = connection.edges
    .map((edge) => mapNode(edge.node))
    .filter((node): node is LottieFilesAnimation => node !== null)

  return {
    items,
    endCursor: connection.pageInfo.endCursor,
    hasNextPage: connection.pageInfo.hasNextPage,
    totalCount: connection.totalCount ?? items.length,
  }
}

export function buildLottieAttribution(animation: LottieFilesAnimation): MediaAttribution {
  return {
    provider: 'LottieFiles',
    author: animation.author ?? undefined,
    authorUrl: animation.authorPath ? `https://lottiefiles.com${animation.authorPath}` : undefined,
    sourceId: animation.id,
    license: LOTTIEFILES_LICENSE,
  }
}
