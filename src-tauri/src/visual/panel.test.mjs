// Run from the repository root with node src-tauri/src/visual/panel.test.mjs.
// Compile a file fixture, without a server, Tauri process, display picker or actual screen capture.

import { build } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { chromium } from '@playwright/test'
import { pathToFileURL } from 'node:url'
import { writeFileSync, readFileSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import assert from 'node:assert/strict'
const dir = mkdtempSync(join(tmpdir(), 'zero-visual-test-'))
const js = await build({
  configFile: false,
  plugins: [
    {
      name: 'synthetic',
      enforce: 'pre',
      resolveId(id) {
        if (id === 'fixture' || id === './bridge') return '\0' + id
      },
      load(id) {
        if (id === '\0fixture')
          return "import {mount} from 'svelte';import Panel from '/src/VisualPanel.svelte';mount(Panel,{target:document.getElementById('app'),props:{threadId:'A',attach:async p=>{if(window.rejectAttach)throw Error('Draft full');window.image=p},notify:()=>{},compose:s=>window.composed=s}})"
        if (id === '\0./bridge')
          return "export async function call(_,action,payload){if(action==='attach'){window.capture=payload;return {path:payload.videoName||'image.png'}}if(action==='place')window.bounds=payload;window.latest=payload;if(action==='open')window.send({id:payload.id,kind:'ready'});}export async function on(_,cb){window.send=cb;return ()=>{}}"
      },
    },
    svelte(),
  ],
  build: {
    cssCodeSplit: false,
    target: 'es2022',
    write: false,
    rollupOptions: { input: 'fixture', output: { format: 'iife' } },
  },
})
const entries = js.output
const code = entries.find((e) => e.type === 'chunk').code
const css = entries.find((e) => e.fileName.endsWith('.css'))?.source || ''
const file = join(dir, 'panel.html')
writeFileSync(
  file,
  '<!doctype html><meta charset="utf-8"><style>' +
    readFileSync('src/zero.css', 'utf-8') +
    '\n' +
    css +
    '</style><div id=app></div><script>' +
    code +
    '</script>',
)
const browser = await chromium.launch({
  headless: true,
  executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
})
try {
  const page = await browser.newPage({ viewport: { width: 340, height: 800 } })
  page.setDefaultTimeout(6500)
  const errors = []
  page.on('pageerror', (err) => errors.push(String(err)))
  page.on('console', (m) => {
    if (m.type() === 'error') console.log(m.text())
  })
  await page.addInitScript(() => {
    const board = document.createElement('canvas')
    board.width = 600
    board.height = 340
    const ctx = board.getContext('2d')
    let t = 0
    setInterval(() => {
      ctx.fillStyle = '#243933'
      ctx.fillRect(0, 0, 600, 340)
      ctx.fillStyle = '#75f8bf'
      ctx.fillRect((t++ * 3) % 400, 90, 200, 140)
    }, 30)
    Object.defineProperty(navigator, 'mediaDevices', {
      value: {
        getDisplayMedia: async () => {
          if (window.cancel) throw new DOMException('Denied', 'NotAllowedError')
          return (window.target = board.captureStream(20))
        },
      },
    })
  })
  await page.goto(pathToFileURL(file).href)
  const btn = (name) => page.getByRole('button', { name, exact: true })
  await page.getByLabel('Preview menu').click()
  await page.getByText('Show device toolbar').click()
  await page.getByLabel('Browser device preset').selectOption('iphone-12-pro')
  assert.equal(await page.getByLabel('Viewport width').inputValue(), '390')
  await btn('Close device toolbar').click()
  const address = page.getByLabel('Search or enter URL')
  await address.fill('http://localhost:3000')
  await address.press('Enter')
  await page.waitForFunction(()=>window.bounds?.width>200 && window.bounds?.height>100)
  await btn('Annotate preview').click()
  await page.evaluate(() =>
    window.send({
      id: window.latest.id,
      kind: 'selection',
      item: { selector: '#test', x: 0, y: 0, width: 50, height: 20, color: 'teal', font: '12px' },
    }),
  )
  await btn('Add to chat').click()
  assert.match(await page.evaluate(() => window.composed), /#test/)
  await page.evaluate(() => (window.cancel = true))
  await btn('Capture screenshot').click()
  await page.evaluate(() => (window.cancel = false))
  await btn('Capture screenshot').click()
  await btn('Dismiss').click()
  assert.equal(await page.evaluate(() => window.target.active), false)
  await btn('Capture screenshot').click()
  await btn('Draw on image').click()
  const canvas = page.locator('canvas')
  await canvas.waitFor()
  const box = await canvas.boundingBox()
  await page.mouse.move(box.x + 14, box.y + 18)
  await page.mouse.down()
  await page.mouse.move(box.x + 50, box.y + 60, { steps: 5 })
  await page.mouse.up()
  assert.equal(await btn('Undo').isEnabled(), true)
  await btn('Done').click()
  await page.evaluate(() => (window.rejectAttach = true))
  await btn('Attach to chat').click()
  await page.getByText('Draft full').waitFor()
  await page.evaluate(() => (window.rejectAttach = false))
  await btn('Attach to chat').click()
  await page.waitForFunction(() => window.image==='image.png')
  assert.match(await page.evaluate(()=>window.capture.data), /^data:image\/png;base64,iVBO/)
  await btn('Capture screenshot').click({modifiers:['Shift']})
  await btn('Stop recording').waitFor()
  await page.waitForTimeout(700)
  await btn('Stop recording').click()
  await btn('Attach to chat').click()
  await page.waitForFunction(() => window.image.endsWith('.webm'))
  assert.match(await page.evaluate(()=>window.capture.data), /^data:video\/webm/)
  assert.equal(await page.evaluate(()=>window.capture.videoName===window.image),true)
  assert.equal(await page.evaluate(() => window.target.active), false)
  assert.equal(await page.locator('.visuals').evaluate((el) => el.scrollWidth === el.clientWidth), true)
  assert.deepEqual(errors, [])
  console.log('PASS: viewport, selection, cancellation, annotation, recorder, WebM attachment, teardown')
} finally {
  await browser.close()
  rmSync(dir, { recursive: true, force: true })
}
