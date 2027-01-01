// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte'
import Timeline from '../Timeline.svelte'
import type { PendingRequest, Thread } from '../session'
import { workspacePath } from './files'
import { positions } from './history'

const ipc = vi.hoisted(() => ({ call: vi.fn(), on: vi.fn(), off: vi.fn() }))
vi.mock('../bridge', () => ipc)

const thread: Thread = {
  id: 'local', projectId: 'p', cwd: 'C:\\work', title: 'Check changes', status: 'waiting',
  readOnly: false, pinned: false, archived: false, updated: 0, draft: '', attachments: [], revision: 0
}
const props = () => ({
  thread, notify: vi.fn(), revision: 1, preview: vi.fn(), refresh: vi.fn(), requests: [] as PendingRequest[]
})
const message = (seq: number, text = 'Example ' + seq) => ({
  threadId: thread.id, id: 'msg' + seq, seq, role: 'assistant', text
})

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  ipc.on.mockResolvedValue(ipc.off)
  ipc.call.mockResolvedValue({ messages: [message(1)], hasMore: false })
})
afterEach(() => {
  cleanup()
  positions.clear()
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

it('hydrates a saved page, renders only the last update per item and unsubscribes on navigation', async () => {
  const view = render(Timeline, { props: props() })
  await view.findByText('Example 1')
  const handler = ipc.on.mock.calls[0][1]
  handler({ kind: 'message', seq: 7, message: message(1, 'pending') })
  handler({ kind: 'message', seq: 8, message: message(1, '**finished**') })
  handler({ kind: 'message', seq: 7, message: message(1, 'late') })
  handler({ kind: 'message', seq: 9, message: { ...message(2), threadId: 'other' } })
  await view.findByText('finished')
  expect(view.getAllByTestId('message')).toHaveLength(1)
  expect(view.getByTestId('message').dataset.threadId).toBe(thread.id)
  view.unmount()
  expect(ipc.off).toHaveBeenCalledOnce()
})

it('jumps directly to an older matching command, shows evidence and preserves unseen live messages', async () => {
  ipc.call.mockImplementation(async (_service, _action, params) => params.around
    ? { messages: [{ ...message(15, 'output text'), command: 'cargo check', role: 'tool', exitCode: 1 }], hasMore: true }
    : { messages: [message(10000)], hasMore: true })
  const view = render(Timeline, { props: { ...props(), jump: { seq: 15, nonce: 1 } } })
  await view.findByText('output text')
  expect(view.getByText('Exit 1')).toBeTruthy()
  expect(view.getByTestId('message').classList.contains('highlighted')).toBe(true)
  ipc.on.mock.calls[0][1]({ kind: 'message', seq: 1, message: message(10001) })
  ipc.call.mockResolvedValue({ messages: [message(10001)], hasMore: true })
  await fireEvent.click(await view.findByText('Jump to latest'))
  await view.findByText('Example 10001')
  expect(view.queryByText('output text')).toBeNull()
})

it('shows only matching requests and never dispatches an approval twice', async () => {
  const req: PendingRequest = {
    threadId: thread.id, requestId: 'process:42', method: 'item/commandExecution/requestApproval',
    params: { command: 'cargo build' }, decisions: ['decline', 'accept']
  }
  const view = render(Timeline, { props: { ...props(), requests: [
    req, { ...req, threadId: 'other' }, { ...req, requestId: 'process:43', decisions: ['decline'] }
  ] } })
  await view.findByText('Example 1')
  expect(view.getAllByText('Decline')).toHaveLength(2)
  const allow = view.getByText('Allow once')
  await fireEvent.click(allow)
  await fireEvent.click(allow)
  await waitFor(() => expect(ipc.call.mock.calls.filter(call => call[1] === 'answer')).toEqual([
    ['session', 'answer', { threadId: thread.id, requestId: req.requestId, decision: 'accept' }]
  ]))
})

it('shows a child network destination even without a command and binds a session decision to its request', async () => {
  const req: PendingRequest = {
    threadId: thread.id, requestId: 'network', method: 'item/commandExecution/requestApproval',
    agent: { name:'Scout',id:'native-child' }, params: { command:null,networkApprovalContext:{host:'example.org',protocol:'https'} },
    decisions: ['accept','acceptForSession','decline','cancel']
  }
  const view = render(Timeline, {props:{...props(),requests:[req]}})
  expect(await view.findByText('https://example.org')).toBeTruthy()
  expect(view.getByText('Subagent · Scout')).toBeTruthy()
  await fireEvent.click(view.getByText('Allow for session'))
  await waitFor(() => expect(ipc.call).toHaveBeenCalledWith('session','answer',{
    threadId: thread.id, requestId:'network',decision:'acceptForSession'
  }))
})

it('identifies process input and limits choices to the offered decisions', async () => {
  const req: PendingRequest = {
    threadId: thread.id, requestId: 'stdin', method: 'item/commandExecution/requestApproval',
    params: { kind:'writeStdin', command:'y', itemId:'term-1' },
    decisions: ['accept','decline']
  }
  const view = render(Timeline, {props:{...props(),requests:[req]}})
  expect(await view.findByText('Process item · term-1')).toBeTruthy()
  expect(view.getByText('Send input to a running process?')).toBeTruthy()
  expect(view.queryByText('Allow for session')).toBeNull()
})

it('keeps the full command in detail but never shows stale progress for a stopped run', async () => {
  const command = '"C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe" -Command "bun run check"'
  ipc.call.mockResolvedValue({messages:[{ ...message(1), role:'tool', status:'inProgress', command }],hasMore:false})
  const view = render(Timeline, {props:{...props(),thread:{...thread,status:'stopped'}}})
  await fireEvent.click(await view.findByText('bun run check'))
  expect(await view.findByText(command)).toBeTruthy()
  expect(view.getByText('Stopped · command outcome unknown')).toBeTruthy()
  expect(view.queryByText('Running')).toBeNull()
})

it('ignores a delayed history result after navigating to a different search hit', async () => {
  let complete!: (value: unknown) => void
  const old = new Promise(resolve => { complete = resolve })
  ipc.call.mockImplementation((_service, _action, params) => params.around === 11 ? old :
    Promise.resolve({ messages: [message(params.around || 1000)], hasMore: true }))
  const view = render(Timeline, { props: { ...props(), jump: { seq: 11, nonce: 1 } } })
  await waitFor(() => expect(ipc.call).toHaveBeenCalledTimes(2))
  await view.rerender({ jump: { seq: 52, nonce: 2 } })
  await view.findByText('Example 52')
  complete({ messages: [message(11)], hasMore: true })
  await old
  expect(view.queryByText('Example 11')).toBeNull()
  expect(view.getByTestId('message').dataset.seq).toBe('52')
})

it('loads earlier history once near the top and preserves the visible row across a prepend', async () => {
  let resolve!: (page:unknown)=>void
  ipc.call.mockResolvedValueOnce({messages:[message(51),message(52)],hasMore:true})
    .mockImplementationOnce(()=>new Promise(done=>{resolve=done}))
  const view = render(Timeline,{props:props()})
  const row = (await view.findByText('Example 51')).closest('article')!
  const viewport = view.getByRole('region',{name:'Conversation'})
  Object.defineProperties(viewport,{scrollHeight:{value:1500},clientHeight:{value:300}})
  row.getBoundingClientRect=()=>({top:view.queryByText('Example 50')?100:0,bottom:160} as DOMRect)
  viewport.scrollTop=700
  await fireEvent.scroll(viewport)
  // The next page can already be in flight without blocking interaction.
  expect(viewport.getAttribute('aria-busy')).toBe('false')
  expect(view.queryByText('Example 50')).toBeNull()
  viewport.scrollTop=35
  await fireEvent.scroll(viewport)
  await fireEvent.scroll(viewport)
  expect(ipc.call).toHaveBeenCalledTimes(2)
  expect(ipc.call.mock.calls[1][2]).toMatchObject({before:51,threadId:'local'})
  resolve({messages:[message(50)],hasMore:true})
  await view.findByText('Example 50')
  await waitFor(()=>expect(viewport.scrollTop).toBe(135))
  expect(view.queryByText('Earlier messages')).toBeNull()
})

it('prefetches once before reaching the paging threshold and reuses that page', async()=>{
  ipc.call.mockResolvedValueOnce({messages:[message(51)],hasMore:true})
    .mockResolvedValueOnce({messages:[message(50)],hasMore:false})
  const view=render(Timeline,{props:props()})
  await view.findByText('Example 51')
  const viewport=view.getByRole('region',{name:'Conversation'})
  Object.defineProperties(viewport,{scrollHeight:{value:1900},clientHeight:{value:300}})
  viewport.scrollTop=1200
  await fireEvent.scroll(viewport)
  viewport.scrollTop=800
  await fireEvent.scroll(viewport)
  expect(ipc.call.mock.calls[1][2]).toMatchObject({timeline:true,before:51})
  expect(view.queryByText('Example 50')).toBeNull()
  viewport.scrollTop=90
  await fireEvent.scroll(viewport)
  await view.findByText('Example 50')
  expect(ipc.call).toHaveBeenCalledTimes(2)
})

it('keeps tool history open as the current operation changes, then restores saved timing', async () => {
  const current = {...thread, status:'running' as const, runId:'build'}
  const runStarted = Date.now() - 62000
  const command = {...message(2), runId:'build', role:'tool', command:'bun run build', status:'running', runStarted}
  ipc.call.mockResolvedValue({messages:[{...message(1),runId:'build',role:'user',runStarted}, command], hasMore:false})
  const view = render(Timeline, {props:{...props(),thread:current}})
  const header = await view.findByText('Running command')
  expect(view.getByText(/^Working for 1m/)).toBeTruthy()
  expect(view.queryByText('bun run build')).toBeNull()
  await fireEvent.click(header)
  const row = await view.findByText('bun run build')
  const change = {...message(3), runId:'build', role:'tool', itemType:'fileChange', toolLabel:'Edit build.ps1 +1 more'}
  ipc.on.mock.calls[0][1]({kind:'message',seq:1,message:change})
  await waitFor(()=>expect(view.getAllByText('build.ps1 +1 more')).toHaveLength(2))
  expect(view.getByText('bun run build')).toBe(row)
  ipc.call.mockResolvedValue({messages:[{...command,status:'completed',runEnded:runStarted+64000},change,
    {...message(4),runId:'build'}],hasMore:false})
  await view.rerender({thread:{...current,status:'completed'},revision:2})
  await view.findByText('Worked for 1m 4s')
  expect(view.queryByText('bun run build')).toBeNull()
})

it('reads a deferred command result only when it opens',async()=>{
  const item = {...message(2,''),role:'tool',status:'completed',command:'git diff',deferred:true}
  ipc.call.mockResolvedValueOnce({messages:[item],hasMore:false})
    .mockResolvedValueOnce({messages:[{...item,text:'full output'}]})
  const view = render(Timeline,{props:props()})
  await fireEvent.click(await view.findByText('Ran command'))
  const title = await view.findByText('git diff')
  expect(ipc.call).toHaveBeenCalledTimes(1)
  await fireEvent.click(title)
  await view.findByText('full output')
  expect(ipc.call).toHaveBeenLastCalledWith('session','history',{threadId:'local',around:2,limit:1})
})

it('reconciles the pending bubble by operation ID even if another prompt has identical text',async()=>{
  const outgoing = {...message(0,'Hello'),role:'user' as const,operationId:'op'}
  ipc.call.mockResolvedValueOnce({messages:[message(1,'Hello')],hasMore:false})
  const view = render(Timeline,{props:{...props(),outgoing}})
  await waitFor(()=>expect(view.getAllByText('Hello')).toHaveLength(2))
  ipc.on.mock.calls[0][1]({kind:'message',seq:1,message:{...outgoing,id:'run',seq:2}})
  await waitFor(()=>expect(view.container.querySelector('[data-seq="2"]')).toBeTruthy())
  expect(view.getAllByText('Hello')).toHaveLength(2)
})

it('prevents automatic follow while reading earlier messages until the explicit latest jump', async () => {
  const view = render(Timeline, { props: props() })
  await view.findByText('Example 1')
  const viewport = view.getByRole('region', { name: 'Conversation' })
  await waitFor(() => expect(viewport.getAttribute('aria-busy')).toBe('false'))
  Object.defineProperties(viewport, { scrollHeight: { value: 1000 }, clientHeight: { value: 300 } })
  viewport.scrollTop = 200
  await fireEvent.scroll(viewport)
  ipc.on.mock.calls[0][1]({ kind: 'message', seq: 2, message: message(2) })
  await waitFor(()=>expect(view.getByText('Jump to latest')).toBeTruthy())
  expect(viewport.scrollTop).toBe(200)
  expect(view.queryByText('Example 2')).toBeNull()
  ipc.call.mockResolvedValue({ messages: [message(1), message(2)], hasMore: false })
  await fireEvent.click(await view.findByText('Jump to latest'))
  await view.findByText('Example 2')
  await waitFor(() => expect(viewport.scrollTop).toBe(1000))
})

it('resolves workspace links and rejects escaping paths, including after decoding', () => {
  expect(workspacePath(thread.cwd, 'C:/work/src/Zero%20B.ts:10:5')).toBe('src/Zero B.ts')
  expect(workspacePath(thread.cwd, './docs/design.md#review')).toBe('docs/design.md')
  for (const path of ['//host/share', '../elsewhere', 'D:/outside', 'C:/work2/file',
    '%2E%2E%5Cother', './.git/config', 'a%00b', 'file:stream', 'a%zz']) {
    expect(workspacePath(thread.cwd, path)).toBeUndefined()
  }
})

it('offers explicit file, Explorer and full path actions for the original handoff link', async () => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true }
  HTMLDialogElement.prototype.close = function () { this.open = false }
  const writeText = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  const path = '.tmp/Zero-Review-B-Handoff.zip'
  ipc.call.mockResolvedValue({ messages:[message(1, '**[Download the complete handoff package](./'+path+')**')] })
  const view = render(Timeline, { props: props() })
  const link = await view.findByText('Download the complete handoff package')
  for (const [name, action] of [['Copy file','copyFile'],['Show in File Explorer','showFile'],['Copy path','copyPath']]) {
    await fireEvent.click(link)
    expect(view.getByRole('menu',{name:'File actions'})).toBeTruthy()
    expect(view.queryByRole('dialog')).toBeNull()
    await fireEvent.click(view.getByRole('menuitem', {name}))
    await waitFor(() => expect(view.queryByRole('menu')).toBeNull())
    if (action === 'copyPath') expect(writeText).toHaveBeenCalledWith('C:\\work\\.tmp\\Zero-Review-B-Handoff.zip')
    else expect(ipc.call).toHaveBeenLastCalledWith('shell',action,{cwd:thread.cwd,path})
  }
})

it('keeps commands and commentary stable until completion, then folds the work and keeps the final answer mounted', async () => {
  const command = (seq:number, exitCode = 0) => ({
    ...message(seq), role:'tool', command:'cmd '+seq, runId:'older', exitCode
  })
  ipc.call.mockImplementation(async service => service === 'git'
    ? [{ id:9, runId:'newer', count:7, complete:true }, { id:6, runId:'older', count:2, complete:true }]
    : { messages: [{...message(1),role:'user',runId:'older'},command(2),command(3),command(4,1),
      {...message(5),runId:'older'}, {...message(6),runId:'older'}] })
  const reviewTurn = vi.fn()
  const current = { ...thread, runId:'older' }
  const view = render(Timeline, { props:{ ...props(), thread:current, reviewTurn } })
  const answer = await view.findByText('Example 6')
  expect(view.queryByText('cmd 2')).toBeNull()
  await fireEvent.click(view.getByText('Ran 3 commands'))
  expect(await view.findByText('cmd 2')).toBeTruthy()
  expect(view.getByText('cmd 3')).toBeTruthy()
  expect(view.getByText('cmd 4')).toBeTruthy()
  expect(view.queryByText('Work details')).toBeNull()
  expect(view.getByLabelText('Copy message').closest('article')?.textContent).toContain('Example 1')
  await view.rerender({thread:{...current,status:'completed'}})
  const work = await view.findByText('Work details')
  expect(view.getByText('Example 6')).toBe(answer)
  expect(view.getByText('Example 1')).toBeTruthy()
  expect(view.queryByText('Example 5')).toBeNull()
  expect(view.queryByText('cmd 2')).toBeNull()
  expect(view.getAllByLabelText('Copy message').at(-1)?.closest('article')).toBe(answer.closest('article'))
  await fireEvent.click(work)
  const batch = await view.findByText('Ran 3 commands')
  expect(view.queryByText('cmd 4')).toBeNull()
  await fireEvent.click(batch)
  expect(await view.findByText('cmd 4')).toBeTruthy()
  expect(view.getByText('Example 5')).toBeTruthy()
  expect(view.getAllByLabelText('Copy message')).toHaveLength(2)
  expect(view.queryByText(/7 files changed/)).toBeNull()
  await fireEvent.click(await view.findByText('2 files changed'))
  expect(reviewTurn).toHaveBeenCalledWith(6)
})

it('collapses consecutive tools independently between updates and opens both folds for a search hit', async () => {
  const command = (seq:number) => ({...message(seq), role:'tool', command:'cmd '+seq, status:'completed'})
  const edit = (seq:number, fileCount:number) => ({
    ...message(seq), role:'tool', itemType:'fileChange', toolLabel:'Edit file'+seq, fileCount, status:'completed'
  })
  const messages = [
    message(1,'Building'), command(2), command(3), edit(4,2),
    message(5,'Testing'), edit(6,1), command(7), message(8,'Done')
  ].map(m=>({...m, runId:'build', runStarted:1000, runEnded:141000}))
  ipc.call.mockResolvedValue({messages,hasMore:false})
  const view = render(Timeline,{props:{...props(),thread:{...thread,runId:'build',status:'completed'}}})
  await fireEvent.click(await view.findByText('Worked for 2m 20s'))
  const build = await view.findByText('Ran 2 commands and changed 2 files')
  const test = view.getByText('Ran 1 command and changed 1 file')
  expect(view.getByText('Testing')).toBeTruthy()
  expect(view.queryByText('cmd 2')).toBeNull()
  expect(view.queryByText('cmd 7')).toBeNull()
  await fireEvent.click(build)
  await view.findByText('cmd 2')
  expect(view.queryByText('cmd 7')).toBeNull()
  await fireEvent.click(test)
  await view.findByText('cmd 7')
  expect(view.getByText('cmd 2')).toBeTruthy()
  await fireEvent.click(build)
  await waitFor(()=>expect(view.queryByText('cmd 2')).toBeNull())
  expect(view.getByText('cmd 7')).toBeTruthy()
  await fireEvent.click(view.getByText('Worked for 2m 20s'))
  await waitFor(()=>expect(view.queryByText('Testing')).toBeNull())
  await view.rerender({jump:{seq:3,nonce:1}})
  expect(await view.findByText('Example 3')).toBeTruthy()
})

it('reveals folded search hits and keeps a failed turn visible beside a later answer', async () => {
  const messages = [
    {...message(1),runId:'r1',runStatus:'completed'},
    {...message(2),runId:'r1',runStatus:'completed'},
    {...message(3),runId:'r2',runStatus:'failed'},
    {...message(4),runId:'r2',runStatus:'failed'},
    {...message(5),runId:'r3',role:'tool',status:'completed',command:'git status'},
    {...message(6),runId:'r3'}
  ]
  ipc.call.mockResolvedValue({messages,hasMore:false})
  const view = render(Timeline,{props:{...props(),thread:{...thread,runId:'r3',status:'completed'}}})
  await view.findByText('Example 6')
  expect(view.getAllByLabelText('Copy message')).toHaveLength(2)
  expect(view.getByText('Example 3')).toBeTruthy()
  expect(view.getByText('Example 4')).toBeTruthy()
  expect(view.queryByText('git status')).toBeNull()
  await view.rerender({jump:{seq:5,nonce:1}})
  expect(await view.findByText('Example 5')).toBeTruthy()
  expect(view.getByText('Example 5').closest('details.commands')?.hasAttribute('open')).toBe(true)
  expect(view.queryByText('Example 1')).toBeNull()
})
