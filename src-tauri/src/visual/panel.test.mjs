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
          return "export async function call(_,action,payload){window.latest=payload;if(action==='open')window.send({id:payload.id,kind:'ready'});}export async function on(_,cb){window.send=cb;return ()=>{}}"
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
  await btn('Phone').click()
  assert.equal(await page.getByLabel('Viewport width').inputValue(), '390')
  await btn('Laptop').click()

  await page.getByLabel('Website address').fill('http://localhost:3000')
  await btn('Open').click()
  await btn('Pick element').click()
  await page.evaluate(() =>
    window.send({
      id: window.latest.id,
      kind: 'selection',
      item: { selector: '#test', x: 0, y: 0, width: 50, height: 20, color: 'teal', font: '12px' },
    }),
  )
  await btn('Add to draft').click()
  assert.match(await page.evaluate(() => window.composed), /#test/)
  await btn('Close preview').click()
  await btn('Discard selection').click()
  await page.evaluate(() => (window.cancel = true))
  await btn('Screenshot').click()
  await btn('Screenshot').waitFor()
  await page.evaluate(() => (window.cancel = false))
  await btn('Screenshot').click()
  await btn('Discard').click()
  assert.equal(await page.evaluate(() => window.target.active), false)
  await btn('Screenshot').click()
  const canvas = page.locator('canvas')
  await canvas.waitFor()
  const box = await canvas.boundingBox()
  await page.mouse.move(box.x + 14, box.y + 18)
  await page.mouse.down()
  await page.mouse.move(box.x + 50, box.y + 60, { steps: 5 })
  await page.mouse.up()
  assert.equal(await btn('Undo stroke').isEnabled(), true)
  await page.evaluate(() => (window.rejectAttach = true))
  await btn('Attach image').click()
  await page.getByText('Draft full').waitFor()
  await page.evaluate(() => (window.rejectAttach = false))
  await btn('Attach image').click()
  await btn('Record').waitFor()
  assert.match(await page.evaluate(() => window.image.slice(0, 26)), /^data:image\/png;base64,iVBO/)
  assert.equal(await page.evaluate(() => window.target.active), false)
  const pixels = await page.evaluate(async () => {
    const img = new Image()
    img.src = window.image
    await img.decode()
    const c = document.createElement('canvas')
    c.width = img.width
    c.height = img.height
    const ctx = c.getContext('2d')
    ctx.drawImage(img, 0, 0)
    return ctx.getImageData(0, 0, c.width, c.height).data.some((v, i) => i % 4 === 0 && v === 255)
  })
  assert.equal(pixels, true)
  await btn('Record').click()
  await btn('Stop and review').waitFor()
  await page.waitForTimeout(1350)
  await btn('Stop and review').click()
  await page.waitForFunction(() => document.querySelector('video')?.readyState >= 2)
  assert.equal(await page.evaluate(() => window.target.active), false)
  await btn('Keep frame').click()
  await page.locator('video').evaluate((v) => v.play())
  await page.waitForTimeout(300)
  await btn('Keep frame').click()
  await page.evaluate(() => (document.documentElement.dataset.theme = 'dark'))
  await page.locator('.visuals').evaluate((el) => (el.scrollTop = el.scrollHeight))

  await btn('Attach 2 frames').click()
  await btn('Record').waitFor()
  assert.equal(await page.evaluate(() => window.image.startsWith('data:image/png;base64,iVBOR')), true)
  await btn('Record').click()
  await btn('Discard').click()
  assert.equal(await page.evaluate(() => window.target.active), false)
  assert.equal(await page.locator('.visuals').evaluate((el) => el.scrollWidth === el.clientWidth), true)
  assert.deepEqual(errors, [])
  console.log('PASS: viewport, selection, cancellation, annotation pixels, recorder, 2 frames, teardown')
} finally {
  await browser.close()
  rmSync(dir, { recursive: true, force: true })
}
