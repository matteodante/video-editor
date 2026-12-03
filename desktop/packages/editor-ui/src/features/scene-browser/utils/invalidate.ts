import { invalidateMediaCaptionThumbBlobs } from '../hooks/use-caption-thumbnail'
import { registerMediaCaptionCacheInvalidator } from '../deps/media-library'
import { invalidateEmbeddingsCache } from './embeddings-cache'
import { invalidateLazyThumbCache } from './lazy-thumb'

function invalidateMediaCaptionThumbnails(
  mediaId: string,
  thumbRelPaths: ReadonlyArray<string | undefined> = [],
): void {
  invalidateMediaCaptionThumbBlobs(mediaId, thumbRelPaths)
  invalidateLazyThumbCache(mediaId)
  invalidateEmbeddingsCache(mediaId)
}

const unregisterMediaCaptionCacheInvalidator = registerMediaCaptionCacheInvalidator(
  invalidateMediaCaptionThumbnails,
)

if (import.meta.hot) {
  import.meta.hot.dispose(unregisterMediaCaptionCacheInvalidator)
}
