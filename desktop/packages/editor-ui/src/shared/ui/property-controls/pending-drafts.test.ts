import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { storePendingDrafts, usePendingDraft, type PendingDraft } from './pending-drafts'

function field(storeText: () => void): PendingDraft {
  let draft: PendingDraft | undefined
  function Field() {
    draft = usePendingDraft(storeText)
    return null
  }
  renderToStaticMarkup(createElement(Field))
  return draft!
}

describe('pending drafts', () => {
  it('stores the typed text of every field once', () => {
    const [first, second] = [vi.fn(), vi.fn()]
    const [title, number] = [field(first), field(second)]
    title.hold()
    title.hold()
    number.hold()
    storePendingDrafts()
    storePendingDrafts()
    title.store()
    expect(first).toHaveBeenCalledTimes(1)
    expect(second).toHaveBeenCalledTimes(1)
    expect(title.isHeld()).toBe(false)
  })

  it('stores nothing for a field nobody typed in or whose text was dropped', () => {
    const storeText = vi.fn()
    const draft = field(storeText)
    draft.store()
    draft.hold()
    draft.release()
    storePendingDrafts()
    expect(storeText).not.toHaveBeenCalled()
  })
})
