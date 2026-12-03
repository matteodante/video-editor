export const CUBE_MIN_SIZE = 2

export const CUBE_MAX_SIZE = 65

export const CUBE_MAX_SHAPER_SIZE = 65536

export type CubeEntryOrder = 'red-fastest' | 'blue-fastest'

export type CubeDomain = readonly [number, number, number]

interface CubeTable {
  readonly size: number
  readonly data: Float32Array
}

export interface CubeLut3D extends CubeTable {
  readonly domainMin: CubeDomain
  readonly domainMax: CubeDomain
}

export interface CubeLut1D extends CubeTable {
  readonly domainMin: CubeDomain
  readonly domainMax: CubeDomain
}

export interface ParsedCube {
  readonly title: string | null
  readonly lut3d: CubeLut3D | null
  readonly shaper: CubeLut1D | null
}

export interface ParseCubeOptions {
  readonly entryOrder?: CubeEntryOrder
}

interface CubeParseState {
  title: string | null
  shaper: CubeTable | null
  table: CubeTable | null
  domainMin: [number, number, number]
  domainMax: [number, number, number]
  written: number
  dataStarted: boolean
  blueFastest: boolean
}

const CHAR_TAB = 9
const CHAR_CARRIAGE_RETURN = 13
const CHAR_SPACE = 32
const CHAR_HASH = 35
const CHAR_QUOTE = 34
const CHAR_BOM = 0xfeff
const CHAR_PLUS = 43
const CHAR_MINUS = 45
const CHAR_DOT = 46
const CHAR_DIGIT_ZERO = 48
const CHAR_DIGIT_NINE = 57
const CHAR_UPPER_A = 65
const CHAR_UPPER_Z = 90
const CHAR_LOWER_A = 97
const CHAR_LOWER_Z = 122
const CHAR_UNDERSCORE = 95

function isSpaceCode(code: number): boolean {
  return (
    code === CHAR_SPACE || code === CHAR_TAB || code === CHAR_CARRIAGE_RETURN || code === CHAR_BOM
  )
}

function isDigitCode(code: number): boolean {
  return code >= CHAR_DIGIT_ZERO && code <= CHAR_DIGIT_NINE
}

function isAsciiLetter(code: number): boolean {
  return (
    (code >= CHAR_UPPER_A && code <= CHAR_UPPER_Z) || (code >= CHAR_LOWER_A && code <= CHAR_LOWER_Z)
  )
}

function isDataStart(code: number): boolean {
  return isDigitCode(code) || code === CHAR_MINUS || code === CHAR_PLUS || code === CHAR_DOT
}

function isSignCode(code: number): boolean {
  return code === CHAR_MINUS || code === CHAR_PLUS
}

function isDotCode(code: number): boolean {
  return code === CHAR_DOT
}

function isExponentCode(code: number): boolean {
  return code === 101 || code === 69
}

function skipSpaces(text: string, start: number, end: number): number {
  let index = start
  while (index < end && isSpaceCode(text.charCodeAt(index))) index++
  return index
}

function scanDigits(text: string, start: number, end: number): number {
  let index = start
  while (index < end && isDigitCode(text.charCodeAt(index))) index++
  return index
}

function scanNumber(text: string, start: number, end: number): number {
  let index = start
  if (isSignCode(text.charCodeAt(index))) index++
  index = scanDigits(text, index, end)
  if (isDotCode(text.charCodeAt(index))) index = scanDigits(text, index + 1, end)
  if (isExponentCode(text.charCodeAt(index))) {
    let after = index + 1
    if (isSignCode(text.charCodeAt(after))) after++
    index = scanDigits(text, after, end)
  }
  return index
}

interface NumberToken {
  readonly value: number
  readonly next: number
}

function readNumber(text: string, start: number, end: number, lineNumber: number): NumberToken {
  const from = skipSpaces(text, start, end)
  const next = scanNumber(text, from, end)
  if (next === from) {
    throw new Error(
      `Invalid .cube file: expected a number on line ${lineNumber}, got "${text.slice(from, end).trim()}"`,
    )
  }
  const token = text.slice(from, next)
  const value = Number(token)
  if (!Number.isFinite(value)) {
    throw new Error(`Invalid .cube file: "${token}" on line ${lineNumber} is not a finite number`)
  }
  if (next < end && !isSpaceCode(text.charCodeAt(next))) {
    throw new Error(
      `Invalid .cube file: unexpected "${text.slice(next, end).trim()}" after a number on line ${lineNumber}`,
    )
  }
  return { value, next }
}

function readSize(text: string, start: number, end: number, lineNumber: number): NumberToken {
  const from = skipSpaces(text, start, end)
  const next = scanDigits(text, from, end)
  if (next === from) {
    throw new Error(
      `Invalid .cube file: expected an integer on line ${lineNumber}, got "${text.slice(from, end).trim()}"`,
    )
  }
  return { value: Number(text.slice(from, next)), next }
}

function expectLineEnd(text: string, next: number, end: number, lineNumber: number): void {
  const index = skipSpaces(text, next, end)
  if (index < end) {
    throw new Error(
      `Invalid .cube file: unexpected "${text.slice(index, end).trim()}" on line ${lineNumber}`,
    )
  }
}

function commentStart(text: string, start: number, end: number): number {
  for (let index = start; index < end; index++) {
    if (text.charCodeAt(index) === CHAR_HASH) return index
  }
  return end
}

function describeSizes(state: CubeParseState): string {
  const parts: string[] = []
  if (state.shaper !== null) parts.push(`LUT_1D_SIZE ${state.shaper.size}`)
  if (state.table !== null) parts.push(`LUT_3D_SIZE ${state.table.size}`)
  return parts.join(' and ')
}

function applyTitle(state: CubeParseState, text: string, keywordEnd: number, end: number): void {
  const index = skipSpaces(text, keywordEnd, end)
  if (index < end && text.charCodeAt(index) === CHAR_QUOTE) {
    const close = text.lastIndexOf('"', end - 1)
    state.title = close > index ? text.slice(index + 1, close) : text.slice(index + 1, end).trim()
    return
  }
  state.title = text.slice(index, end).trim()
}

function applySize(
  state: CubeParseState,
  text: string,
  keywordEnd: number,
  end: number,
  lineNumber: number,
  is1d: boolean,
): void {
  const keyword = is1d ? 'LUT_1D_SIZE' : 'LUT_3D_SIZE'
  const contentEnd = commentStart(text, keywordEnd, end)
  const parsed = readSize(text, keywordEnd, contentEnd, lineNumber)
  expectLineEnd(text, parsed.next, contentEnd, lineNumber)
  if (state.dataStarted) {
    throw new Error(`Invalid .cube file: ${keyword} appears after the data, on line ${lineNumber}`)
  }
  const limit = is1d ? CUBE_MAX_SHAPER_SIZE : CUBE_MAX_SIZE
  if (parsed.value < CUBE_MIN_SIZE || parsed.value > limit) {
    throw new Error(
      `Invalid .cube file: ${keyword} must be an integer between ${CUBE_MIN_SIZE} and ${limit}, got ${parsed.value}`,
    )
  }
  if (is1d) {
    if (state.shaper !== null) {
      throw new Error(`Invalid .cube file: ${keyword} appears twice`)
    }
    state.shaper = { size: parsed.value, data: new Float32Array(parsed.value * 3) }
    return
  }
  if (state.table !== null) {
    throw new Error(`Invalid .cube file: ${keyword} appears twice`)
  }
  const entries = parsed.value * parsed.value * parsed.value
  state.table = { size: parsed.value, data: new Float32Array(entries * 3) }
}

function applyDomain(
  text: string,
  keywordEnd: number,
  end: number,
  lineNumber: number,
  target: [number, number, number],
): void {
  const contentEnd = commentStart(text, keywordEnd, end)
  let index = keywordEnd
  for (let channel = 0; channel < 3; channel++) {
    const parsed = readNumber(text, index, contentEnd, lineNumber)
    target[channel] = parsed.value
    index = parsed.next
  }
  expectLineEnd(text, index, contentEnd, lineNumber)
}

function scanKeyword(text: string, start: number, end: number): number {
  let index = start
  while (index < end) {
    const code = text.charCodeAt(index)
    if (isAsciiLetter(code) || isDigitCode(code) || code === CHAR_UNDERSCORE) index++
    else break
  }
  return index
}

function handleKeyword(
  state: CubeParseState,
  text: string,
  start: number,
  end: number,
  lineNumber: number,
): void {
  const keywordEnd = scanKeyword(text, start, end)
  switch (text.slice(start, keywordEnd)) {
    case 'TITLE':
      applyTitle(state, text, keywordEnd, end)
      return
    case 'LUT_1D_SIZE':
      applySize(state, text, keywordEnd, end, lineNumber, true)
      return
    case 'LUT_3D_SIZE':
      applySize(state, text, keywordEnd, end, lineNumber, false)
      return
    case 'DOMAIN_MIN':
      applyDomain(text, keywordEnd, end, lineNumber, state.domainMin)
      return
    case 'DOMAIN_MAX':
      applyDomain(text, keywordEnd, end, lineNumber, state.domainMax)
      return
    default:
      return
  }
}

function blueFastestToRedFastest(index: number, size: number): number {
  const blue = index % size
  const green = Math.floor(index / size) % size
  const red = Math.floor(index / (size * size))
  return (blue * size + green) * size + red
}

function writeEntry(
  state: CubeParseState,
  rgb: readonly [number, number, number],
  lineNumber: number,
): void {
  const shaper = state.shaper
  if (shaper !== null && state.written < shaper.size) {
    const offset = state.written * 3
    shaper.data[offset] = rgb[0]
    shaper.data[offset + 1] = rgb[1]
    shaper.data[offset + 2] = rgb[2]
    state.written++
    return
  }
  const table = state.table
  const shaperEntries = shaper === null ? 0 : shaper.size
  if (table === null) {
    throw new Error(
      `Invalid .cube file: expected ${shaperEntries} data entries for ${describeSizes(state)}, got more`,
    )
  }
  const index = state.written - shaperEntries
  const entries = table.size * table.size * table.size
  if (index >= entries) {
    throw new Error(
      `Invalid .cube file: expected ${shaperEntries + entries} data entries for ${describeSizes(state)}, got more (line ${lineNumber})`,
    )
  }
  const target = state.blueFastest ? blueFastestToRedFastest(index, table.size) : index
  const offset = target * 3
  table.data[offset] = rgb[0]
  table.data[offset + 1] = rgb[1]
  table.data[offset + 2] = rgb[2]
  state.written++
}

function parseDataLine(
  state: CubeParseState,
  text: string,
  start: number,
  end: number,
  lineNumber: number,
): void {
  if (state.shaper === null && state.table === null) {
    throw new Error(
      `Invalid .cube file: data before LUT_1D_SIZE or LUT_3D_SIZE, on line ${lineNumber}`,
    )
  }
  state.dataStarted = true
  const contentEnd = commentStart(text, start, end)
  const rgb: [number, number, number] = [0, 0, 0]
  let index = start
  let values = 0
  while (true) {
    const next = skipSpaces(text, index, contentEnd)
    if (next >= contentEnd) break
    const parsed = readNumber(text, next, contentEnd, lineNumber)
    rgb[values % 3] = parsed.value
    values++
    index = parsed.next
    if (values % 3 === 0) writeEntry(state, rgb, lineNumber)
  }
  if (values % 3 !== 0) {
    throw new Error(
      `Invalid .cube file: line ${lineNumber} holds ${values} values, not a multiple of three`,
    )
  }
}

function parseLines(state: CubeParseState, text: string): void {
  const length = text.length
  let lineNumber = 0
  let lineStart = 0
  while (lineStart <= length) {
    const newline = text.indexOf('\n', lineStart)
    const lineEnd = newline === -1 ? length : newline
    lineNumber++
    const start = skipSpaces(text, lineStart, lineEnd)
    if (start < lineEnd && text.charCodeAt(start) !== CHAR_HASH) {
      const first = text.charCodeAt(start)
      if (isAsciiLetter(first)) {
        handleKeyword(state, text, start, lineEnd, lineNumber)
      } else if (isDataStart(first)) {
        parseDataLine(state, text, start, lineEnd, lineNumber)
      }
    }
    if (newline === -1) return
    lineStart = newline + 1
  }
}

function finishCube(state: CubeParseState): ParsedCube {
  if (state.shaper === null && state.table === null) {
    throw new Error('Invalid .cube file: missing LUT_3D_SIZE or LUT_1D_SIZE')
  }
  const shaperEntries = state.shaper === null ? 0 : state.shaper.size
  const gridEntries =
    state.table === null ? 0 : state.table.size * state.table.size * state.table.size
  if (state.written !== shaperEntries + gridEntries) {
    throw new Error(
      `Invalid .cube file: expected ${shaperEntries + gridEntries} data entries for ${describeSizes(state)}, got ${state.written}`,
    )
  }

  const domainMin: CubeDomain = [state.domainMin[0], state.domainMin[1], state.domainMin[2]]
  const domainMax: CubeDomain = [state.domainMax[0], state.domainMax[1], state.domainMax[2]]
  const shaper: CubeLut1D | null =
    state.shaper === null
      ? null
      : { size: state.shaper.size, data: state.shaper.data, domainMin, domainMax }
  const lut3d: CubeLut3D | null =
    state.table === null
      ? null
      : { size: state.table.size, data: state.table.data, domainMin, domainMax }

  return { title: state.title, lut3d, shaper }
}

export function parseCube(text: string, options: ParseCubeOptions = {}): ParsedCube {
  const state: CubeParseState = {
    title: null,
    shaper: null,
    table: null,
    domainMin: [0, 0, 0],
    domainMax: [1, 1, 1],
    written: 0,
    dataStarted: false,
    blueFastest: options.entryOrder === 'blue-fastest',
  }
  parseLines(state, text)
  return finishCube(state)
}
