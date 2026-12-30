import { expect, it } from 'vitest'
import { levelToMeterFraction } from '../model/mixer-model'
import { peakHoldBottom } from './peak-meter'

it('keeps the entire 2px peak marker inside the meter at 0 dBFS and at silence', () => {
  expect(peakHoldBottom(levelToMeterFraction(1))).toBe('max(0px, calc(100% - 2px))')
  expect(peakHoldBottom(levelToMeterFraction(0))).toBe('max(0px, calc(0% - 2px))')
})
