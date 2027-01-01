// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { tick } from 'svelte'
import Composer from '../Composer.svelte'
import type { call } from '../bridge'
import type { Thread } from '../session'


const { invoke, stashes } = vi.hoisted(() => ({
  invoke: vi.fn<typeof call>(),
  stashes: vi.fn(async () => [] as {id:string; text:string; attachments:string[]}[]),
}))
vi.mock('../bridge', () => ({
  call: (...args: Parameters<typeof call>) => args[1] === 'stashes' ? stashes() : invoke(...args),
}))
// Loading the barrel in jsdom eagerly compiles every Lucide component.
vi.mock('lucide-svelte', async () => {
  const names = ['ArrowUp','Bookmark','Check','ChevronDown','ChevronUp','CornerUpRight','FileText','Folder',
    'GitBranch','Image','ListPlus','LoaderCircle','Lock','Monitor','Paperclip','Pencil','PenLine','Play',
    'Search','ShieldCheck','ShieldOff','X','Zap','Plus','Bot','Square','Trash2']
  const icon = (await import('lucide-svelte/icons/arrow-up')).default
  return Object.fromEntries(names.map(name => [name, icon]))
})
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
const field = () => screen.getByTestId('composer-editor') as HTMLTextAreaElement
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

it('searches models, selects by keyboard and returns focus without sending', async () => {
  const b = {...props.models[0], model:'model-b', displayName:'Second model'}
  render(Composer,{...props,models:[...props.models,b]})
  invoke.mockResolvedValueOnce({...thread,model:b.model,effort:'medium'})
  const trigger = screen.getByLabelText('Model A, Medium')
  await fireEvent.click(trigger)
  const search = screen.getByLabelText('Search models')
  await fireEvent.input(search,{target:{value:'second'}})
  expect(screen.queryByRole('option',{name:'Model A'})).toBeNull()
  await fireEvent.keyDown(search,{key:'Enter'})
  await waitFor(()=>expect(trigger.textContent).toContain('Second model'))
  expect(invoke).toHaveBeenCalledWith('session','update',{threadId:'t1',model:'model-b',effort:'medium',serviceTier:'default'})
  await fireEvent.keyDown(search,{key:'Escape'})
  expect(document.activeElement).toBe(trigger)
  expect(sends()).toHaveLength(0)
})

it('pastes a video into its original draft and sends the registered copy', async () => {
  const view = render(Composer,props)
  const path = 'C:\\saved\\Recording.mp4'
  invoke.mockResolvedValueOnce({path})
  const file = new File(['\0\0\0\x18ftypisom'], 'Recording.mp4', {type:'video/mp4'})
  await fireEvent.paste(field(), {clipboardData:{files:[file]}})
  await view.rerender({thread:{...thread,id:'other'}})
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('session','attach',{
    data:expect.stringMatching(/^data:video\/mp4;base64,/),videoName:file.name,
  }))
  expect(screen.queryByText(file.name)).toBeNull()
  await view.rerender({thread})
  await screen.findByLabelText('Preview Recording.mp4')
  await fireEvent.keyDown(field(),{key:'Enter'})
  await waitFor(()=>expect(sends()[0]?.[2]).toMatchObject({threadId:'t1',attachments:[path]}))
})

it('accepts dropped videos and leaves ordinary text paste alone', async () => {
  const view = render(Composer, props)
  expect(await fireEvent.paste(field(),{clipboardData:{files:[],types:['text/plain']}})).toBe(true)
  expect(invoke).not.toHaveBeenCalled()
  invoke.mockResolvedValueOnce({path:'C:\\saved\\clip.mov'})
  await view.component.dropFiles(['C:\\clip.mov'])
  await screen.findByLabelText('Preview clip.mov')
  await view.component.flush()
})

it('shows the four permission modes and previews managed limits', async () => {
  render(Composer, {...props, identity:{permissionBlocks:{full:'Managed policy disallows this choice.'}}})
  await fireEvent.click(screen.getByLabelText('Model A, Medium'))
  await fireEvent.click(screen.getByLabelText('Permissions: Auto-accept edits'))
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(4)
  const full = screen.getByRole('menuitemradio',{name:'Full access'}) as HTMLButtonElement
  expect(full.disabled).toBe(true)
  expect(full.getAttribute('title')).toContain('Managed policy')
  expect((screen.getByRole('menuitemradio',{name:'Auto'}) as HTMLButtonElement).disabled).toBe(false)
  expect(invoke).not.toHaveBeenCalled()
})

it('sends with the selected permission', async () => {
  const view = render(Composer, props)
  invoke.mockResolvedValueOnce({...thread,permission:'auto'})
  await fireEvent.click(screen.getByLabelText('Model A, Medium'))
  await fireEvent.click(screen.getByLabelText('Permissions: Auto-accept edits'))
  await fireEvent.click(screen.getByRole('menuitemradio',{name:'Auto'}))
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('session','update',{threadId:'t1',permission:'auto'}))
  await view.rerender({thread:{...thread,permission:'auto'}})
  await type('Outline a migration')
  await fireEvent.keyDown(field(), { key:'Enter' })
  await waitFor(() => expect(sends()[0]?.[2]).toMatchObject({permission:'auto'}))
})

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

const accelerated = {
  ...props.models[0], defaultServiceTier:'priority',
  serviceTiers:[{id:'priority', name:'Fast', description:'Faster responses with increased usage'}],
}

it('requires an explicit speed choice, saves its wire ID and blocks stale paid settings', async () => {
  const view = render(Composer,{...props,models:[accelerated],thread:{...thread,draft:'Check'}})
  await fireEvent.click(screen.getByLabelText('Model A, Medium'))
  expect(screen.getByRole('radio',{name:'Standard'}).getAttribute('aria-checked')).toBe('true')
  expect(screen.getByTitle(accelerated.serviceTiers[0].description)).toBeTruthy()
  const saved = {...thread,model:'model-a',effort:'medium',serviceTier:'priority'}
  invoke.mockResolvedValueOnce(saved)
  await fireEvent.click(screen.getByRole('radio',{name:'Fast'}))
  expect(invoke).toHaveBeenCalledWith('session','update',{threadId:'t1',model:'model-a',effort:'medium',serviceTier:'priority'})
  await view.rerender({thread:saved,models:props.models})
  expect(await screen.findByRole('alert')).toHaveProperty('textContent',expect.stringContaining('saved speed'))
  await fireEvent.keyDown(field(),{key:'Enter'})
  expect(sends()).toHaveLength(0)
  await view.rerender({models:[accelerated]})
  await fireEvent.keyDown(field(),{key:'Enter'})
  await waitFor(()=>expect(sends()[0]?.[2]).toMatchObject({serviceTier:'priority',effort:'medium'}))
})

it('changes the next queued model and effort without reconfiguring the live turn', async () => {
  const model = {...props.models[0], model:'model-b',displayName:'Model B',defaultReasoningEffort:'low',
    supportedReasoningEfforts:[{reasoningEffort:'low',description:'Quick'}, {reasoningEffort:'high',description:'Thorough'}]}
  render(Composer,{...props,models:[accelerated,model],thread:{...thread,status:'running',turnId:'x',permission:'supervised',serviceTier:'priority'}})
  await fireEvent.click(screen.getByLabelText('Model A, Medium, Fast'))
  expect(screen.getByRole('radio',{name:'Fast'}).getAttribute('aria-checked')).toBe('true')
  await fireEvent.click(screen.getByRole('option',{name:'Model B'}))
  expect(screen.queryByLabelText('Speed')).toBeNull()
  expect(screen.getByLabelText('Reasoning effort').textContent).toContain('Low')
  await fireEvent.click(screen.getByRole('radio',{name:'High'}))
  expect(invoke).not.toHaveBeenCalled()
  expect(screen.getAllByLabelText('Permissions: Supervised').every(el => (el as HTMLButtonElement).disabled)).toBe(true)
  await type('Queued prompt')
  await fireEvent.keyDown(field(),{key:'Enter',ctrlKey:true})
  await waitFor(()=>expect(sends()[0]?.[2]).toMatchObject({mode:'queue',permission:'supervised',model:'model-b',effort:'high',serviceTier:'default'}))
})

it('keeps the full workspace path available without filling the footer', async () => {
  const cwd = 'C:\\Projects\\Platform\\Zero\\'
  const view = render(Composer,{ ...props, thread:{...thread,cwd} })
  expect(screen.getByTitle(cwd).textContent?.trim()).toBe('Zero')
  expect(screen.getByLabelText(cwd)).toBe(screen.getByTitle(cwd))
  await view.rerender({thread:{...thread,cwd:'D:\\'}})
  expect(screen.getByTitle('D:\\').textContent?.trim()).toBe('D:\\')
})

it('shows pending text before the draft write and preserves a follow-up across acceptance', async () => {
  let finish!: (v:unknown)=>void
  invoke.mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve}))
  const showPending = vi.fn()
  const view = render(Composer,{...props,showPending})
  await type('First')
  const send = view.component.submit()
  await tick()
  expect(showPending).toHaveBeenCalledWith(thread.id,expect.objectContaining({text:'First'}))
  expect(field().value).toBe('')
  expect(sends()).toHaveLength(0)
  await type('Second')
  await fireEvent.keyDown(field(),{key:'Enter'})
  finish({...thread,revision:4})
  await send
  expect(sends()).toHaveLength(1)
  expect(sends()[0][2]).toMatchObject({text:'First',operationId:showPending.mock.calls[0][1].operationId})
  expect(field().value).toBe('Second')
  expect(invoke).toHaveBeenLastCalledWith('session','draft',expect.objectContaining({text:'Second'}))
})

it('restores both the original and newly typed text on late rejection',async()=>{
  let reject!: (err:Error)=>void
  invoke.mockImplementationOnce(()=>new Promise((_,fail)=>{reject=fail}))
  const view = render(Composer,{...props,thread:{...thread,draft:'First'}})
  const send = view.component.submit()
  await tick()
  await type('More')
  reject(new Error('Failed'))
  await send
  await view.component.flush()
  expect(field().value).toBe('First\n\nMore')
  expect(sends()).toHaveLength(1)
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
  await fireEvent.click(screen.getByLabelText('Steer message'))
  await waitFor(() => expect(sends()).toHaveLength(1))
  expect(sends()[0][2]).toMatchObject({ threadId:'t1', mode:'steer', turnId:'a' })
  expect(sends()[0][2]).not.toHaveProperty('serviceTier')
  await view.rerender({thread:{...thread,id:'t2',draft:'Another task'}})
  decline(new Error('Turn changed'))
  await waitFor(() => expect(notify).toHaveBeenCalledWith('Turn changed'))
  expect(field().value).toBe('Another task')
  await view.rerender({thread:{...active,turnId:'b'}})
  expect(field().value).toBe('Check scope')
  await fireEvent.keyDown(field(), {key:'Enter',ctrlKey:true})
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
  stashes.mockResolvedValueOnce([{id:'s1',text:'Add docs',attachments:['C:\\image.png','C:\\notes.txt']}])
  invoke.mockImplementation(async (_, action) => action==='draft' ? {...thread,revision:4} : null)
  const view = render(Composer,{...props,thread:{...thread,draft:'Check tests',attachments:['C:\\image.png']}})
  await fireEvent.click(await screen.findByLabelText('Stashed prompts: 1. Open stash.'))
  await fireEvent.click(screen.getByLabelText('Restore stashed prompt: Add docs'))
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('session','deleteStash',{threadId:'t1',id:'s1'}))
  expect(field().value).toBe('Check tests\n\nAdd docs')
  await view.component.flush()
  expect(invoke).toHaveBeenCalledWith('session','draft', {
    threadId:'t1', revision:3, text:'Check tests\n\nAdd docs', attachments:['C:\\image.png','C:\\notes.txt'],
  })
})

it('changes only the selected queue entry and requires an explicit resume after a pause', async () => {
  const queued = {threadId:'t1',text:'Second task',attachments:[],paused:true,id:'q2'}
  invoke.mockResolvedValue(null)
  render(Composer,{...props,models:[accelerated],queue:[queued],thread:{...thread,draft:'keep this',serviceTier:'priority'}})
  await fireEvent.keyDown(field(),{key:'ArrowUp',altKey:true})
  await waitFor(()=>expect(field().value).toBe('Second task'))
  await type('Review only')
  await fireEvent.click(screen.getByLabelText('Update queued message'))
  expect(invoke).toHaveBeenCalledExactlyOnceWith('session','queue',expect.objectContaining({
    threadId:'t1',id:'q2',op:'replace',serviceTier:'default',text:'Review only',attachments:[],originalText:'Second task'
  }))
  await waitFor(()=>expect(field().value).toBe('keep this'))
  await fireEvent.click(screen.getByText('Send now'))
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
  await fireEvent.click(screen.getByLabelText('Stop generation'))
  await screen.findByLabelText('Stopping')
  await view.component.stop()
  expect(invoke).toHaveBeenCalledExactlyOnceWith('session','stop',{threadId:'t1',runId:'run'})
  resolve()
  await waitFor(() => expect(refresh).toHaveBeenCalled())
})

it('steers the saved queue ID into a specific running turn without replacing the current draft',async()=>{
  const queued = {threadId:'t1',text:'Second task',attachments:[],paused:false,id:'q2'}
  render(Composer,{...props,thread:{...thread,draft:'Still typing',status:'running',turnId:'turn'},queue:[queued]})
  await fireEvent.click(screen.getByText('Send now'))
  await waitFor(()=>expect(refresh).toHaveBeenCalled())
  expect(sends().map(([, , payload])=>payload)).toEqual([{threadId:'t1',mode:'steer',turnId:'turn',queueId:'q2'}])
  expect(field().value).toBe('Still typing')
})

it('stashes with Ctrl+S and restores the sole entry on empty Ctrl+S', async () => {
  invoke.mockImplementation(async (_, action, payload) => {
    if (action === 'stash') return {id:'s1',text:payload?.text,attachments:[]}
    if (action === 'draft') return {...thread,revision:Number(payload?.revision)+1}
    return null
  })
  render(Composer,{...props,thread:{...thread,draft:'  keep indentation  '}})
  await fireEvent.keyDown(field(),{key:'s',ctrlKey:true})
  await waitFor(()=>expect(field().value).toBe(''))
  await fireEvent.keyDown(field(),{key:'s',ctrlKey:true})
  await waitFor(()=>expect(field().value).toBe('  keep indentation'))
  await waitFor(()=>expect(screen.queryByText('Stash')).toBeNull())
})

it('counts UTF-16 units and refuses a 101st attachment', async () => {
  const view = render(Composer,{...props,thread:{...thread,draft:'😀'.repeat(60001)}})
  expect((screen.getByLabelText('Submit message') as HTMLButtonElement).disabled).toBe(true)
  await type('😀'.repeat(60000))
  expect((screen.getByLabelText('Submit message') as HTMLButtonElement).disabled).toBe(false)
  await view.component.dropFiles(Array.from({length:101},(_,i)=>String(i)))
  expect(notify).toHaveBeenCalledWith('Attach up to 100 files per message.')
  await view.component.flush()
  expect(invoke.mock.calls.some(([,action])=>action==='attach')).toBe(false)
})
