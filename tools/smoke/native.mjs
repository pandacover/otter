// Run the packaged app against a disposable Windows profile and a synthetic
// Codex executable. Never attach to a user's browser, CLI or existing app.
import { chromium, expect } from '@playwright/test'
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve, dirname } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { parseArgs } from 'node:util'

const { values } = parseArgs({ options: {
  exe: { type: 'string' }, studio: { type: 'boolean' }, 'self-test': { type: 'boolean' }, 'keep': { type: 'boolean' }
} })
assert.equal(process.platform, 'win32')
assert(process.versions.node && !process.versions.bun, 'Run with node.exe')
const exe = values.exe && resolve(values.exe)
if (!values['self-test']) {
  assert(exe, 'Pass --exe path/to/zero.exe built with --features smoke-test')
  assert((await readFile(exe)).includes('ZERO_SMOKE_DIR'), 'Refusing to launch a non-smoke binary')
}

const root = await mkdtemp(join(tmpdir(), 'Zero Smoke '))
const home = join(root, 'isolated')
const codex = join(home, 'codex.exe')
const system = process.env.SystemRoot
const env = {
  SystemRoot: system, WINDIR: system, TEMP: root, TMP: root,
  USERPROFILE: home, APPDATA: join(home, 'AppData', 'Roaming'), LOCALAPPDATA: join(home, 'AppData', 'Local'),
  CODEX_HOME: join(root, 'shared-codex'), ZERO_SMOKE_DIR: home,
  PATH: [home, join(system, 'System32')].join(';'),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-address=127.0.0.1 --remote-debugging-port=0'
}
for (const folder of [home, env.APPDATA, env.LOCALAPPDATA, env.CODEX_HOME]) await mkdir(folder, { recursive: true })
// The CLI lookup requires codex.exe. Run Node with the extensionless CJS
// entry point named app-server, exactly as the native bridge would invoke it.
await copyFile(process.execPath, codex)
await copyFile(new URL('./fixture.cjs', import.meta.url), join(home, 'app-server'))
await writeFile(join(home, 'notifications.off'), '')

function preflight() {
  const frames = [
    { method: 'initialize', id: 1 },
    { method: 'initialized' },
    { method: 'account/read', id: 2 },
    { method: 'model/list', id: 3 },
    { method: 'thread/start', id: 4, params: { cwd: home } },
    { method: 'turn/start', id: 5, params: { threadId: 'smoke-native-thread', collaborationMode: {mode:'plan'}, input: [{ text: 'Review fixtures' }, {type:'text', text:'Attached video (local file): C:\\attachments\\fixture\\clip.webm'}] } }
  ]
  const probe = spawnSync(codex, ['app-server', '--listen', 'stdio://'], {
    cwd: home, env, input: frames.map(f => JSON.stringify(f) + '\n').join(''),
    encoding: 'utf8', timeout: 60000, windowsHide: true
  })
  assert.equal(probe.status, 0, probe.stderr || String(probe.error))
  const results = probe.stdout.trim().split('\n').map(x => JSON.parse(x))
  assert.equal(results[1].result.account.email, 'fixture@example.invalid')
  assert.equal(results.at(-1).method, 'item/commandExecution/requestApproval')
  console.log('Verified isolated Codex fixture')
}

async function endpoint(profile, child) {
  const deadline = Date.now() + 60000
  while (Date.now() < deadline) {
    if (child.exitCode !== null) throw Error('Zero exited with code ' + child.exitCode)
    for (const folder of [join(profile, 'EBWebView'), profile]) {
      try {
        const [port, path] = (await readFile(join(folder, 'DevToolsActivePort'), 'utf8')).split(/\r?\n/)
        if (/^\d+$/.test(port) && /^\/devtools\/browser\/[\w-]+$/.test(path)) return 'ws://127.0.0.1:' + port + path
      } catch (e) { if (e.code !== 'ENOENT') throw e }
    }
    await delay(100)
  }
  throw Error('No isolated WebView2 endpoint')
}

const dispatch = (page, service, action, payload = {}) => page.evaluate(
  input => window.__TAURI_INTERNALS__.invoke('dispatch', input), { service, action, payload })

async function launch(label, test) {
  // Fresh renderer on every launch proves history survives outside web storage.
  const profile = join(root, 'wv2-' + label)
  await mkdir(profile)
  const child = spawn(exe, [], { cwd: root, env: { ...env, WEBVIEW2_USER_DATA_FOLDER: profile }, stdio: 'inherit' })
  await once(child, 'spawn')
  const exited = once(child, 'exit')
  let browser, page, isolated = false, failed = false
  const errors = []
  try {
    browser = await chromium.connectOverCDP(await endpoint(profile, child), { timeout: 10000 })
    const context = browser.contexts()[0]
    await expect.poll(() => {
      page = context.pages().find(p => /^https?:\/\/tauri\.localhost\//.test(p.url()))
      return !!page
    }, { timeout: 15000 }).toBe(true)
    page.setDefaultTimeout(12000)
    page.on('pageerror', e => errors.push(e.message))
    page.on('console', msg => { if (msg.type() === 'error') console.error(msg.text().slice(0, 250)) })
    await page.waitForFunction(() => !!window.__TAURI_INTERNALS__?.invoke)
    assert.equal((await dispatch(page, 'shell', 'ready')).smoke, true)
    isolated = true
    await page.getByRole('textbox', { name: 'Message Codex' }).waitFor()
    await test(page)
    assert.deepEqual(errors, [], 'Renderer errors: ' + JSON.stringify(errors))
  } catch (e) {
    failed = true
    if (isolated && !page.isClosed()) {
      await page.screenshot({ path: join(root, label + '-failure.png') }).catch(() => {})
      console.error((await page.locator('body').innerText().catch(() => '')).slice(-900))
      console.error(errors)
    }
    throw e
  } finally {
    if (isolated && !page.isClosed()) await dispatch(page, 'shell', 'close', { mode: 'quit' }).catch(() => {})
    await Promise.race([exited, delay(5000, null, { ref: false })])
    await browser?.close()
    if (child.exitCode === null) {
      child.kill()
      if (!failed) throw Error('Zero did not exit cleanly')
    }
    if (!failed) assert.equal(child.exitCode, 0)
  }
}

const send = async (page, text) => {
  const input = page.getByRole('textbox', { name: 'Message Codex' })
  await input.fill(text)
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
}
const state = async page => (await dispatch(page, 'session', 'snapshot')).threads[0]?.status
const message = (page, text) => page.getByTestId('message').filter({ hasText: text })
async function pick(page, name, option) {
  const settings = ['Permission scope','Task mode'].includes(name)
  if (settings) {
    await page.getByRole('button', { name: 'Model', exact: true }).click()
    if (name==='Permission scope') await page.getByRole('button', { name }).click()
  } else await page.getByRole('combobox', { name }).click()
  await page.getByRole('option', { name: option, exact: true }).click()
  if (settings) await page.keyboard.press('Escape')
}
const confirmAccount = async (page, theme) => {
  const sidebar = page.getByRole('button', { name: 'Show sidebar' })
  if (await sidebar.isVisible()) await sidebar.click()
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('button', { name: /^(Connect|Refresh)$/ }).click()
  await expect.poll(async () => (await dispatch(page, 'session', 'snapshot')).models[0]?.model, { timeout: 15000 }).toBe('zero-local')
  await page.getByRole('dialog').getByRole('tab', { name: 'Workspace' }).click()
  await pick(page, 'Appearance', theme === 'light' ? 'Light' : 'Dark')
  await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
  await page.getByRole('dialog').getByRole('button', { name: 'Close', exact: true }).click()
  const hide = page.getByRole('button', { name: 'Hide navigation' })
  if (await hide.isVisible()) await page.getByRole('button', { name: 'Hide sidebar' }).click()
}

async function pasteVideo(page) {
  // Two blue VP8 frames generated locally with FFmpeg. No desktop clipboard access.
  const webm = 'GkXfo59ChoEBQveBAULygQRC84EIQoKEd2VibUKHgQJChYECGFOAZwEAAAAAAAHbEU2bdLpNu4tTq4QVSalmU6yBoU27i1OrhBZUrmtTrIHGTbuMU6uEElTDZ1OsggETTbuMU6uEHFO7a1OsggHF7AEAAAAAAABZAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVSalmoCrXsYMPQkBNgIRMYXZmV0GETGF2ZkSJiEB/QAAAAAAAFlSua8iuAQAAAAAAAD/XgQFzxYgAAAAAAAAAAZyBACK1nIN1bmSIgQCGhVZfVlA4g4EBI+ODhA7msoDgkLCBELqBEJqBAlWwhFW5gQESVMNn0HNzzWPAi2PFiAAAAAAAAAABZ8iYRaOHRU5DT0RFUkSHi0xhdmMgbGlidnB4Z8ihRaOIRFVSQVRJT05Eh5MwMDowMDowMC41MDAwMDAwMDAAH0O2ddjngQCjvIEAAICwAgCdASoQABAAAEcIhYWIhYSIAgICdaoD+AIM/SgA/v9NEv/8WFfxYV/FhX/xYV/8/M7txfzmAKOVgQD6ALEBAAUQrAAYABhYL/QACAAAHFO7a5G7j7OBALeK94EB8YIBaPCBAw=='
  await page.getByRole('textbox',{name:'Message Codex'}).evaluate((input,encoded)=>{
    const bytes = Uint8Array.from(atob(encoded),c=>c.charCodeAt(0))
    const clipboardData = new DataTransfer()
    clipboardData.items.add(new File([bytes],'clip.webm',{type:'video/webm'}))
    input.dispatchEvent(new ClipboardEvent('paste',{clipboardData,bubbles:true,cancelable:true}))
  },webm)
  await page.getByRole('button',{name:'Preview clip.webm'}).click()
  await expect.poll(()=>page.locator('video').evaluate(video=>video.videoWidth),{timeout:12000}).toBe(16)
  await page.keyboard.press('Escape')
}

// Exercise the real WebView, headless Blender and a fixture-backed specialist.
// Reopening the panel checks that a saved marker replaces its draft cleanly.
async function studioJourney(page,threadId) {
  page.setDefaultTimeout(25000)
  const toggleStudio = async () => {
    await page.getByRole('button',{name:'Thread details', exact:true}).click()
    await page.getByRole('menuitem',{name:'Studio', exact:true}).click()
  }
  await toggleStudio()
  await page.getByText('Edit sample in Blender',{exact:true}).click()
  const book=page.getByTitle('Project memory')
  await book.click()
  await page.getByLabel('Project direction').fill('Amber lighting')
  await page.getByText('Save memory',{exact:true}).click()
  await expect(page.getByLabel('Project direction')).toBeHidden({timeout:10000})
  const state=await dispatch(page,'studio','status',{threadId})
  const {session,ticket,file,scene}=state
  const payload={threadId,session,ticket,file,scene}
  const pins=page.getByTitle('Surface pins and agent activity')
  await pins.click()
  await page.getByText('Place surface pin').click()
  const canvas=page.locator('.sw-viewport canvas')
  await canvas.click()
  await page.getByLabel('Surface note').fill('Check this seam')
  await page.getByText('Save pin',{exact:true}).click()
  await expect.poll(async()=> (await dispatch(page,'studio','memory',payload)).pins.length).toBe(1)
  await toggleStudio()
  await toggleStudio()
  await expect(pins).toContainText('1',{timeout:15000})
  await book.click()
  assert.equal(await page.getByLabel('Project direction').inputValue(),'Amber lighting')
  await page.keyboard.press('Escape')
  // Use a multi-material sample mesh. Check that the preview is local and
  // that applying builds a persistent shader in the linked Blender worker.
  const mesh=state.objects.find(item=>item.type==='MESH'&&item.materials.length>1)
  assert(mesh,'Sample needs a multi-material mesh')
  await page.locator('.sw-tree .sw-item').filter({hasText:mesh.name}).first().click()
  await page.getByTitle('Creation tools',{exact:true}).click()
  const panel=page.getByRole('complementary',{name:'Creation tools'})
  await expect(panel.getByText('Move vertex',{exact:true})).toBeVisible({timeout:12000})
  await panel.getByText('Shader',{exact:true}).click()
  await panel.getByLabel('Texture node').selectOption('noise')
  const current=async()=> (await dispatch(page,'studio','status',{threadId})).objects.find(o=>o.uid===mesh.uid)
  assert(!(await current()).shader)
  await panel.getByText('Apply shader').click()
  await expect.poll(async()=> (await current()).shader?.[0]?.graph.source,{timeout:20000}).toBe('noise')
  assert.deepEqual((await current()).materials.slice(1),mesh.materials.slice(1))
  await panel.getByTitle('Close creation tools').click()
  await page.getByTitle('Collaboration and history').click()
  await page.getByText('New specialist',{exact:true}).click()
  await page.getByLabel('Specialist brief').fill('Resume work')
  await page.getByText('Create for workflow').click()
  await page.getByText('Start workflow',{exact:true}).click()
  await expect.poll(async()=> (await dispatch(page,'session','snapshot')).threads.find(t=>t.id!==threadId)?.status,{timeout:25000}).toBe('completed')
  await expect(page.getByText('Clear workflow')).toBeVisible({timeout:10000})

  await dispatch(page,'studio','disconnect',payload)
  console.log('Passed Studio pin persistence, shared project direction and dispatch')
}

async function journey() {
  let threadId
  await launch('initial', async page => {
    await confirmAccount(page, 'light')
    await page.getByRole('button', { name: 'Start a scratch task', exact: true }).click()
    await page.getByRole('textbox', { name: 'Scratch folder name' }).fill('Offline tests')
    await page.getByRole('button', { name: 'Create folder' }).click()
    await page.getByRole('button', { name: 'Model', exact:true }).waitFor()
    threadId = (await dispatch(page, 'session', 'snapshot')).threads[0].id
    if (values.studio) return studioJourney(page,threadId)
    for (const [label, mode] of [['Supervised','supervised'],['Auto','auto'],['Full access','full'],['Auto-accept edits','edits']]) {
      await pick(page,'Permission scope',label)
      await expect.poll(async () => (await dispatch(page,'session','snapshot')).threads[0].permission).toBe(mode)
    }
    await pick(page,'Task mode','Plan')
    await expect.poll(async () => (await dispatch(page,'session','snapshot')).threads[0].plan).toBe(true)
    await pasteVideo(page)
    await send(page, 'Review fixtures')
    await expect(message(page,'clip.webm')).toBeVisible()
    const conversation = page.getByRole('region',{name:'Conversation'})
    await expect(conversation).toHaveCSS('overflow-x','hidden')
    await expect(conversation).toHaveCSS('overscroll-behavior','none')
    await expect(page.locator('main .body')).toHaveCSS('background-image',/observatory/)
    await expect(page.getByText('echo fixture', { exact: true })).toBeVisible()
    await expect(message(page, 'Streaming the preview.')).toBeVisible()
    assert.equal(await state(page), 'waiting')
    await conversation.getByText('Ran 2 commands', {exact:true}).click()
    await expect(conversation.getByText('git diff', {exact:true})).toBeVisible()
    await expect(conversation.getByLabel('Copy message')).toHaveCount(0)
    await page.getByRole('button', {name:'Thread details', exact:true}).click()
    await page.getByRole('menuitem', {name:/Previous agents/}).click()
    const agents = page.getByRole('group', {name:'Thread subagents'})
    await agents.getByText('Scout', {exact:true}).click()
    await expect(agents.getByText('smoke-child', {exact:false})).toBeVisible()
    await page.screenshot({ path:join(root,'subagents.png') })
    await page.keyboard.press('Escape')
    await page.screenshot({ path: join(root, 'approval.png') })
    await page.getByRole('button', { name: 'Allow once' }).click()
    await expect(message(page, 'Approval accepted.')).toBeVisible()
    await expect.poll(() => state(page)).toBe('completed')
    const work = conversation.getByText(/^Worked for /)
    await expect(work).toBeVisible()
    await expect(conversation.getByLabel('Copy message')).toHaveCount(1)
    await expect(conversation.getByText('git diff',{exact:true})).toHaveCount(0)
    await page.screenshot({path:join(root,'completed.png')})
    await work.click()
    await conversation.getByText('Ran 2 commands', {exact:true}).click()
    await expect(conversation.getByText('git diff',{exact:true})).toBeVisible()
    await expect(conversation.getByText('Inspecting the local fixtures.')).toBeVisible()
    await expect(conversation.getByLabel('Copy message')).toHaveCount(1)
    await work.click()
    await pick(page,'Task mode','Build')
    await expect.poll(async () => (await dispatch(page,'session','snapshot')).threads[0].plan).toBe(false)
    await send(page, 'Hold until stopped')
    await expect(message(page, 'Ready for interruption.')).toBeVisible()
    await pick(page, 'Delivery', 'Steer current turn')
    const input = page.getByRole('textbox', { name: 'Message Codex' })
    await input.fill('Steer this active task')
    await page.getByRole('button', { name: 'Steer current turn' }).click()
    await expect(message(page, 'Steer this active task')).toBeVisible()
    await pick(page, 'Delivery', 'Queue after success')
    await input.fill('Promote this message')
    await page.getByRole('button', { name:'Queue message' }).click()
    await page.getByText('Manage',{exact:true}).click()
    await page.getByRole('button',{name:'Send now'}).click()
    await expect(message(page,'Promote this message')).toBeVisible()
    await expect.poll(async () => (await dispatch(page,'session','snapshot')).queue.length).toBe(0)
    await input.fill('Do not silently repeat this')
    await page.getByRole('button', { name: 'Queue message' }).click()
    await expect.poll(async () => (await dispatch(page, 'session', 'snapshot')).queue.length).toBe(1)
    await page.getByRole('button', { name: 'Stop run' }).click()
    await expect.poll(() => state(page)).toBe('stopped')
    assert.equal((await dispatch(page, 'session', 'snapshot')).queue[0].paused, true)
    const original = message(page,'Hold until stopped')
    await original.hover()
    await original.getByRole('button',{name:'Message actions'}).click()
    await page.getByRole('menuitem',{name:'Fork from here'}).click()
    await expect(input).toHaveValue('')
    const child = (await dispatch(page,'session','snapshot')).threads.find(t=>t.parentId===threadId)
    assert(child?.forkTurnId && child.nativeId)
    await page.getByRole('button',{name:/Forked from/}).click()
    await expect(input).toHaveValue('')
    await expect.poll(async () => (await dispatch(page,'session','snapshot')).activeId).toBe(threadId)
    console.log('Passed modes, streaming, approval, steering, queue promotion, interruption and forking through a previous turn')
  })
  if (values.studio) return
  await launch('restart', async page => {
    const data = await dispatch(page, 'session', 'snapshot')
    assert.equal(data.activeId, threadId)
    assert.equal(data.threads.find(t=>t.id===threadId).status, 'stopped')
    assert.deepEqual(data.requests, [])
    assert.equal(data.queue[0].paused, true)
    await expect(message(page, 'Approval accepted.')).toBeVisible()
    await expect(message(page, 'Ready for interruption.')).toBeVisible()
    await confirmAccount(page, 'dark')
    await send(page, 'Resume work')
    await expect(message(page, 'History resumed safely.')).toBeVisible()
    await expect.poll(() => state(page)).toBe('completed')
    await page.screenshot({ path: join(root, 'restart.png') })
    await pick(page, 'Permission scope', 'Read only')
    await expect.poll(async () => (await dispatch(page, 'session', 'snapshot')).threads[0].readOnly).toBe(true)
    await send(page, 'Review fixtures with restricted permissions')
    await expect(page.getByRole('button', { name: 'Decline' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Allow once' })).toHaveCount(0)
    await page.getByRole('button', { name: 'Decline' }).click()
    await expect(message(page, 'The command was declined.')).toBeVisible()
    await expect.poll(() => state(page)).toBe('completed')
    console.log('Passed read-only scope, safe decline and dark appearance')
    await send(page, 'Disconnect mid-turn')
    await expect.poll(() => state(page)).toBe('needsReview')
    await expect(page.getByRole('button', { name: 'Check with Codex' })).toBeVisible()
    await page.screenshot({ path: join(root, 'disconnect.png') })
  })
  await launch('recovery', async page => {
    assert.equal(await state(page), 'needsReview')
    await expect(page.getByRole('button', { name: 'Check with Codex' })).toBeVisible()
    assert.equal((await dispatch(page, 'session', 'snapshot')).queue[0].paused, true)
  })
  const records = (await readFile(join(home, 'fixture.log'), 'utf8')).trim().split('\n').map(x => JSON.parse(x))
  const calls = method => records.filter(r => r.method === method)
  assert.equal(calls('thread/start').length, 1)
  assert.equal(calls('thread/resume').length, 4)
  assert.equal(calls('turn/start').length, 5)
  assert.equal(calls('turn/steer').length, 2)
  assert.equal(calls('thread/fork').length, 1)
  assert.equal(calls('turn/interrupt').length, 1)
  assert.deepEqual(calls('decision').map(x => x.decision), ['accept', 'decline'])
  console.log('Passed durable history, same-thread continuation and no replay')
}

let ok = false
try {
  preflight()
  await writeFile(join(home, 'fixture.log'), '')
  if (!values['self-test']) await journey()
  ok = true
} finally {
  await rm(codex, { force: true, maxRetries: 5 })
  if (ok && !values.keep && dirname(root) === tmpdir()) {
    await rm(root, { recursive: true, maxRetries: 5, retryDelay: 250 })
  } else console.log('Disposable evidence directory:', root)
}
