export { captionVideo, captionImage } from '@/infrastructure/analysis/media-tagger'
export type { MediaCaption } from '@/infrastructure/analysis/media-tagger'
export {
  embeddingsProvider,
  EMBEDDING_MODEL_ID,
  EMBEDDING_MODEL_DIM,
  clipProvider,
  CLIP_MODEL_ID,
  CLIP_EMBEDDING_DIM,
  buildEmbeddingText,
  extractDominantColors,
} from '@/infrastructure/analysis/embeddings'
