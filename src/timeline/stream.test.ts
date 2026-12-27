// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, render } from '@testing-library/svelte'
import { tick } from 'svelte'
import type { Message } from '../session'
import Item from './Item.svelte'
import { lineEnd } from './stream.svelte'

function message(text: string, status = 'running', role: Message['role'] = 'assistant'): Message {
  return { id: 'item', threadId: 'local', seq: 4, role, text, status }
}

function show(item: Message) {
  return render(Item, { props: {
    message: item, highlighted: false, file: vi.fn(), pause: vi.fn(), preview: vi.fn(), copy: vi.fn()
  } })
}

afterEach(() => {
  cleanup()
  vi.useRealTimers()
})

it('publishes lines instead of individual deltas and flushes the final Markdown immediately', async () => {
  const view = show(message('A'))
  expect(view.container.querySelector('.markdown')?.textContent).toBe('')
  await view.rerender({ message: message('A **bold** line\r\nNext') })
  const bold = view.getByText('bold')
  expect(bold.tagName).toBe('STRONG')
  for (const suffix of [' word', ' word here', ' word here too']) {
    await view.rerender({ message: message('A **bold** line\r\nNext' + suffix) })
    expect(view.getByText('bold')).toBe(bold)
    expect(view.container.textContent).not.toContain('Next')
  }
  await view.rerender({ message: message('A **bold** line\r\n\r\nNext *paragraph*', 'completed') })
  expect(view.getByText('paragraph').tagName).toBe('EM')
})

it('keeps unterminated text through an interruption or replacement', async () => {
  const view = show(message('One\nTwo\nunfinished', 'inProgress', 'plan'))
  expect(view.container.querySelector('.plain')?.textContent).toBe('One\nTwo\n')
  await view.rerender({ message: message('Replacement\npart', 'running', 'plan') })
  expect(view.container.querySelector('.plain')?.textContent).toBe('Replacement\n')
  await view.rerender({ message: message('Replacement\npart', 'incomplete', 'plan') })
  expect(view.container.querySelector('.plain')?.textContent).toBe('Replacement\npart')
})

it('reveals a parked approval sentence and cancels stale timers on new deltas', async () => {
  vi.useFakeTimers()
  const view = show(message('Approval requested.'))
  await vi.advanceTimersByTimeAsync(250)
  await view.rerender({ message: message('Approval requested. Please') })
  await vi.advanceTimersByTimeAsync(800)
  expect(view.container.textContent).not.toContain('Approval')
  await view.rerender({ message: message('Approval requested. Please confirm.') })
  await vi.advanceTimersByTimeAsync(400)
  await tick()
  expect(view.getByText('Approval requested. Please confirm.')).toBeTruthy()
  await view.rerender({ message: message('Approval requested. Please confirm. One') })
  expect(view.getByText('Approval requested. Please confirm.')).toBeTruthy()
})

it('advances flowing prose in whole wrapped lines without splitting a grapheme', () => {
  const fits = (text: string) => text.length <= 18
  const line = 'An entire row of '
  const text = line + 'words for another line'
  expect(text.slice(0, lineEnd(text, 0, fits))).toBe(line + 'words for another ')
  expect(lineEnd(line + 'wo', 0, fits)).toBe(line.length)
  const joined = '例'.repeat(16) + '👩‍💻'.repeat(3)
  expect(lineEnd(joined, 0, fits)).toBe(16)
})

it('keeps earlier paragraphs mounted and makes newly streamed local links actionable', async () => {
  const view = show(message('First paragraph\n\nSecond'))
  const paragraph = view.getByText('First paragraph')
  await view.rerender({ message: message('First paragraph\n\nSecond [file](./src/example.ts)\n') })
  expect(view.getByText('First paragraph')).toBe(paragraph)
  expect(view.getByText('file').getAttribute('aria-haspopup')).toBe('menu')
  await view.rerender({ message: message('First paragraph\n\nSecond [file](./src/example.ts)\n\nLast', 'completed') })
  expect(view.getByText('First paragraph')).toBe(paragraph)
})

it('bounds measurement work when returning to a long unbroken response', () => {
  const fits = vi.fn((text: string) => text.length <= 95)
  const text = 'x'.repeat(150_000)
  const end = lineEnd(text, 0, fits)
  expect(text.length - end).toBeLessThanOrEqual(95)
  expect(fits.mock.calls.length).toBeLessThan(60)
})

it('only exposes snippet copy for final, finished messages', async () => {
  const code = '~~~ts\nconst n = 1\n~~~\n'
  const view = show(message(code))
  expect(view.queryByRole('button', { name:'Copy code' })).toBeNull()
  await view.rerender({ message: message(code, 'completed') })
  expect(view.queryByRole('button', { name:'Copy code' })).toBeNull()
  await view.rerender({ final: true })
  expect(view.getByRole('button', { name:'Copy code' })).toBeTruthy()
})
