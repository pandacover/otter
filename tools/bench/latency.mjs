// Instrument the packaged WebView2 only in disposable, synthetic mode C.
// Separate from memory measurements because the debug connection has a cost.
import { chromium } from '@playwright/test'
import { execFileSync, spawn } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as delay } from 'node:timers/promises'
import { parseArgs } from 'node:util'
import { fileURLToPath } from 'node:url'

const { values: options } = parseArgs({
  options: {
    exe: { type: 'string', default: 'target/release/zero.exe' },
    samples: { type: 'string', default: '100' },
    'scroll-seconds': { type: 'string', default: '30' },
    hz: { type: 'string', default: '120' },
    cycles: { type: 'boolean' },
    settle: { type: 'string', default: '60' },
    window: { type: 'string', default: '120' },
    'fail-on-miss': { type: 'boolean' },
    'self-test': { type: 'boolean' }
  }
})
const count = Number(options.samples)
const seconds = Number(options['scroll-seconds'])
const hz = Number(options.hz)
const settle = Number(options.settle)
const sampleWindow = Number(options.window)
if (![settle,sampleWindow].every(value => Number.isInteger(value) && value >= 1 && value <= 600)) {
  throw Error('--settle and --window must be integers between 1 and 600')
}
if (options.cycles && options['self-test']) throw Error('--cycles requires the packaged app')
if (!Number.isInteger(count) || count < 2 || count > 500 || !Number.isInteger(seconds) ||
    seconds < 1 || seconds > 60 || !Number.isInteger(hz) || hz < 30 || hz > 500) {
  throw Error('Use --samples 2..500, --scroll-seconds 1..60 and --hz 30..500')
}
const directory = await mkdtemp(join(tmpdir(), 'zero-latency-'))
const work = join(directory, 'trial')
const profile = join(directory, 'wv2')
await mkdir(work)
console.log('Evidence directory:', directory)

async function endpoint(child) {
  // --remote-debugging-port=0 lets Chromium choose a free port. Read only
  // this launch's private endpoint, never attach to a user's running browser.
  const deadline = Date.now() + 60_000
  while (Date.now() < deadline) {
    if (child.exitCode !== null) throw Error('Zero quit before UI readiness')
    for (const base of [join(profile, 'EBWebView'), profile]) {
      try {
        await access(join(work, 'ready'))
        const lines = (await readFile(join(base, 'DevToolsActivePort'), 'utf8')).split(/\r?\n/)
        if (/^\d+$/.test(lines[0]) && /^\/devtools\/browser\/[\w-]+$/.test(lines[1])) {
          return 'ws://127.0.0.1:' + lines[0] + lines[1]
        }
      } catch (error) {
        if (error.code !== 'ENOENT') throw error
      }
    }
    await delay(50)
  }
  throw Error('Missing mode C ready marker or isolated WebView2 debug endpoint')
}

async function connect(child) {
  const connection = await chromium.connectOverCDP(await endpoint(child), { timeout: 5000 })
  const page = connection.contexts().flatMap(c => c.pages()).find(p => /^https?:\/\/tauri\.localhost\//.test(p.url()))
  if (!page) throw Error('Release workspace not found in isolated WebView2 profile')
  return { connection, page }
}

// Keep lifecycle measurements separate from the release memory gate. This
// diagnostic run has Playwright attached for both settled sampling windows.
async function settled(child, name) {
  const output = join(directory, name)
  await mkdir(output)
  await delay(settle * 1000)
  const script = fileURLToPath(new URL('./Measure-Interval.ps1', import.meta.url))
  const raw = execFileSync('powershell.exe', [
    '-NoProfile', '-File', script, '-RootId', String(child.pid), '-WebViewProfile', profile,
    '-Directory', output, '-Seconds', String(sampleWindow)
  ])
  return JSON.parse(raw.toString())
}

async function transition(request, response) {
  const start = performance.now()
  await writeFile(join(work, request), '')
  while (performance.now() - start < 30000) {
    try {
      await access(join(work, response))
      return performance.now() - start
    } catch (error) {
      if (error.code !== 'ENOENT') throw error
    }
    await delay(10)
  }
  throw Error('Timeout awaiting ' + response)
}

// Run in the renderer, with no Playwright transport overhead between the
// event and observation. Two animation frames allow a paint after DOM commit.
async function timing({ id, query }) {
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve))
  const target = id
    ? document.querySelector('[data-testid="thread-row"][data-thread-id="' + id + '"]')
    : document.querySelector('[data-testid="search-input"]')
  if (!target) throw Error('Missing interaction target')
  const completed = (painted = false) => {
    if (!id) {
      const list = document.querySelector('[data-testid="search-results"]')
      if (list?.dataset.query !== query) return false
      if (list.querySelector('.z-danger')) return false
      return query.startsWith('znotpresent') ? !list.querySelector('button') : !!list.querySelector('button')
    }
    const messages = document.querySelectorAll('[data-testid="message"][data-thread-id="' + id + '"]')
    const last = messages[messages.length - 1]
    if (!last) return false
    if (id === 'fixture-thread-0' && last.dataset.seq !== '10000') return false
    if (!painted) return true
    const rect = last.getBoundingClientRect()
    return rect.top < innerHeight && rect.bottom > 0
  }
  if (completed()) throw Error('Stale target was already on screen')
  let observer
  let timeout
  const updated = new Promise((resolve, reject) => {
    observer = new MutationObserver(() => { if (completed()) resolve() })
    observer.observe(document.body, { attributes: true, childList: true, subtree: true })
    timeout = setTimeout(() => reject(Error('No matching result after 5 s')), 5000)
  })
  try {
    const t = performance.now()
    if (id) target.click()
    else {
      target.value = query
      target.dispatchEvent(new InputEvent('input', { bubbles: true, data: query, inputType: 'insertText' }))
    }
    await updated
    await frame()
    await frame()
    if (!completed(true)) throw Error('Incorrect rendered state after update')
    return performance.now() - t
  } finally {
    observer.disconnect()
    clearTimeout(timeout)
  }
}

async function scroll(ms) {
  let panel = document.querySelector('[data-testid="message"]')?.parentElement
  while (panel && (panel.scrollHeight <= panel.clientHeight ||
      !['scroll', 'auto'].includes(getComputedStyle(panel).overflowY))) panel = panel.parentElement
  if (!panel) throw Error('No scrollable timeline')
  const frameTimes = []
  const streamingItem = document.querySelector('[data-seq="10001"]')
  let updates = 0
  const listener = new MutationObserver(() => updates++)
  if (streamingItem) listener.observe(streamingItem, { characterData: true, childList: true, subtree: true })
  const start = await new Promise(resolve => requestAnimationFrame(resolve))
  let previous = start
  while (previous - start < ms) {
    const now = await new Promise(resolve => requestAnimationFrame(resolve))
    frameTimes.push(now - previous)
    previous = now
    const bottom = panel.scrollHeight - panel.clientHeight
    panel.scrollTop = bottom - Math.min(bottom, 1200) * (1 - Math.cos((now - start) / 600)) / 2
  }
  panel.scrollTop = panel.scrollHeight
  listener.disconnect()
  return { frameTimes, updates }
}

function p95(values) {
  return [...values].sort((a,b) => a - b)[Math.ceil(values.length * 0.95) - 1]
}

async function measure(page) {
  await page.bringToFront()
  await page.getByTestId('message').first().waitFor({ state: 'attached', timeout: 10000 })
  const first = 'fixture-thread-0'
  const other = await page.getByTestId('thread-row').evaluateAll((rows, first) =>
    rows.map(row => row.dataset.threadId).find(id => id?.startsWith('fixture-thread-') && id !== first), first)
  if (!other) throw Error('Mode C needs two fixture threads visible in the sidebar')
  const view = await page.evaluate(() => ({ width: innerWidth, height: innerHeight, scale: devicePixelRatio }))
  const switches = [], searches = []
  for (let i = 0; i < count; i++) {
    const id = i % 2 ? first : other
    switches.push({ id, ms: await page.evaluate(timing, { id }) })
  }
  await page.keyboard.press('Control+k')
  await page.getByTestId('search-input').waitFor({ state: 'visible', timeout: 5000 })
  const titles = ['Investigate startup latency', 'Review the command palette', 'Add tests for offline recovery', 'Refine keyboard navigation', 'Check release artifacts']
  for (let i = 0; i < count; i++) {
    const query = [
      titles[i % titles.length] + ' #' + (i + 1),
      'Trace ' + (10000 - i),
      'znotpresent' + i,
      'Trace ' + (i + 1)
    ][i % 4]
    searches.push({ query, ms: await page.evaluate(timing, { query }) })
  }
  await page.keyboard.press('Escape')
  await page.getByTestId('search-input').waitFor({ state: 'hidden', timeout: 5000 })
  if (!options['self-test']) {
    if (count % 2) await page.evaluate(timing, { id: first })
    await writeFile(join(work, 'stream'), String(seconds * 1000))
    await page.locator('[data-testid="message"][data-seq="10001"]').waitFor({ state: 'attached', timeout: 5000 })
  }
  const { frameTimes: frames, updates } = await page.evaluate(scroll, seconds * 1000)
  if (!options['self-test'] && !updates) throw Error('No streaming updates during scroll')
  const summary = {
    selfTest: !!options['self-test'], count, view, streamingMutations: updates,
    switchP95ms: p95(switches.map(s => s.ms)), searchP95ms: p95(searches.map(s => s.ms)),
    scrollSeconds: seconds, frameP95ms: p95(frames), targetHz: hz,
    estimatedMissedFrames: frames.reduce((n, t) => n + Math.max(0, Math.round(t * hz / 1000) - 1), 0),
    stallsOver50ms: frames.filter(t => t > 50).length
  }
  await writeFile(join(directory, 'latency.json'), JSON.stringify({ summary, switches, searches, frames }, null, 2))
  console.log(summary)
  if (options['fail-on-miss'] && (summary.switchP95ms >= 50 || summary.searchP95ms >= 50)) process.exitCode = 1
}

let browser, child
try {
  if (options['self-test']) {
    browser = await chromium.launch({ channel: 'msedge' })
    const page = await browser.newPage()
    await page.setContent(`
      <button data-testid="thread-row" data-thread-id="fixture-thread-0">A</button>
      <button data-testid="thread-row" data-thread-id="fixture-thread-1">B</button>
      <div style="height:60px;overflow:auto"><div data-testid="message" data-thread-id="fixture-thread-0" data-seq="10000" style="height:500px">Test</div></div>
      <input data-testid="search-input" hidden><div data-testid="search-results"></div>
      <script>
        const input = document.querySelector('input')
        onkeydown = e => { e.preventDefault(); input.hidden = e.key === 'Escape' }
        for (const b of document.querySelectorAll('button')) b.onclick = () => {
          document.querySelector('[data-testid=message]').dataset.threadId = b.dataset.threadId
        }
        input.oninput = () => {
          const list = document.querySelector('[data-testid=search-results]')
          list.replaceChildren()
          list.dataset.query = input.value
          if (!input.value.startsWith('znotpresent')) list.append(document.createElement('button'))
        }
      </script>`)
    await measure(page)
  } else {
    const exe = resolve(options.exe)
    await access(exe)
    child = spawn(exe, [], { cwd: work, stdio: 'ignore', env: {
      ...process.env, ZERO_BENCH: 'C', ZERO_BENCH_DIR: work, WEBVIEW2_USER_DATA_FOLDER: profile,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-address=127.0.0.1 --remote-debugging-port=0'
    }})
    await once(child, 'spawn')
    const { connection, page } = await connect(child)
    browser = connection
    const initial = options.cycles && await settled(child, 'before')
    await measure(page)
    if (options.cycles) {
      const transitions = []
      for (let i = 0; i < 10; i++) {
        const tray = await transition('tray', 'tray-ready')
        await browser.close()
        await delay(1000)
        const restore = await transition('restore', 'restored')
        const next = await connect(child)
        browser = next.connection
        await next.page.getByTestId('message').first().waitFor({ state: 'attached', timeout: 10000 })
        transitions.push({ tray, restore })
      }
      const final = await settled(child, 'after')
      const growthMB = final.medianMB - initial.medianMB
      await writeFile(join(directory, 'cycles.json'), JSON.stringify({ initial, final, growthMB, transitions }, null, 2))
      console.log({ growthMB })
      if (options['fail-on-miss'] && growthMB > 5) process.exitCode = 1
    }
  }
} finally {
  if (child?.pid && child.exitCode === null) {
    const ended = once(child, 'exit')
    await writeFile(join(work, 'quit'), '')
    await Promise.race([ended, delay(5000, undefined, { ref: false })])
    if (child.exitCode === null) child.kill()
  }
  await browser?.close()
}
