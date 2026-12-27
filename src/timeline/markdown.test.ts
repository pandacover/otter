// @vitest-environment jsdom
import { expect, it } from 'vitest'
import { renderBlocks } from './markdown'

it('keeps model HTML, media and links inert in the privileged view', () => {
  const blocks = renderBlocks('<script>alert(1)</script><svg onload="run()"></svg>\n\n' +
    '![tracking](https://example.invalid/x.png) [link](https://example.invalid) [bad](javascript:alert(1))')
  const host = document.createElement('div')
  host.innerHTML = blocks.map(block => block.kind === 'prose' ? block.parts.join('') : '').join('')
  expect(host.querySelector('a, img, iframe, svg, script, style, [src], [href], [onload]')).toBeNull()
  expect(host.querySelector('button')?.title).toBe('https://example.invalid')
  expect(host.textContent).toContain('<script>')
})

it('separates opt-in HTML previews from prose and sanitizes a partially streamed fence', () => {
  expect(renderBlocks('**Result**\n\n~~~html\n<script>native()</script>')).toEqual([
    { kind: 'prose', parts: ['<p><strong>Result</strong></p>'] },
    { kind: 'code', language: 'html', text: '<script>native()</script>' }
  ])
  expect(renderBlocks('~~~ts"onmouseover="run\nx\n~~~')[0]).toMatchObject({ kind: 'code', language: '' })
})

it('uses real token colors for supported grammars while preserving source text', async () => {
  const { highlight } = await import('./highlight')
  const code = 'let n = "<script>";'
  const lines = await highlight('rs', code)
  expect(lines?.[0].map(token => token.content).join('')).toBe(code)
  expect(lines?.[0][0].variants.dark.color).toBeTruthy()
  expect(await highlight('__proto__', code)).toBeUndefined()
  expect(await highlight('rs', 'x'.repeat(12001))).toBeUndefined()
})
