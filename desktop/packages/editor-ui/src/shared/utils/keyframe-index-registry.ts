const registry = new Map<string, number[]>()

export function registerKeyframeIndex(srcUrl: string, timestamps: number[]): void {
  registry.set(srcUrl, timestamps)
}

