import { isValidElement, type ReactElement, type ReactNode } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const stateHarness = vi.hoisted(() => {
  const states: unknown[] = []
  let idx = 0
  return {
    reset() {
      states.length = 0
      idx = 0
    },
    beginRender() {
      idx = 0
    },
    useState<T>(init: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] {
      const i = idx++
      if (!(i in states)) {
        states[i] = typeof init === 'function' ? (init as () => T)() : init
      }
      return [
        states[i] as T,
        (next: T | ((prev: T) => T)) => {
          states[i] = typeof next === 'function' ? (next as (prev: T) => T)(states[i] as T) : next
        },
      ]
    },
  }
})

const navigateMock = vi.hoisted(() => vi.fn())

vi.mock('react', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react')>()
  return {
    ...actual,
    useState: stateHarness.useState,
  }
})

vi.mock('@tanstack/react-router', () => ({
  useNavigate: () => navigateMock,
}))

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  return {
    ...actual,
    useTranslation: () => ({ t: (key: string) => key, ready: true }),
    Trans: ({ i18nKey }: { i18nKey: string }) => i18nKey,
  }
})

import { AlertDialogAction } from '@/components/ui/alert-dialog'
import { UnsavedChangesDialog } from './unsaved-changes-dialog'

function findElements(
  node: ReactNode,
  predicate: (el: ReactElement<Record<string, unknown>>) => boolean,
  out: ReactElement<Record<string, unknown>>[] = [],
): ReactElement<Record<string, unknown>>[] {
  if (Array.isArray(node)) {
    for (const child of node) findElements(child, predicate, out)
    return out
  }
  if (!isValidElement(node)) return out
  const el = node as ReactElement<Record<string, unknown>>
  if (predicate(el)) out.push(el)
  if (el.props.children) findElements(el.props.children as ReactNode, predicate, out)
  return out
}

function textOf(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  if (Array.isArray(node)) return node.map(textOf).join('')
  if (isValidElement(node)) return textOf((node.props as { children?: ReactNode }).children)
  return ''
}

describe('UnsavedChangesDialog async save lifecycle', () => {
  beforeEach(() => {
    stateHarness.reset()
    navigateMock.mockReset()
  })

  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('uses a plain Button (not Radix AlertDialogAction), keeps Saving... visible, and stays open when onSave rejects', async () => {
    let rejectSave!: (err: Error) => void
    const onSave = vi.fn(
      () =>
        new Promise<void>((_, reject) => {
          rejectSave = reject
        }),
    )
    const onOpenChange = vi.fn()

    const renderTree = () => {
      stateHarness.beginRender()
      return UnsavedChangesDialog({ open: true, onOpenChange, onSave, projectName: 'Demo' })
    }

    const initialTree = renderTree()
    // Must never render Radix AlertDialogAction, which auto-closes on click before async save settles.
    expect(findElements(initialTree, (el) => el.type === AlertDialogAction)).toHaveLength(0)

    const saveBtn = findElements(
      initialTree,
      (el) => el.props['data-testid'] === 'unsaved-save-and-exit',
    )[0]
    expect(saveBtn).toBeDefined()
    expect(textOf(saveBtn!.props.children as ReactNode)).toContain('unsavedChanges.saveAndExit')

    // Click Save & Exit while async save is pending.
    const onClick = saveBtn!.props.onClick as () => void
    onClick()

    const savingTree = renderTree()
    const savingBtn = findElements(
      savingTree,
      (el) => el.props['data-testid'] === 'unsaved-save-and-exit',
    )[0]
    expect(savingBtn?.props.disabled).toBe(true)
    expect(textOf(savingBtn?.props.children as ReactNode)).toContain('unsavedChanges.saving')

    // Attempting to dismiss while saving must be ignored.
    ;(savingTree.props as { onOpenChange?: (open: boolean) => void }).onOpenChange?.(false)
    expect(onOpenChange).not.toHaveBeenCalled()

    // Reject save -> dialog stays open, no navigation, button re-enabled.
    rejectSave(new Error('Disk full'))
    await Promise.resolve()
    await Promise.resolve()

    expect(onOpenChange).not.toHaveBeenCalled()
    expect(navigateMock).not.toHaveBeenCalled()

    const afterRejectTree = renderTree()
    const retryBtn = findElements(
      afterRejectTree,
      (el) => el.props['data-testid'] === 'unsaved-save-and-exit',
    )[0]
    expect(retryBtn?.props.disabled).toBe(false)
    expect(textOf(retryBtn?.props.children as ReactNode)).toContain('unsavedChanges.saveAndExit')
  })

  it('closes the dialog and navigates to /projects once onSave resolves', async () => {
    const onSave = vi.fn(async () => undefined)
    const onOpenChange = vi.fn()

    stateHarness.beginRender()
    const tree = UnsavedChangesDialog({ open: true, onOpenChange, onSave })
    const saveBtn = findElements(
      tree,
      (el) => el.props['data-testid'] === 'unsaved-save-and-exit',
    )[0]
    ;(saveBtn!.props.onClick as () => void)()
    await Promise.resolve()
    await Promise.resolve()

    expect(onSave).toHaveBeenCalledTimes(1)
    expect(onOpenChange).toHaveBeenCalledWith(false)
    expect(navigateMock).toHaveBeenCalledWith({ to: '/projects' })
  })
})
