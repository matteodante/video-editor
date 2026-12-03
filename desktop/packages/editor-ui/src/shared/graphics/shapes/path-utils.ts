export function scalePath(path: string, scaleX: number, scaleY: number = scaleX): string {
  const commands = path.match(/[MLHVCSQTAZ][^MLHVCSQTAZ]*/gi) || []
  const result: string[] = []

  for (const cmd of commands) {
    const type = cmd[0]!
    const typeUpper = type.toUpperCase()
    const args = cmd
      .slice(1)
      .trim()
      .split(/[\s,]+/)
      .map(Number)
      .filter((n) => !isNaN(n))

    switch (typeUpper) {
      case 'M':
      case 'L':
      case 'T': {
        const scaled: number[] = []
        for (let i = 0; i < args.length; i += 2) {
          scaled.push(args[i]! * scaleX, args[i + 1]! * scaleY)
        }
        result.push(`${type} ${scaled.join(' ')}`)
        break
      }
      case 'H': {
        result.push(`${type} ${args.map((x) => x * scaleX).join(' ')}`)
        break
      }
      case 'V': {
        result.push(`${type} ${args.map((y) => y * scaleY).join(' ')}`)
        break
      }
      case 'C': {
        const scaled: number[] = []
        for (let i = 0; i < args.length; i += 6) {
          scaled.push(
            args[i]! * scaleX,
            args[i + 1]! * scaleY,
            args[i + 2]! * scaleX,
            args[i + 3]! * scaleY,
            args[i + 4]! * scaleX,
            args[i + 5]! * scaleY,
          )
        }
        result.push(`${type} ${scaled.join(' ')}`)
        break
      }
      case 'S': {
        const scaled: number[] = []
        for (let i = 0; i < args.length; i += 4) {
          scaled.push(
            args[i]! * scaleX,
            args[i + 1]! * scaleY,
            args[i + 2]! * scaleX,
            args[i + 3]! * scaleY,
          )
        }
        result.push(`${type} ${scaled.join(' ')}`)
        break
      }
      case 'Q': {
        const scaled: number[] = []
        for (let i = 0; i < args.length; i += 4) {
          scaled.push(
            args[i]! * scaleX,
            args[i + 1]! * scaleY,
            args[i + 2]! * scaleX,
            args[i + 3]! * scaleY,
          )
        }
        result.push(`${type} ${scaled.join(' ')}`)
        break
      }
      case 'A': {
        const scaled: number[] = []
        for (let i = 0; i < args.length; i += 7) {
          scaled.push(
            args[i]! * scaleX,
            args[i + 1]! * scaleY,
            args[i + 2]!,
            args[i + 3]!,
            args[i + 4]!,
            args[i + 5]! * scaleX,
            args[i + 6]! * scaleY,
          )
        }
        result.push(`${type} ${scaled.join(' ')}`)
        break
      }
      case 'Z': {
        result.push(type)
        break
      }
      default: {
        result.push(cmd)
      }
    }
  }

  return result.join(' ')
}

export function translatePath(path: string, dx: number, dy: number): string {
  const commands = path.match(/[MLHVCSQTAZ][^MLHVCSQTAZ]*/gi) || []
  const result: string[] = []

  for (const cmd of commands) {
    const type = cmd[0]!
    const isRelative = type === type.toLowerCase()
    const typeUpper = type.toUpperCase()
    const args = cmd
      .slice(1)
      .trim()
      .split(/[\s,]+/)
      .map(Number)
      .filter((n) => !isNaN(n))

    if (isRelative && typeUpper !== 'M') {
      result.push(cmd)
      continue
    }

    switch (typeUpper) {
      case 'M':
      case 'L':
      case 'T': {
        const translated: number[] = []
        for (let i = 0; i < args.length; i += 2) {
          translated.push(args[i]! + dx, args[i + 1]! + dy)
        }
        result.push(`${type} ${translated.join(' ')}`)
        break
      }
      case 'H': {
        result.push(`${type} ${args.map((x) => x + dx).join(' ')}`)
        break
      }
      case 'V': {
        result.push(`${type} ${args.map((y) => y + dy).join(' ')}`)
        break
      }
      case 'C': {
        const translated: number[] = []
        for (let i = 0; i < args.length; i += 6) {
          translated.push(
            args[i]! + dx,
            args[i + 1]! + dy,
            args[i + 2]! + dx,
            args[i + 3]! + dy,
            args[i + 4]! + dx,
            args[i + 5]! + dy,
          )
        }
        result.push(`${type} ${translated.join(' ')}`)
        break
      }
      case 'S': {
        const translated: number[] = []
        for (let i = 0; i < args.length; i += 4) {
          translated.push(args[i]! + dx, args[i + 1]! + dy, args[i + 2]! + dx, args[i + 3]! + dy)
        }
        result.push(`${type} ${translated.join(' ')}`)
        break
      }
      case 'Q': {
        const translated: number[] = []
        for (let i = 0; i < args.length; i += 4) {
          translated.push(args[i]! + dx, args[i + 1]! + dy, args[i + 2]! + dx, args[i + 3]! + dy)
        }
        result.push(`${type} ${translated.join(' ')}`)
        break
      }
      case 'A': {
        const translated: number[] = []
        for (let i = 0; i < args.length; i += 7) {
          translated.push(
            args[i]!,
            args[i + 1]!,
            args[i + 2]!,
            args[i + 3]!,
            args[i + 4]!,
            args[i + 5]! + dx,
            args[i + 6]! + dy,
          )
        }
        result.push(`${type} ${translated.join(' ')}`)
        break
      }
      case 'Z': {
        result.push(type)
        break
      }
      default: {
        result.push(cmd)
      }
    }
  }

  return result.join(' ')
}
