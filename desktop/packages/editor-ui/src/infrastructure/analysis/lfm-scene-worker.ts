import { configureTransformers } from '@/shared/utils/host-policy'
import {
  AutoProcessor,
  AutoModelForImageTextToText,
  RawImage,
  env,
} from '@huggingface/transformers'
import {
  LFM_SCENE_CAPTION_PROMPT,
  parseSceneCaptionResponse,
} from './captioning/scene-caption-format'
import { createModelLoadProgressCallback } from './model-load-progress'
import { TRANSFORMERS_WASM_PATHS } from '@/shared/utils/ort-runtime'

const MODEL_ID = 'LiquidAI/LFM2.5-VL-450M-ONNX'

configureTransformers(env)
env.backends.onnx.wasm!.wasmPaths = TRANSFORMERS_WASM_PATHS

/* eslint-disable @typescript-eslint/no-explicit-any */
let processor: any = null
let model: any = null
/* eslint-enable @typescript-eslint/no-explicit-any */
let loading = false
let disposed = false
let loadGeneration = 0
const DESCRIBE_MAX_NEW_TOKENS = 160

function post(msg: Record<string, unknown>): void {
  self.postMessage(msg)
}

async function loadModel(): Promise<void> {
  if (model && processor) {
    post({ type: 'ready' })
    return
  }
  if (loading) return
  loading = true
  disposed = false
  const thisGen = ++loadGeneration

  try {
    post({ type: 'progress', stage: 'loading-transformers', percent: 0 })
    post({ type: 'progress', stage: 'loading-model', percent: 5 })

    const loadedProcessor = await AutoProcessor.from_pretrained(MODEL_ID)

    if (disposed || thisGen !== loadGeneration) return

    const loadedModel = await AutoModelForImageTextToText.from_pretrained(MODEL_ID, {
      dtype: {
        vision_encoder: 'fp16',
        embed_tokens: 'fp16',
        decoder_model_merged: 'q4',
      },
      device: 'webgpu',
      progress_callback: disposed ? undefined : createModelLoadProgressCallback(post),
    })

    if (disposed || thisGen !== loadGeneration) {
      if (typeof loadedModel.dispose === 'function') loadedModel.dispose()
      return
    }

    processor = loadedProcessor
    model = loadedModel
    post({ type: 'progress', stage: 'ready', percent: 100 })
    post({ type: 'ready' })
  } catch (err) {
    if (!disposed) {
      post({ type: 'error', message: `Model load failed: ${(err as Error).message}` })
    }
  } finally {
    loading = false
  }
}

async function describeImage(id: number, imageBlob: Blob): Promise<void> {
  if (!model || !processor) {
    post({ type: 'error', message: 'Model not loaded' })
    return
  }

  try {
    const image = await RawImage.fromBlob(imageBlob)

    const messages = [
      {
        role: 'user',
        content: [{ type: 'image' }, { type: 'text', text: LFM_SCENE_CAPTION_PROMPT }],
      },
    ]

    const prompt = processor.apply_chat_template(messages, {
      add_generation_prompt: true,
    })

    const inputs = await processor(image, prompt, { add_special_tokens: false })

    const outputs = await model.generate({
      ...inputs,
      max_new_tokens: DESCRIBE_MAX_NEW_TOKENS,
      do_sample: false,
      repetition_penalty: 1.05,
    })

    const decoded = processor.batch_decode(
      outputs.slice(null, [inputs.input_ids.dims.at(-1), null]),
      { skip_special_tokens: true },
    )

    const parsed = parseSceneCaptionResponse(decoded[0] ?? '')
    post({
      type: 'caption',
      id,
      caption: parsed.text,
      sceneData: parsed.sceneData,
    })
  } catch (err) {
    post({ type: 'caption', id, caption: '', error: (err as Error).message })
  }
}

function dispose(): void {
  disposed = true
  if (model) {
    if (typeof model.dispose === 'function') model.dispose()
    model = null
  }
  processor = null
  loading = false
  post({ type: 'disposed' })
}

self.addEventListener('message', (event: MessageEvent) => {
  const msg = event.data
  if (msg.type === 'init') {
    void loadModel()
  } else if (msg.type === 'describe') {
    void describeImage(msg.id, msg.image)
  } else if (msg.type === 'dispose') {
    dispose()
  }
})
