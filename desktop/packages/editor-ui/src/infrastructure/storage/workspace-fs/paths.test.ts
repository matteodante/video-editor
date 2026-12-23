import { describe, expect, it } from 'vitest'
import { sanitizeWorkspaceFileName } from './paths'

describe('sanitizeWorkspaceFileName', () => {
  it('avoids the names Windows reserves, which end at the first dot', () => {
    expect(['CON.mp4', 'con.1.mp4', 'Lpt1.final.mov', 'Concert.1.mp4'].map((name) => sanitizeWorkspaceFileName(name))).toEqual([
      'CON_.mp4',
      'con_.1.mp4',
      'Lpt1_.final.mov',
      'Concert.1.mp4',
    ])
  })

  it('answers with the fallback of the caller when nothing is left', () => {
    expect(sanitizeWorkspaceFileName('...', 'export')).toBe('export')
    expect(sanitizeWorkspaceFileName('  ')).toBe('source.bin')
  })
})
