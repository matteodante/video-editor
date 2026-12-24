import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, expect, it, vi } from 'vitest'

type InputProps = ComponentProps<'input'>
const fields: InputProps[] = []

vi.mock('@/components/ui/input', () => ({
  Input: (props: InputProps) => {
    fields.push(props)
    return null
  },
}))
vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key, ready: true }),
}))

import { DopesheetHeaderFrameInputs } from './dopesheet-header-frame-inputs'
import { planLocalHeaderFrameCommit } from './header-frame-input-actions'
import { useHeaderFrameInputs } from './use-header-frame-inputs'

const move = vi.fn(() => ({ didMove: true, appliedDeltaFrames: 0 }))
const setDraft = vi.fn()

function Header() {
  const inputs = useHeaderFrameInputs({
    selectedFrameSummary: {
      hasSelection: true,
      hasMixedFrames: false,
      localFrame: 12,
      globalFrame: 112,
    },
    currentFrame: 0,
    globalFrame: 100,
    totalFrames: 60,
    transitionBlockedRanges: [],
    onKeyframeMove: () => {},
    moveSelectedKeyframesByDelta: move,
  })
  // The server render runs no effects: these are the drafts after a person typed.
  return (
    <DopesheetHeaderFrameInputs
      {...inputs}
      disabled={false}
      inputsEnabled
      totalFrames={60}
      globalFrame={100}
      setLocalFrameInputValue={setDraft}
      setGlobalFrameInputValue={setDraft}
    />
  )
}

beforeEach(() => {
  fields.length = 0
  vi.clearAllMocks()
  renderToStaticMarkup(<Header />)
})

it('keeps what is typed in the frame fields and moves the keys on Enter or on leaving', () => {
  expect(fields).toHaveLength(2)
  for (const field of fields) {
    field.onChange?.({ target: { value: '3' } } as never)
    expect(setDraft).toHaveBeenLastCalledWith('3')
    expect(move).not.toHaveBeenCalled()

    field.onBlur?.({} as never)
    expect(move).toHaveBeenCalledTimes(1)

    const enter = { key: 'Enter', preventDefault: vi.fn(), currentTarget: { blur: () => field.onBlur?.({} as never) } }
    field.onKeyDown?.(enter as never)
    // Enter also takes the focus away: that is still one move.
    expect(move).toHaveBeenCalledTimes(2)
    move.mockClear()
  }
})

it('leaves the key where it is when the field is emptied', () => {
  const plan = (inputValue: string) =>
    planLocalHeaderFrameCommit({
      inputValue,
      selectedFrameSummary: { hasMixedFrames: false, localFrame: 12, globalFrame: 112 },
      totalFrames: 60,
      transitionBlockedRanges: [],
    })
  expect(plan('')).toBeNull()
  expect(plan('0')?.targetLocalFrame).toBe(0)
})
