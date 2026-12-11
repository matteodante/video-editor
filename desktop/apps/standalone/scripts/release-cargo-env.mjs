// A release build's cargo environment: the paths of the machine that builds it (its home folder, the checkout,
// cargo's home with the registry, a target directory set outside the checkout) are remapped in what the binaries
// record (panic locations, debug info), so an installer names none of them. rustc applies the last prefix that
// matches, so the most specific come last. Strings a crate bakes in with env!() are not remapped. On macOS the debug
// info is stripped too: the linker's debug map records each object file's absolute path, which no remap reaches, and
// those files never exist on a user's machine.
import os from 'node:os'
import path from 'node:path'

export function releaseCargoEnv(repoRoot, env = process.env, platform = process.platform) {
  const cargoTargetDir = env.CARGO_TARGET_DIR ? path.resolve(env.CARGO_TARGET_DIR) : undefined
  const remaps = [
    [os.homedir(), '~'],
    [repoRoot, '.'],
    [env.CARGO_HOME || path.join(os.homedir(), '.cargo'), 'cargo'],
  ]
  if (cargoTargetDir) remaps.push([cargoTargetDir, 'target'])
  const flags = remaps.map(([from, to]) => `--remap-path-prefix=${path.resolve(from)}=${to}`)
  if (platform === 'darwin') flags.push('-Cstrip=debuginfo')
  const own = env.CARGO_ENCODED_RUSTFLAGS ?? (env.RUSTFLAGS ?? '').split(' ').filter(Boolean).join('\x1f')
  const cFlags = platform === 'win32'
    ? {
        CFLAGS: [env.CFLAGS, '/DNDEBUG'].filter(Boolean).join(' '),
        CXXFLAGS: [env.CXXFLAGS, '/DNDEBUG'].filter(Boolean).join(' '),
      }
    : {}
  const baseEnv = Object.fromEntries(
    Object.entries(env).filter(([k]) => k.toUpperCase() !== 'EDITOR_DXC_DLL'),
  )
  return {
    ...baseEnv,
    ...cFlags,
    ...(cargoTargetDir ? { CARGO_TARGET_DIR: cargoTargetDir } : {}),
    CARGO_ENCODED_RUSTFLAGS: [own, ...flags].filter(Boolean).join('\x1f'),
  }
}