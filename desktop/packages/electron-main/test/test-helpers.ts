import { mkdtempSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach } from 'vitest'

/**
 * Allocate temporary directories scoped to each test and remove them in `afterEach`.
 * Supports both async (`makeTempDir`) and sync (`makeTempDirSync`) callers.
 */
export function useTempDirTracker() {
  const dirs: string[] = []
  afterEach(async () => {
    while (dirs.length > 0) {
      const dir = dirs.pop()!
      await fs.rm(dir, { recursive: true, force: true }).catch(() => {})
    }
  })
  return {
    async makeTempDir(prefix: string): Promise<string> {
      const dir = await fs.mkdtemp(path.join(os.tmpdir(), prefix))
      dirs.push(dir)
      return dir
    },
    makeTempDirSync(prefix: string): string {
      const dir = mkdtempSync(path.join(os.tmpdir(), prefix))
      dirs.push(dir)
      return dir
    },
  }
}
