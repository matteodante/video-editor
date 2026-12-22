import path from 'node:path'
import { it } from 'vitest'
import { expectShippedLibrary } from './example-library'

it('ships an example project the app can install', async () => {
  const library = path.resolve(import.meta.dirname, '../../../../docs/examples/library')
  await expectShippedLibrary(library, ['example-look-no-hands'], 24_000_000)
})
