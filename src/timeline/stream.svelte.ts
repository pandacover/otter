import { untrack } from 'svelte'
import type { Message } from '../session'

type Fits = (line: string) => boolean
const tailLimit = 384
const graphemes = new Intl.Segmenter()

// Measure the active row once. Incoming deltas must not force a DOM layout or
// insert hidden text into the transcript just to discover a wrapping point.
function lineMeasure(row?: HTMLElement): Fits {
  const width = row?.clientWidth
  if (!row || !width) return line => line.length <= 100
  const style = getComputedStyle(row)
  const ctx = typeof OffscreenCanvas !== 'undefined' && new OffscreenCanvas(1, 1).getContext('2d')
  if (!ctx) {
    const columns = Math.max(16, Math.round(2 * width / (parseFloat(style.fontSize) || 15)))
    return line => line.length <= columns
  }
  ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
  if (style.letterSpacing !== 'normal') ctx.letterSpacing = style.letterSpacing
  return line => ctx.measureText(line).width <= width
}

// A paragraph can span many visual lines without a newline. Release complete
// rows at word boundaries without inserting newlines into the Markdown source.
export function lineEnd(text: string, published: number, fits: Fits) {
  let start = Math.max(published, text.lastIndexOf('\n') + 1)
  // Returning to an active thread may hydrate megabytes at once. Only the
  // last few rows can be partial, so bound the number of width measurements.
  if (text.length - start > 2 * tailLimit) {
    const target = text.length - tailLimit
    const space = text.lastIndexOf(' ', target)
    start = space > target - tailLimit ? space + 1 : (graphemes.segment(text).containing(target)?.index ?? start)
  }
  while (start < text.length) {
    const tail = text.slice(start, start + tailLimit)
    if (tail.length < 16 || fits(tail)) break
    let low = 0
    let high = tail.length
    while (high - low > 1) {
      const mid = (low + high) >>> 1
      if (fits(tail.slice(0, mid))) low = mid
      else high = mid
    }
    const prefix = tail.slice(0, low)
    let count = Math.max(prefix.lastIndexOf(' '), prefix.lastIndexOf('\t')) + 1
    if (!count) {
      // Languages without spaces and long identifiers can wrap anywhere.
      // Never reveal half of a grapheme or a partial emoji sequence.
      count = graphemes.segment(tail).containing(low)?.index ?? 0
    }
    if (!count) break
    start += count
  }
  return start
}

export function streamedText(getMessage: () => Message, row: () => HTMLElement | undefined = () => undefined) {
  let published = $state('')
  let fits: Fits | undefined
  const streaming = $derived.by(() => {
    const { role, status } = getMessage()
    return (role === 'assistant' || role === 'plan') && (status === 'running' || status === 'inProgress')
  })
  $effect.pre(() => {
    if (!streaming) {
      fits = undefined
      published = ''
      return
    }
    const { text } = getMessage()
    const previous = untrack(() => published)
    const start = text.startsWith(previous) ? previous.length : 0
    const end = lineEnd(text, start, line => (fits ??= lineMeasure(row()))(line))
    published = text.slice(0, end)
    // Approval and steering waits can pause indefinitely at a sentence end
    // without finishing the item. Never leave those messages hidden.
    if (end < text.length && /[.!?…。！？][)"'’”]*\s*$/u.test(text)) {
      const timer = setTimeout(() => { published = text }, 350)
      return () => clearTimeout(timer)
    }
  })
  // Item completion, interruption and recovery supply authoritative text.
  const visible = $derived(streaming ? published : getMessage().text)
  return () => visible
}
