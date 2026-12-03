// A release build's cargo environment: the paths of the machine that builds it (its home folder, the checkout,
// cargo's home with the registry, a target directory set outside the checkout) are remapped in what the binaries
// record (panic locations, debug info), so an installer names none of them. rustc applies the last prefix that
// matches, so the most specific come last. Strings a crate bakes in with env!() are not remapped.
import os from 'node:os'
import path from 'node:path'

export function releaseCargoEnv(repoRoot, env = process.env) {
  const remaps = [
    [os.homedir(), '~'],
    [repoRoot, '.'],
    [env.CARGO_HOME || path.join(os.homedir(), '.cargo'), 'cargo'],
  ]
  if (env.CARGO_TARGET_DIR) remaps.push([env.CARGO_TARGET_DIR, 'target'])
  const flags = remaps.map(([from, to]) => `--remap-path-prefix=${path.resolve(from)}=${to}`)
  const own = env.CARGO_ENCODED_RUSTFLAGS ?? (env.RUSTFLAGS ?? '').split(' ').filter(Boolean).join('\x1f')
  return { ...env, CARGO_ENCODED_RUSTFLAGS: [own, ...flags].filter(Boolean).join('\x1f') }
}