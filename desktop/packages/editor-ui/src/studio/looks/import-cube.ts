import { CUBE_MAX_SIZE, parseCube, type CubeEntryOrder, type ParsedCube } from '@/studio/color/cube'

export type LookImportFailure =
  | {
      readonly code: 'range'
      readonly keyword: string
      readonly min: string
      readonly max: string
    }
  | {
      readonly code: 'too-large'
      readonly size: number
    }
  | {
      readonly code: 'no-grid'
    }
  | {
      readonly code: 'invalid'
      readonly detail: string
    }

export interface ImportedLook {
  readonly parsed: ParsedCube
  readonly size: number
  readonly hasShaper: boolean
  readonly title: string | null
}

export type LookImportResult =
  | { readonly ok: true; readonly look: ImportedLook }
  | { readonly ok: false; readonly failure: LookImportFailure }

const INPUT_RANGE_LINE = /^(LUT_1D_INPUT_RANGE|LUT_3D_INPUT_RANGE)\s+(.*)$/
const LUT_3D_SIZE_LINE = /^LUT_3D_SIZE\s+(.*)$/
const FIRST_TOKEN = /^\S+/

function readRangeValues(rest: string): [string, string] | null {
  const values = rest
    .trim()
    .split(/\s+/)
    .filter((value) => value.length > 0)
  if (values.length < 2) return null
  return [values[0] as string, values[1] as string]
}

function readDeclaredSize(rest: string): number | null {
  const token = FIRST_TOKEN.exec(rest.trim())?.[0]
  if (token === undefined || !/^\d+$/.test(token)) return null
  return Number(token)
}

function checkRangeLine(trimmed: string): LookImportFailure | null {
  const range = INPUT_RANGE_LINE.exec(trimmed)
  if (range === null) return null
  const keyword = range[1] as string
  const values = readRangeValues(range[2] as string)
  if (values === null) {
    return { code: 'invalid', detail: `${keyword} does not hold two numbers` }
  }
  const [min, max] = values
  if (!Number.isFinite(Number(min)) || !Number.isFinite(Number(max))) {
    return { code: 'invalid', detail: `${keyword} does not hold two numbers` }
  }
  return Number(min) === 0 && Number(max) === 1 ? null : { code: 'range', keyword, min, max }
}

function checkSizeLine(trimmed: string): LookImportFailure | null {
  const size = LUT_3D_SIZE_LINE.exec(trimmed)
  if (size === null) return null
  const declared = readDeclaredSize(size[1] as string)
  return declared !== null && declared > CUBE_MAX_SIZE
    ? { code: 'too-large', size: declared }
    : null
}

function checkHeader(text: string): LookImportFailure | null {
  for (const line of text.split('\n')) {
    const trimmed = line.trim()
    if (trimmed.length === 0 || trimmed.startsWith('#')) continue
    const failure = checkRangeLine(trimmed) ?? checkSizeLine(trimmed)
    if (failure !== null) return failure
  }
  return null
}

export function parseLookText(
  text: string,
  entryOrder: CubeEntryOrder = 'red-fastest',
): LookImportResult {
  const headerFailure = checkHeader(text)
  if (headerFailure !== null) return { ok: false, failure: headerFailure }

  let parsed: ParsedCube
  try {
    parsed = parseCube(text, { entryOrder })
  } catch (error) {
    return { ok: false, failure: { code: 'invalid', detail: (error as Error).message } }
  }

  const table = parsed.lut3d
  if (table === null) return { ok: false, failure: { code: 'no-grid' } }

  return {
    ok: true,
    look: {
      parsed,
      size: table.size,
      hasShaper: parsed.shaper !== null,
      title: parsed.title,
    },
  }
}

export function lookDisplayName(fileName: string, title: string | null): string {
  const trimmedTitle = title?.trim() ?? ''
  if (trimmedTitle.length > 0) return trimmedTitle
  const trimmedName = fileName.trim()
  const withoutExtension = trimmedName.replace(/\.cube$/i, '')
  return withoutExtension.length > 0 ? withoutExtension : fileName
}
