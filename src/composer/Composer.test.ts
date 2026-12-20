// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { tick } from 'svelte'
import Composer from '../Composer.svelte'
import { call } from '../bridge'
import type { Thread } from '../session'

vi.mock('../bridge', () => ({ call: vi.fn() }))
// Loading the barrel in jsdom eagerly compiles every Lucide component.
vi.mock('lucide-svelte', async () => {
  const names = ['ArrowDown','ArrowUp','Bookmark','ChevronDown','FileText','Folder','Image','ListOrdered',
    'LoaderCircle','Paperclip','Pause','Pencil','Play','ShieldCheck','Square','Trash2','X']
  const icon = (await import('lucide-svelte/icons/arrow-up')).default
  return Object.fromEntries(names.map(name => [name, icon]))
})
const invoke = vi.mocked(call)
const notify = vi.fn()
const refresh = vi.fn()
const thread: Thread = {
  id:'t1', projectId:'p1', title:'Fixture', cwd:'C:\\fixture', pinned:false, archived:false,
  readOnly:false, status:'idle', draft:'', revision:3, updated:0, attachments:[],
}
const props = {
  thread, queue:[], notify, refresh, choose:vi.fn(), connect:vi.fn(), accountReady:true,
  ensure:vi.fn(), revision:0, sendKey:'Enter', stopKey:'Ctrl+Escape',
  models:[{
    model:'model-a', displayName:'Model A', isDefault:true, defaultReasoningEffort:'medium',
    supportedReasoningEfforts:[{reasoningEffort:'medium', description:'Balanced'}],
  }],
}
const field = () => screen.getByLabelText('Message Codex') as HTMLTextAreaElement
const type = (value: string) => fireEvent.input(field(), { target:{ value } })
const sends = () => invoke.mock.calls.filter(([,action]) => action === 'send')

beforeEach(() => {
  vi.clearAllMocks()
  HTMLDialogElement.prototype.showModal = function() { this.open = true }
  HTMLDialogElement.prototype.close = function() { this.open = false }
  invoke.mockImplementation(async (_, action, payload) => {
    if (action === 'draft') return { ...thread, revision:Number(payload?.revision) + 1 }
    if (action === 'send') return { runId:'r' }
    throw new Error('Unexpected action ' + action)
  })
})
afterEach(cleanup)

it('checks saved revision, submits once, then clears only the accepted draft', async () => {
  render(Composer, props)
  await type('Check this change')
  await fireEvent.keyDown(field(), { key:'Enter', shiftKey:true })
  await fireEvent.keyDown(field(), { key:'Enter', isComposing:true })
  expect(sends()).toHaveLength(0)
  await fireEvent.keyDown(field(), { key:'Enter' })
  await waitFor(() => expect(refresh).toHaveBeenCalled())
  expect(sends()).toHaveLength(1)
  expect(sends()[0][2]).toMatchObject({
    threadId:'t1', text:'Check this change', model:'model-a', effort:'medium',
    revision:4, mode:'send', operationId:expect.any(String),
  })
  expect(invoke).toHaveBeenLastCalledWith('session','draft',{threadId:'t1',text:'',attachments:[],revision:4})
  expect(field().value).toBe('')
})

it('keeps the full workspace path available without filling the footer', async () => {
  const cwd = 'C:\\Projects\\Platform\\Zero\\'
  const view = render(Composer,{ ...props, thread:{...thread,cwd} })
  expect(screen.getByTitle(cwd).textContent?.trim()).toBe('Zero')
  expect(screen.getByLabelText(cwd)).toBe(screen.getByTitle(cwd))
  await view.rerender({thread:{...thread,cwd:'D:\\'}})
  expect(screen.getByTitle('D:\\').textContent?.trim()).toBe('D:\\')
})

it('shows save failure and retains unsent text without dispatch', async () => {
  invoke.mockRejectedValueOnce(new Error('Disk full'))
  render(Composer, props)
  await type('Keep this draft')
  await fireEvent.keyDown(field(), { key:'Enter' })
  await screen.findByText(/Disk full/)
  expect(sends()).toHaveLength(0)
  expect(field().value).toBe('Keep this draft')
  await fireEvent.click(screen.getByText('Retry saving'))
  await waitFor(() => expect(screen.queryByText(/Disk full/)).toBeNull())
  expect(sends()).toHaveLength(0)
})

it('keeps the original thread, draft and delivery target across a late rejection', async () => {
  let decline!: (reason: Error) => void
  invoke.mockImplementationOnce(() => new Promise((_resolve,reject) => { decline = reject }))
  const active: Thread = { ...thread, draft:'Check scope', status:'running', turnId:'a', runId:'r' }
  const view = render(Composer,{ ...props, thread:active })
  await fireEvent.change(screen.getByLabelText('Delivery'),{target:{value:'steer'}})
  await fireEvent.click(screen.getByLabelText('Steer current turn'))
  await waitFor(() => expect(sends()).toHaveLength(1))
  expect(sends()[0][2]).toMatchObject({ threadId:'t1', mode:'steer', turnId:'a' })
  await view.rerender({thread:{...thread,id:'t2',draft:'Another task'}})
  decline(new Error('Turn changed'))
  await waitFor(() => expect(notify).toHaveBeenCalledWith('Turn changed'))
  expect(field().value).toBe('Another task')
  await view.rerender({thread:{...active,turnId:'b'}})
  expect(field().value).toBe('Check scope')
  await screen.findByText(/selected turn ended/)
  await fireEvent.keyDown(field(), {key:'Enter'})
  expect(sends()).toHaveLength(1)
  await fireEvent.click(screen.getByText('Switch to queue'))
  await fireEvent.keyDown(field(), {key:'Enter'})
  await waitFor(() => expect(sends()).toHaveLength(2))
  expect(sends()[1][2]).toMatchObject({threadId:'t1',mode:'queue'})
})

it('adopts a new-task draft only after explicit creation, never on switching to other tasks', async () => {
  const view = render(Composer, { ...props, thread:undefined })
  await type('Initial idea')
  await view.rerender({ thread })
  expect(field().value).toBe('')
  await view.rerender({ thread:undefined })
  expect(field().value).toBe('Initial idea')
  const created = { ...thread, id:'new', revision:0 }
  view.component.adopt(created)
  await view.rerender({thread:created})
  await view.component.flush()
  await tick()
  expect(field().value).toBe('Initial idea')
  expect(invoke).toHaveBeenCalledWith('session','draft', {threadId:'new',revision:0,text:'Initial idea',attachments:[]})
  expect(sends()).toHaveLength(0)
})

it('remembers a selected file only in the thread where the picker was opened', async () => {
  let finish!: (paths: string[]) => void
  invoke.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    .mockResolvedValueOnce({path:'C:\\saved\\note.txt'})
  const view = render(Composer,props)
  await fireEvent.click(screen.getByLabelText('Attach files'))
  await view.rerender({thread:{ ...thread, id:'t2' }})
  finish(['C:\\note.txt'])
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('session','attach',{path:'C:\\note.txt'}))
  expect(screen.queryByText('note.txt')).toBeNull()
  await view.rerender({thread})
  await screen.findByText('note.txt')
  await fireEvent.click(screen.getByLabelText('Remove note.txt'))
  expect(screen.queryByText('note.txt')).toBeNull()
  await view.component.flush()
})

it('restores a stash by merging both text and attachments without overwriting the current draft', async () => {
  invoke.mockResolvedValueOnce([{id:'s1',name:'Notes',text:'Add docs',attachments:['C:\\image.png','C:\\notes.txt']}])
  const view = render(Composer,{...props,thread:{...thread,draft:'Check tests',attachments:['C:\\image.png']}})
  await fireEvent.click(screen.getByLabelText('Draft stashes'))
  await fireEvent.click(await screen.findByText('Restore'))
  expect(field().value).toBe('Check tests\n\nAdd docs')
  await view.component.flush()
  expect(invoke).toHaveBeenLastCalledWith('session','draft', {
    threadId:'t1', revision:3, text:'Check tests\n\nAdd docs', attachments:['C:\\image.png','C:\\notes.txt'],
  })
})

it('changes only the selected queue entry and requires an explicit resume after a pause', async () => {
  const queued = {threadId:'t1',text:'Second task',attachments:[],paused:true,id:'q2'}
  invoke.mockResolvedValue(null)
  render(Composer,{...props,queue:[queued]})
  await fireEvent.click(screen.getByText('Manage'))
  await fireEvent.click(screen.getByLabelText('Edit message'))
  await fireEvent.input(screen.getByLabelText('Queued prompt'), {target:{value:'Review only'}})
  await fireEvent.click(screen.getByText('Save'))
  expect(invoke).toHaveBeenCalledExactlyOnceWith('session','queue',{threadId:'t1',id:'q2',op:'edit',text:'Review only'})
  await waitFor(() => expect((screen.getByText('Resume') as HTMLButtonElement).disabled).toBe(false))
  await fireEvent.click(screen.getByText('Resume'))
  expect(invoke).toHaveBeenLastCalledWith('session','queue',expect.objectContaining({threadId:'t1',op:'resume'}))
})

it('shows an attachment as inert text and requests content only on demand', async () => {
  const path = 'C:\\saved\\note.html'
  const markup = '<img src="bad" onerror="bad()">'
  invoke.mockResolvedValueOnce({text:markup})
  render(Composer,{...props,thread:{...thread,attachments:[path]}})
  expect(invoke).not.toHaveBeenCalled()
  await fireEvent.click(screen.getByLabelText('Preview note.html'))
  await screen.findByText(markup)
  expect(document.querySelector('dialog img')).toBeNull()
  expect(invoke).toHaveBeenCalledExactlyOnceWith('session','previewAttachment',{path})
})

it('forwards visual captures as PNG data and propagates host validation failures', async () => {
  const png = 'data:image/png;base64,iVBORw0KGgo='
  const view = render(Composer,props)
  invoke.mockResolvedValueOnce({path:'C:\\saved\\capture.png'})
  await view.component.attach(png)
  expect(invoke).toHaveBeenCalledExactlyOnceWith('session','attach',{data:png})
  await view.component.flush()
  await screen.findByText('capture.png')
  invoke.mockRejectedValueOnce(new Error('Changed file'))
  await expect(view.component.attach('C:\\saved\\other.png')).rejects.toThrow('Changed file')
  expect(invoke).toHaveBeenLastCalledWith('session','attach',{path:'C:\\saved\\other.png'})
  expect(screen.queryByText('other.png')).toBeNull()
})

it('refuses an attachment while the previous prompt is being sent', async () => {
  let resolve!: () => void
  invoke.mockImplementationOnce(() => new Promise<void>(ok => { resolve = ok }))
  const view = render(Composer, { ...props, thread:{...thread,draft:'Check'} })
  const pending = view.component.submit()
  await expect(view.component.attach('C:\\saved\\other.png')).rejects.toThrow('Wait for this message')
  resolve()
  await pending
  expect(invoke.mock.calls.some(([, op]) => op === 'attach')).toBe(false)
})

it('disallows sending with an unavailable model or effort', async () => {
  const view = render(Composer,{...props,thread:{...thread,draft:'Task',model:'unavailable'}})
  await fireEvent.keyDown(field(),{key:'Enter'})
  await screen.findByText(/saved model is unavailable/)
  await view.rerender({thread:{...thread,id:'t2',draft:'Task',effort:'high'}})
  await screen.findByText(/supported reasoning effort/)
  await fireEvent.keyDown(field(),{key:'Enter'})
  expect(invoke).not.toHaveBeenCalled()
})

it('targets the selected run when stopping and ignores a second click while pending', async () => {
  let resolve!: () => void
  invoke.mockImplementationOnce(() => new Promise<void>(ok => { resolve = ok }))
  const view = render(Composer,{ ...props,thread:{...thread,status:'running',turnId:'turn',runId:'run'} })
  await fireEvent.click(screen.getByLabelText('Stop run'))
  await screen.findByLabelText('Stopping')
  await view.component.stop()
  expect(invoke).toHaveBeenCalledExactlyOnceWith('session','stop',{threadId:'t1',runId:'run'})
  resolve()
  await waitFor(() => expect(refresh).toHaveBeenCalled())
})
