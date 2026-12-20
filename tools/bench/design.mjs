// Collect local review images from a disposable WebView2 profile with synthetic history.
import { chromium } from '@playwright/test'
import { spawn } from 'node:child_process'
import { mkdtemp, mkdir, readFile, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { once } from 'node:events'

const dir = await mkdtemp(join(tmpdir(), 'zero-design-'))
const work = join(dir, 'trial'), web = join(dir, 'wv2')
const out = resolve('.zero-lab/design')
await mkdir(out, { recursive: true })
await mkdir(work)
const child = spawn(resolve(process.argv[2] ?? 'target/release/zero.exe'), [], {
  env: { ...process.env, ZERO_BENCH: 'C', ZERO_BENCH_DIR: work, WEBVIEW2_USER_DATA_FOLDER: web,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=0' },
  windowsHide: true,
})
let browser
try {
  for (let i = 0; i < 400; i++) {
    if (child.exitCode !== null) throw Error('App exited with code ' + child.exitCode)
    const port = (await readFile(join(web, 'EBWebView', 'DevToolsActivePort'), 'utf8').catch(()=>'')).split(/\r?\n/)[0]
    if (/^\d+$/.test(port)) {
      browser = await chromium.connectOverCDP('http://127.0.0.1:' + port)
      break
    }
    await delay(100)
  }
  if(!browser) throw Error('No isolated WebView endpoint')
  const context = browser.contexts()[0]
  const page = context.pages()[0] ?? await context.waitForEvent('page')
  page.setDefaultTimeout(10000)
  page.on('pageerror', e => console.error(e.message))
  page.on('console', msg => { if (msg.type()==='error') console.error(msg.text().slice(0,240)) })
  const save = async name => {
    await delay(350)
    await page.screenshot({path:join(out,name+'.png')})
    console.log(name,await page.title())
  }
  await page.bringToFront()
  await page.getByTestId('message').first().waitFor({state:'attached',timeout:45000}).catch(async e=>{await save('failure');throw e})
  await save('conversation')
  await page.keyboard.press('Control+k')
  await save('palette')
  await page.keyboard.press('Escape')
  await page.getByRole('button',{name:'Settings',exact:true}).click()
  await save('settings')
  await page.keyboard.press('Escape')
  await page.getByRole('button',{name:/^New task/}).first().click()
  await save('start')
  await page.emulateMedia({colorScheme:'dark',reducedMotion:'reduce'})
  await save('night')
  console.log('Review images:',out)
} finally {
  await browser?.close()
  if (child.exitCode===null) {
    const exit=once(child,'exit')
    await writeFile(join(work,'quit'),'')
    await exit
  }
}
