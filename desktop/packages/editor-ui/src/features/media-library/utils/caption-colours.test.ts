import { describe, expect, it } from 'vitest'
import { CAPTION_STYLE_PRESETS } from '@/shared/typography/caption-style-presets'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import { buildCaptionTextItems, buildSubtitleSegmentForClip, getCaptionStyleTemplateFromPreset } from './caption-items'

// The colours the engine's project reader (`crates/editor-core/src/project/io.rs`) takes: a fill or a stroke as
// #rrggbb; a box or a shadow also as #rrggbbaa, rgb() or rgba(). Any other form makes it refuse the whole edit.
const OPAQUE = /^#[0-9a-f]{6}$/i
const CHANNEL = String.raw`\s*\d+(?:\.\d+)?\s*`
const WITH_ALPHA = new RegExp(
  String.raw`^(?:#[0-9a-f]{6}(?:[0-9a-f]{2})?|rgba?\(${CHANNEL},${CHANNEL},${CHANNEL}(?:,\s*(?:0|1|0?\.\d+)\s*)?\))$`,
  'i',
)

interface Coloured {
  color?: string
  backgroundColor?: string
  stroke?: { color: string }
  textShadow?: { color: string }
}

function expectEngineColours(item: Coloured, name: string) {
  expect(item.color, `${name} fill`).toMatch(OPAQUE)
  if (item.stroke) expect(item.stroke.color, `${name} stroke`).toMatch(OPAQUE)
  if (item.backgroundColor !== undefined) expect(item.backgroundColor, `${name} box`).toMatch(WITH_ALPHA)
  if (item.textShadow) expect(item.textShadow.color, `${name} shadow`).toMatch(WITH_ALPHA)
}

const clip = makeTimelineVideoItem({ id: 'v', durationInFrames: 90, sourceEnd: 90 })
const cues = [{ id: 'c0', startSeconds: 0, endSeconds: 2, text: 'Hello there' }]
const templates = [
  { name: 'the default style', template: undefined },
  ...CAPTION_STYLE_PRESETS.map((preset) => ({
    name: preset.id,
    template: getCaptionStyleTemplateFromPreset(preset.id, 1920, 1080),
  })),
]

describe('caption colours', () => {
  it.each(templates)('$name gives subtitle segments colours the engine reads', ({ name, template }) => {
    for (const source of [
      { type: 'transcript' as const, mediaId: 'media-1', clipId: 'v' },
      { type: 'subtitle-import' as const, fileName: 'talk.srt' },
    ]) {
      const segment = buildSubtitleSegmentForClip({
        clip,
        cues,
        timelineFps: 30,
        canvasWidth: 1920,
        canvasHeight: 1080,
        trackId: 'captions',
        source: source as Parameters<typeof buildSubtitleSegmentForClip>[0]['source'],
        styleTemplate: template,
      })
      expect(segment).not.toBeNull()
      expectEngineColours(segment!, `${name} (${source.type})`)
    }
  })

  it.each(templates)('$name gives caption text items colours the engine reads', ({ name, template }) => {
    const items = buildCaptionTextItems({
      mediaId: 'media-1',
      trackId: 'captions',
      segments: [{ text: 'Hello there', start: 0, end: 2 }],
      clip,
      timelineFps: 30,
      canvasWidth: 1920,
      canvasHeight: 1080,
      styleTemplate: template,
    } as unknown as Parameters<typeof buildCaptionTextItems>[0])
    expect(items.length).toBeGreaterThan(0)
    for (const item of items) expectEngineColours(item, name)
  })
})
