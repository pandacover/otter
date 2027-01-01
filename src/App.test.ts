// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { tick } from 'svelte'
import App from './App.svelte'
import { Workspace } from './workspace.svelte'
import { call, on } from './bridge'
import { initial, bindingError, keys, preferences, type Snapshot, type Thread, type SessionEvent } from './session'

vi.mock('./bridge', () => ({ call: vi.fn(), on: vi.fn() }))
vi.mock('lucide-svelte', async () => {
  const icon = (await import('lucide-svelte/icons/arrow-up')).default
  return new Proxy({} as Record<string, typeof icon>, {
    has: () => true,
    get: (_, key) => (key === 'then' ? undefined : icon),
  })
})
const ipc = vi.mocked(call)
const handlers = new Map<string, Set<(e: unknown) => void>>()
const emit = (name: string, event: unknown) => handlers.get(name)?.forEach((f) => f(event))
const session = (event: SessionEvent) => emit('session', event)
const shell = (busy: boolean) => emit('shell', { kind: 'close', busy })
const project = { name: 'Demo', id: 'p', cwd: 'C:\\fixtures\\demo' }
const sample: Thread = {
  id: 'a',
  projectId: 'p',
  title: 'Offline task',
  status: 'completed',
  cwd: project.cwd,
  draft: '',
  attachments: [],
  readOnly: true,
  revision: 0,
  pinned: false,
  archived: false,
  updated: 1,
}
let state: Snapshot, bench: string | undefined
const actions = (name: string) => ipc.mock.calls.filter(([, a]) => a === name)
const field = () => screen.getByTestId('composer-editor') as HTMLTextAreaElement
const input = (text: string) => fireEvent.input(field(), { target: { value: text } })
beforeEach(() => {
  vi.clearAllMocks()
  localStorage.clear()
  handlers.clear()
  bench = undefined
  state = { ...initial, projects: [project], threads: [sample], activeId: sample.id }
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true
  }
  HTMLDialogElement.prototype.close = function () {
    this.open = false
  }
  HTMLElement.prototype.scrollIntoView = () => {}
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.mocked(on).mockImplementation(async (name, cb) => {
    if (!handlers.has(name)) handlers.set(name, new Set())
    handlers.get(name)!.add(cb)
    return () => handlers.get(name)?.delete(cb)
  })
  ipc.mockImplementation(async (_, action, payload) => {
    switch (action) {
      case 'ready':
        return { bench }
      case 'branchRefs':
        return ['feature','main','origin/main']
      case 'threadSummary':
        return { host:'Windows PC', editors:['zed'], checkout:'Git worktree', branch:'feature', base:'origin/main', added:41, removed:6 }
      case 'agents':
        return {agents:[]}
      case 'editProject':
        return null
      case 'snapshot':
        return structuredClone(state)
      case 'history':
        return {
          messages: [
            { id: 'm', role: 'user', text: 'Original question', seq: 14, runId:'r', threadId: payload?.threadId },
          ],
          hasMore: false,
        }
      case 'search':
        return [{ projectId: 'p', threadId: 'a', title: 'Search match', seq: 14, text: 'Original question' }]
      case 'draft':
        return { ...sample, revision: Number(payload?.revision) + 1 }
      case 'project':
        return project
      case 'create': {
        const next = { ...sample, id: 'b', status: 'idle' as const, title: 'Scratch task' }
        state.threads = [next, ...state.threads]
        return next
      }
      case 'stashes':
      case 'runs':
        return []
      case 'fork': {
        const fork = {
          ...sample,
          id: 'fork',
          title: 'Forked task',
          parentId: sample.id,
          forkTurnId: 'first-turn',
          nativeId: 'new',
          status: 'idle' as const,
        }
        state.threads = [fork, ...state.threads]
        return fork
      }
      case 'goal': {
        state.threads = [
          {
            ...sample,
            goal: {
              status: 'active',
              objective: String(payload?.objective),
              tokenBudget: Number(payload?.tokenBudget),
            },
          },
        ]
        return state.threads[0].goal
      }
      case 'select':
      case 'close':
      case 'notify':
      case 'connect':
      case 'version':
        return null
      default:
        throw Error('Unexpected operation ' + action)
    }
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

it.each([['Revert files too','editRevert'],['Revert and keep changes','edit']])('restores the original prompt with %s',async(label,mode)=>{
  const base=ipc.getMockImplementation()!
  state.threads=[{...sample,readOnly:false}]
  ipc.mockImplementation(async(service,action,p)=>{
    if(action!=='rewind') return base(service,action,p)
    if(p?.preview) return {token:'snapshot-'+p.mode}
    state.threads[0]={...state.threads[0],status:'idle',draft:'Original question',revision:1}
    return state.threads[0]
  })
  render(App)
  await fireEvent.click(await screen.findByLabelText('Edit from here'))
  const confirm = await screen.findByRole('button',{name:label}) as HTMLButtonElement
  await waitFor(()=>expect(confirm.disabled).toBe(false))
  await fireEvent.click(confirm)
  await waitFor(()=>expect(screen.queryByRole('dialog')).toBeNull())
  expect(actions('rewind').at(-1)?.[2]).toEqual({threadId:'a',messageId:'m',revision:0,mode,token:'snapshot-'+mode})
  expect(field().value).toBe('Original question')
  expect(screen.queryAllByTestId('message')).toHaveLength(0)
})

it('retains a draft and leaves files alone when editing a previous turn is blocked',async()=>{
  render(App)
  await screen.findByText('Original question')
  await input('Keep this draft')
  await fireEvent.click(screen.getByLabelText('Edit from here'))
  await screen.findByText(/Stash or clear/)
  expect(actions('rewind')).toHaveLength(0)
  expect(field().value).toBe('Keep this draft')
})

it('does not replay a failed file restore',async()=>{
  const base=ipc.getMockImplementation()!
  ipc.mockImplementation(async(service,action,p)=>{
    if(action!=='rewind') return base(service,action,p)
    if(p?.preview) return {token:'test'}
    throw Error('File changed after preview')
  })
  render(App)
  await fireEvent.click(await screen.findByLabelText('Edit from here'))
  const button=await screen.findByText('Revert files too') as HTMLButtonElement
  await waitFor(()=>expect(button.disabled).toBe(false))
  await fireEvent.click(button)
  await screen.findByText('File changed after preview')
  expect(button.disabled).toBe(true)
  expect(actions('rewind').filter(c=>!c[2]?.preview)).toHaveLength(1)
  expect(screen.getByText('Original question')).toBeTruthy()
})

it('keeps a completed conversation usable during checkpoint saving and surfaces a failed save', async () => {
  state.threads = [{ ...sample, readOnly:false, checkpointPending:true }]
  render(App)
  await screen.findByText('Original question')
  expect(screen.queryByLabelText('Stop generation')).toBeNull()
  await input('Keep this draft')
  state.threads = [{ ...sample, readOnly:false, checkpointError:'Storage unavailable' }]
  session({kind:'changed',seq:1,threadId:sample.id})
  await screen.findByText('Storage unavailable')
  expect(field().value).toBe('Keep this draft')
})

it('loads thread details on demand and opens the installed editor', async () => {
  state.threads = [{...sample,readOnly:false}]
  render(App)
  const trigger = await screen.findByLabelText('Thread details')
  expect(actions('threadSummary')).toHaveLength(0)
  await fireEvent.keyDown(trigger,{key:'ArrowDown'})
  await screen.findByText('Git worktree')
  expect(actions('threadSummary')).toEqual([['git','threadSummary',{cwd:project.cwd}]])
  expect(screen.getByText('vs origin/main')).toBeTruthy()
  expect(screen.getByText('+41')).toBeTruthy()
  await fireEvent.click(screen.getByLabelText('Choose editor'))
  expect(screen.getByRole('menuitem',{name:'File Explorer'})).toBeTruthy()
  await fireEvent.keyDown(document,{key:'Escape'})
  expect(document.activeElement).toBe(screen.getByLabelText('Choose editor'))
  await fireEvent.keyDown(document,{key:'Escape'})
  expect(document.activeElement).toBe(trigger)
  await fireEvent.click(trigger)
  await fireEvent.click(await screen.findByText('Open in Zed'))
  expect(actions('editProject')).toEqual([['shell','editProject',{threadId:sample.id,editor:'zed'}]])
})

it('keeps the workspace running when closing to the tray is enabled',async()=>{
  localStorage.setItem('zero.prefs',JSON.stringify({keepRunningInTray:true}))
  render(App)
  await screen.findByText('Original question')
  shell(false)
  await waitFor(()=>expect(actions('close')).toEqual([['shell','close',{mode:'tray'}]]))
})

it('dismisses thread details on outside interaction without losing the draft',async()=>{
  render(App)
  await screen.findByText('Original question')
  expect(document.querySelector('main .landscape,main .illustrated')).toBeNull()
  const trigger = screen.getByLabelText('Thread details')
  await fireEvent.click(trigger)
  await screen.findByText('Git worktree')
  await fireEvent.pointerDown(field())
  field().focus()
  await input('My draft')
  expect(trigger.getAttribute('aria-expanded')).toBe('false')
  await fireEvent.click(trigger)
  await fireEvent.click(screen.getByLabelText('Compare branch'))
  await fireEvent.input(screen.getByLabelText('Search refs'),{target:{value:'origin'}})
  await screen.findByText('origin/main')
  expect(screen.queryByText('main')).toBeNull()
  await fireEvent.keyDown(document,{key:'Escape'})
  await fireEvent.click(screen.getByLabelText('Toggle subagents panel'))
  await fireEvent.click(await screen.findByLabelText('Close panel'))
  expect(field().value).toBe('My draft')
})

it('keeps navigation and thread details available when toggling the changes panel', async () => {
  render(App)
  await screen.findByText('Original question')
  const left = screen.getByLabelText('Hide sidebar')
  const right = screen.getByLabelText('Thread details')
  for (const expanded of [false, true]) {
    await fireEvent.click(left)
    expect(screen.getByLabelText(expanded ? 'Hide sidebar' : 'Show sidebar')).toBe(left)
    expect(!!screen.queryByRole('navigation')).toBe(expanded)
  }
  for (const expanded of [true, false]) {
    await fireEvent.click(right)
    await fireEvent.click(screen.getByRole('menuitem',{name:'Changes and files'}))
    expect(screen.getByLabelText('Thread details')).toBe(right)
    expect(!!screen.queryByLabelText('Close panel')).toBe(expanded)
    expect(right.closest('[inert]')).toBeNull()
  }
})

it('switches from the project tree without losing the draft', async () => {
  state.threads = [sample, { ...sample, id: 'b', title: 'Second task', preview: 'Saved changes' }]
  render(App)
  await screen.findByText('Original question')
  await input('Finish this later')
  await fireEvent.click(screen.getByText('Second task'))
  expect(field().value).toBe('')
  await fireEvent.click(screen.getAllByTestId('thread-row')[0])
  await waitFor(() => expect(field().value).toBe('Finish this later'))
  expect(screen.getAllByTestId('thread-row')).toHaveLength(2)
  expect(screen.getByText('Second task')).toBeTruthy()
  expect(actions('delete')).toHaveLength(0)
})

it('browses threads and projects separately in search before typing', async () => {
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByLabelText('Search'))
  const results = await screen.findByTestId('search-results')
  expect(results.textContent).toContain('Offline task')
  await fireEvent.click(screen.getByText('New thread in...'))
  expect(results.textContent).toContain(project.name)
  expect(results.textContent).not.toContain('Offline task')
})

it('coalesces rapid navigation and persists the final selection before close', async () => {
  vi.useFakeTimers()
  try {
    const workspace = new Workspace(preferences(), vi.fn())
    workspace.data = { ...state, threads: [sample, { ...sample, id: 'b' }] }
    workspace.select('b')
    workspace.select('a')
    await vi.advanceTimersByTimeAsync(250)
    expect(actions('select')).toHaveLength(0)
    expect(workspace.active).toBe('a')
    await vi.advanceTimersByTimeAsync(150)
    expect(actions('select')).toEqual([['session', 'select', { threadId: 'a' }]])
    workspace.select('b')
    await workspace.flushSelection()
    await vi.advanceTimersByTimeAsync(500)
    expect(actions('select')).toHaveLength(2)
    expect(actions('select')[1][2]).toEqual({ threadId: 'b' })
  } finally {
    vi.useRealTimers()
  }
})

it('paints a usable offline workspace and suppresses benchmark reconnection', async () => {
  bench = 'C'
  state.threads = [{ ...sample, nativeId: 'saved' }]
  render(App)
  await screen.findByText('Original question')
  await waitFor(() => expect(actions('ready')).toHaveLength(1))
  expect(document.activeElement).toBe(field())
  expect(actions('connect')).toHaveLength(0)
  expect(actions('send')).toHaveLength(0)
})

it('navigates searchable settings and changes appearance', async()=>{
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByRole('button',{name:'Settings'}))
  await fireEvent.click(screen.getByText('Appearance'))
  await fireEvent.click(screen.getByLabelText('Use dark mode'))
  expect(document.documentElement.dataset.theme).toBe('dark')
  expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy()
})

it('reconnects a previous account only after ready and never replays history', async () => {
  state.threads = [{ ...sample, nativeId: 'saved' }]
  render(App)
  await waitFor(() => expect(actions('connect')).toHaveLength(1))
  const list = ipc.mock.calls.map(([, action]) => action)
  expect(list.indexOf('ready')).toBeLessThan(list.indexOf('connect'))
  expect(actions('send')).toHaveLength(0)
})

it('starts without a project in one click and sends no prompt',async()=>{
  state = {...initial,threads:[],projects:[]}
  render(App)
  await screen.findByText('What should we work on?')
  await fireEvent.click(screen.getByText('Start without a project'))
  await waitFor(()=>expect(actions('project')[0][2]).toEqual({scratch:true,name:'No project'}))
  await waitFor(()=>expect(actions('create')).toHaveLength(1))
  expect(actions('send')).toHaveLength(0)
})

it('runs search from the keyboard and requests a surrounding page at the selected message', async () => {
  render(App)
  await screen.findByText('Original question')
  await fireEvent.keyDown(field(), { key: 'k', ctrlKey: true })
  const search = screen.getByTestId('search-input')
  await fireEvent.input(search, { target: { value: 'question' } })
  await waitFor(()=>expect(screen.getByTestId('search-results').textContent).toContain('Original question'))
  expect(screen.getByTestId('search-results').dataset.query).toBe('question')
  await fireEvent.keyDown(search, { key: 'Enter' })
  await waitFor(() =>
    expect(actions('history').find(([, , p]) => p?.around === 14)?.[2]).toMatchObject({
      threadId: 'a',
      around: 14,
    }),
  )
})

it('prompts before closing a busy window and shows a single sidebar row', async () => {
  state.threads = [{ ...sample, status: 'stopped' }]
  state.queue = [{ id: 'q', threadId: 'a', text: 'Later', attachments: [], paused: true }]
  render(App)
  await screen.findByText('Send now')
  expect(screen.getAllByTestId('thread-row')).toHaveLength(1)
  shell(true)
  await tick()
  expect(actions('close')).toHaveLength(0)
  await fireEvent.click(screen.getByText('Keep running'))
  await waitFor(() => expect(actions('close')).toEqual([['shell', 'close', { mode: 'tray' }]]))
})

it('reloads history on a gap and sends one private notification per terminal transition', async () => {
  vi.spyOn(document, 'hasFocus').mockReturnValue(false)
  state.threads = [{ ...sample, status: 'running' }]
  render(App)
  await screen.findByText('Original question')
  const count = actions('history').length
  state.threads = [sample]
  session({ kind: 'changed', seq: 6 })
  await waitFor(() => expect(actions('history').length).toBeGreaterThan(count))
  session({ kind: 'changed', seq: 7 })
  await tick()
  expect(actions('notify')).toEqual([
    ['shell', 'notify', { title: 'Zero', body: 'A task finished.', threadId: 'a' }],
  ])
})

it('forks with read-only access and preserves the original draft and fork point', async () => {
  state.threads = [{ ...sample, nativeId: 'existing' }]
  state.connected = true
  state.account = 'Fixture'
  render(App)
  await screen.findByText('Original question')
  await input('Parent draft')
  await fireEvent.click(screen.getByLabelText('Thread details'))
  await fireEvent.click(screen.getByLabelText('Activity'))
  await fireEvent.click(screen.getByText('Fork thread'))
  const origin = await screen.findByText('Forked from Offline task')
  expect(actions('fork')[0][2]).toMatchObject({ threadId: 'a', readOnly: true })
  expect(field().value).toBe('')
  await fireEvent.click(origin)
  expect(field().value).toBe('Parent draft')
  expect(actions('send')).toHaveLength(0)
})

it('starts a goal from the composer without requiring a budget', async () => {
  state.threads=[{...sample,nativeId:'existing',readOnly:false}]
  state.connected=true
  state.account='fixture'
  state.models=[{model:'test',displayName:'Test',isDefault:true,defaultReasoningEffort:'',supportedReasoningEfforts:[]}]
  render(App)
  await screen.findByText('Original question')
  await input('/goal Pass checks')
  expect(actions('goal')).toHaveLength(0)
  await fireEvent.keyDown(field(),{key:'Enter'})
  await screen.findByText('Pass checks')
  expect(actions('goal')[0][2]).toEqual({threadId:'a',op:'set',objective:'Pass checks'})
  expect(actions('send')).toHaveLength(0)
})

it('warns before losing an unassigned draft after opening a saved task', async () => {
  state.activeId = undefined
  render(App)
  await input('Unsaved thought')
  await fireEvent.click(await screen.findByTestId('thread-row'))
  await screen.findByText('Original question')
  shell(false)
  await fireEvent.click(await screen.findByText('Cancel'))
  expect(actions('close')[0][2]).toEqual({ mode: 'cancel' })
  expect(field().value).toBe('Unsaved thought')
})

it('reserves newline and prevents overlapping keyboard commands', () => {
  expect(bindingError(keys, 'search', 'Ctrl+N')).toContain('new thread')
  expect(bindingError(keys, 'send', 'Shift+Enter')).toBeTruthy()
  expect(bindingError(keys, 'send', 'Ctrl+Enter')).toBe('')
})

it('copies the selected thread ID from Copy other', async () => {
  state.threads = [{ ...sample, nativeId: 'native-session' }]
  const writeText = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  render(App)
  {
    await fireEvent.click(await screen.findByLabelText('Manage current thread'))
    expect(screen.getByRole('menu')).toBeTruthy()
    expect(screen.queryByRole('dialog')).toBeNull()
    await fireEvent.click(screen.getByText('Copy other'))
    await fireEvent.click(screen.getByText('Thread ID'))
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(sample.id))
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull())
  }
})

it('reuses an empty project thread and keeps drafts accessible across navigation', async () => {
  state.permissionDefaults = {'':'readOnly'}
  const blank = {...sample, title:'New task', status:'idle' as const, placeholder:true}
  state.threads = [sample, {...blank,id:'b'}, {...blank,id:'c'}, {...blank,id:'d',draft:'Keep me'}]
  render(App)
  await screen.findByText('Original question')
  expect(screen.getAllByTestId('thread-row')).toHaveLength(2)
  const start = screen.getByLabelText('New thread')
  await fireEvent.click(start)
  await fireEvent.click(start)
  expect(actions('create')).toHaveLength(0)
  await input('My new draft')
  await waitFor(()=>expect(screen.getAllByTestId('thread-row')).toHaveLength(3))
  expect(screen.getByText('My new draft')).toBeTruthy()
  expect(screen.getByText('Keep me')).toBeTruthy()
  await fireEvent.click(start)
  expect(field().value).toBe('')
  await fireEvent.click(screen.getByText('My new draft'))
  expect(field().value).toBe('My new draft')
  expect(actions('delete')).toHaveLength(0)
})

it('opens project settings without renaming until confirmed', async()=>{
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByLabelText('Projects'))
  await fireEvent.click(await screen.findByLabelText('Project settings for Demo'))
  await fireEvent.click(screen.getByRole('menuitem',{name:'Project settings'}))
  const name=screen.getByLabelText('Project name')
  expect(document.activeElement).toBe(name)
  await fireEvent.keyDown(name,{key:'Escape'})
  expect(screen.queryByLabelText('Project name')).toBeNull()
  expect(actions('updateProject')).toHaveLength(0)
})

it('keeps pending requests visible within the conversation while the sidebar is closed',async()=>{
  state.threads=[{...sample,status:'waiting'}]
  state.requests=[{threadId:sample.id,requestId:'r',method:'item/commandExecution/requestApproval',
    params:{command:'git status'},decisions:['decline']}]
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByLabelText('Hide sidebar'))
  expect(await screen.findByText('git status')).toBeTruthy()
  expect(actions('delete')).toHaveLength(0)
})
