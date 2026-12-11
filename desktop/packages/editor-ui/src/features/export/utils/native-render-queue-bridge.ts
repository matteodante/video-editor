import type {
  NativeRenderQueueBridge,
  NativeRenderQueueJob,
  NativeRenderQueueJobSpec,
  NativeRenderQueueSnapshot,
} from '@editor/host-bridge'

export type {
  NativeRenderQueueBridge,
  NativeRenderQueueJob,
  NativeRenderQueueJobSpec,
  NativeRenderQueueSnapshot,
}

let testBridgeOverride: NativeRenderQueueBridge | null | undefined

export function setNativeRenderQueueBridgeForTests(
  bridge: NativeRenderQueueBridge | null | undefined,
): void {
  testBridgeOverride = bridge
}

export function getNativeRenderQueueBridge(): NativeRenderQueueBridge | null {
  if (testBridgeOverride !== undefined) {
    return testBridgeOverride
  }
  if (typeof window === 'undefined') {
    return null
  }
  return window.editorHost?.export?.renderQueue ?? null
}
