import { existsSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const RUNTIME =
  process.platform === 'win32'
    ? { vendored: 'vendor/onnxruntime/windows-x64', library: 'onnxruntime.dll' }
    : { vendored: 'vendor/onnxruntime/macos-arm64', library: 'libonnxruntime.dylib' }

/**
 * The folder holding the beat model and the ONNX Runtime library that runs it. The apps ship both in their resources,
 * four folders above this file; a checkout has them in `vendor/` after `scripts/fetch-beat-model.sh` and
 * `scripts/fetch-onnxruntime.sh`. `EDITOR_MODELS_DIR` and `EDITOR_ONNXRUNTIME_PATH` replace these places. Null when
 * either is missing.
 */
export function findBeatModel(env = process.env) {
  const around = (override, ...places) =>
    override
      ? [override]
      : ['../../../..', '../../../../..'].flatMap((above) => places.map((place) => path.resolve(here, above, place)))
  const modelsDir = around(env.EDITOR_MODELS_DIR, 'models', 'vendor/models').find((dir) =>
    existsSync(path.join(dir, 'beat-this-small')),
  )
  const runtime = around(
    env.EDITOR_ONNXRUNTIME_PATH,
    `onnxruntime/${RUNTIME.library}`,
    `${RUNTIME.vendored}/${RUNTIME.library}`,
  ).find((file) => existsSync(file))
  return modelsDir && runtime ? { modelsDir, runtime } : null
}
