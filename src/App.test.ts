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
const field = () => screen.getByLabelText('Message Codex') as HTMLTextAreaElement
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
      case 'orchestration':
        return {paused:false,jobs:[]}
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
      case 'runs':
        return []
      case 'branchAt':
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

it('shows peer files without blocking a different task in the checkout', async () => {
  state.connected=true
  state.account='fixture'
  state.models=[{model:'test',displayName:'Test',isDefault:true,defaultReasoningEffort:'',supportedReasoningEfforts:[]}]
  state.threads=[{...sample,readOnly:false,writers:[{id:'other',title:'Update settings',paths:['config.toml'],commandActive:true}],draft:'Check this file'}]
  render(App)
  await fireEvent.click(await screen.findByRole('button',{name:/Sharing with Update settings.*config.toml/}))
  expect(await screen.findByText('Command running')).toBeTruthy()
  const before = actions('snapshot').length
  session({kind:'writerActivity',seq:1,threadId:'other',paths:['src/lib.rs'],commandActive:false})
  await screen.findByText('src/lib.rs')
  expect(screen.getByText('Task active')).toBeTruthy()
  session({kind:'writerActivity',seq:2,threadId:'other',paths:['src/lib.rs'],commandActive:true})
  await screen.findByText('Command running')
  expect(actions('snapshot')).toHaveLength(before)
  expect((screen.getByRole('button',{name:'Send message'}) as HTMLButtonElement).disabled).toBe(false)
  state.threads[0].writers=undefined
  session({kind:'changed',seq:3,threadId:'other'})
  await waitFor(()=>expect(screen.queryByText(/Sharing with/)).toBeNull())
  expect(field().value).toBe('Check this file')
})

it.each([
  ['Edit from here','edit'],
  ['Edit and revert from here','editRevert'],
  ['Revert to here','revert'],
])('previews and confirms %s on the original thread', async (name, mode) => {
  const base = ipc.getMockImplementation()!
  const files = mode !== 'edit'
  const edit = mode !== 'revert'
  state.threads=[{...sample, readOnly:false, draft:edit ? '' : 'Unsent'}]
  ipc.mockImplementation(async (service, action, p) => {
    if(action !== 'rewind') return base(service,action,p)
    if(p?.preview) return {turns:2,paths:files?['new.ts']:[],deleted:files?['new.ts']:[],token:'preview-1',excluded:1}
    state.threads[0]={...state.threads[0],status:'idle',draft:edit?'Original question':'Unsent',revision:1}
    return {...state.threads[0],recovery:files?'backup':null}
  })
  render(App)
  await fireEvent.click(await screen.findByLabelText('Message actions'))
  await fireEvent.click(screen.getByRole('menuitem',{name}))
  await screen.findByText(files ? 'new.ts' : /files will stay/)
  expect(actions('rewind').map(c=>c[2])).toEqual([{threadId:'a',messageId:'m',revision:0,mode,preview:true}])
  if(files) {
    expect(screen.getByText('Delete')).toBeTruthy()
    expect(screen.getByText(/outside checkpoint coverage/)).toBeTruthy()
  }
  await fireEvent.click(screen.getByRole('button',{name}))
  await waitFor(()=>expect(screen.queryByRole('dialog')).toBeNull())
  expect(actions('rewind')[1][2]).toEqual({threadId:'a',messageId:'m',revision:0,mode,token:'preview-1'})
  expect(actions('branchAt')).toHaveLength(0)
  expect(field().value).toBe(edit ? 'Original question' : 'Unsent')
  expect(screen.queryAllByTestId('message')).toHaveLength(0)
  if(files) expect(screen.getByText('Show backup')).toBeTruthy()
})

it('keeps a live unsent draft when editing a previous turn', async () => {
  render(App)
  await screen.findByText('Original question')
  await input('Keep this draft')
  await fireEvent.click(screen.getByLabelText('Message actions'))
  await fireEvent.click(screen.getByRole('menuitem',{name:'Edit from here'}))
  await screen.findByText(/Stash or clear/)
  expect(actions('rewind')).toHaveLength(0)
  expect(field().value).toBe('Keep this draft')
})

it('forks through the chosen prompt without rewinding the parent or its draft', async () => {
  state.threads = [{...sample, draft:'Keep working here', nativeId:'existing'}]
  render(App)
  await fireEvent.click(await screen.findByLabelText('Message actions'))
  await fireEvent.click(screen.getByRole('menuitem',{name:'Fork from here'}))
  const back = await screen.findByText('Forked from Offline task')
  expect(actions('branchAt')[0][2]).toEqual({threadId:'a',messageId:'m',edit:false})
  expect(actions('rewind')).toHaveLength(0)
  expect(field().value).toBe('')
  await fireEvent.click(back)
  expect(field().value).toBe('Keep working here')
})

it('cancels a preview and never replays a failed restore', async () => {
  const base = ipc.getMockImplementation()!
  ipc.mockImplementation(async (service, action, p) => {
    if (action !== 'rewind') return base(service,action,p)
    if (p?.preview) return {turns:1,paths:['src/config.ts'],token:'preview',excluded:0}
    throw Error('File changed after preview')
  })
  state.threads=[{...sample,readOnly:false}]
  render(App)
  for (const confirm of [false,true]) {
    await fireEvent.click(await screen.findByLabelText('Message actions'))
    await fireEvent.click(screen.getByRole('menuitem',{name:'Edit and revert from here'}))
    await screen.findByText('src/config.ts')
    await fireEvent.click(screen.getByRole('button',{name:confirm ? 'Edit and revert from here' : 'Cancel'}))
    if (!confirm) expect(actions('rewind')).toHaveLength(1)
  }
  await screen.findByText('File changed after preview')
  expect(screen.queryByRole('button',{name:'Edit and revert from here'})).toBeNull()
  expect(actions('rewind').filter(c=>!c[2]?.preview)).toHaveLength(1)
  expect(screen.getByTestId('message').textContent).toContain('Original question')
  expect(field().value).toBe('')
})

it('keeps a completed conversation usable during checkpoint saving and surfaces a failed save', async () => {
  state.threads = [{ ...sample, readOnly:false, checkpointPending:true }]
  render(App)
  await screen.findByText('Saving checkpoint…')
  await screen.findByText('Original question')
  expect(screen.queryByLabelText('Stop run')).toBeNull()
  await input('Keep this draft')
  state.threads = [{ ...sample, readOnly:false, checkpointError:'Storage unavailable' }]
  session({kind:'changed',seq:1,threadId:sample.id})
  await screen.findByText('Storage unavailable')
  expect(screen.queryByText('Saving checkpoint…')).toBeNull()
  expect(field().value).toBe('Keep this draft')
})

it('loads thread details on demand, opens the installed editor and keeps delegation read-only', async () => {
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
  await fireEvent.click(trigger)
  await fireEvent.click(screen.getByRole('menuitem',{name:'Task specialists'}))
  await fireEvent.click(await screen.findByText('New specialist'))
  expect((screen.getByLabelText('Allow edits') as HTMLInputElement).checked).toBe(false)
  expect(actions('orchestration').every(c=>c[2]?.action==='list')).toBe(true)
})

it.each(['sunset','observatory'])('shows %s only until the first turn',async background=>{
  localStorage.setItem('zero.prefs',JSON.stringify({background}))
  state.threads=[{...sample,status:'idle'}]
  render(App)
  const art=()=>document.querySelector('main .landscape,main .illustrated')
  await waitFor(()=>expect(art()).toBeTruthy())
  state.threads=[sample]
  session({kind:'changed',seq:1,threadId:sample.id})
  await screen.findByText('Original question')
  expect(art()).toBeNull()
})

it('keeps thread details open during editing and restores the card after subagent review',async()=>{
  render(App)
  await screen.findByText('Original question')
  expect(document.querySelector('main .landscape,main .illustrated')).toBeNull()
  const trigger = screen.getByLabelText('Thread details')
  await fireEvent.click(trigger)
  await screen.findByText('Git worktree')
  await fireEvent.pointerDown(field())
  field().focus()
  await input('My draft')
  expect(trigger.getAttribute('aria-expanded')).toBe('true')
  await fireEvent.click(screen.getByLabelText('Compare branch'))
  await fireEvent.input(screen.getByLabelText('Search refs'),{target:{value:'origin'}})
  await screen.findByText('origin/main')
  expect(screen.queryByText('main')).toBeNull()
  await fireEvent.keyDown(document,{key:'Escape'})
  await fireEvent.click(screen.getByLabelText('Open subagents in panel'))
  await screen.findByLabelText('Refresh subagents')
  expect(trigger.getAttribute('aria-expanded')).toBe('false')
  await fireEvent.click(screen.getByLabelText('Close panel'))
  expect(trigger.getAttribute('aria-expanded')).toBe('true')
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
  await fireEvent.click(screen.getByText('Saved changes'))
  expect(field().value).toBe('')
  await fireEvent.click(screen.getAllByTestId('thread-row')[0])
  await waitFor(() => expect(field().value).toBe('Finish this later'))
  expect(screen.getAllByTestId('thread-row')).toHaveLength(2)
  expect(screen.getByText('Saved changes')).toBeTruthy()
  expect(actions('delete')).toHaveLength(0)
})

it('browses threads and projects separately in search before typing', async () => {
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByLabelText('Search'))
  const results = await screen.findByTestId('search-results')
  await fireEvent.click(screen.getByRole('button', { name: 'Threads' }))
  expect(results.textContent).toContain('Offline task')
  await fireEvent.click(screen.getByRole('button', { name: 'Projects' }))
  expect(results.textContent).toContain(project.cwd)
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

it('navigates settings vertically and cancels a picker without closing the dialog', async () => {
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  const codex = screen.getByRole('tab', { name: 'Codex', selected: true })
  await fireEvent.keyDown(codex, { key: 'ArrowDown' })
  expect(document.activeElement).toBe(screen.getByRole('tab', { name: 'Workspace', selected: true }))
  const theme = screen.getByRole('combobox', { name: 'Appearance' })
  await fireEvent.click(theme)
  await fireEvent.keyDown(theme, { key: 'End' })
  await fireEvent.keyDown(theme, { key: 'Escape' })
  expect(screen.queryByRole('listbox')).toBeNull()
  expect(theme.textContent).toContain('Use system')
  await fireEvent.keyDown(theme, { key: 'd' })
  await fireEvent.keyDown(theme, { key: 'Enter' })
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

it('adds a scratch folder to the unbound draft without sending anything', async () => {
  state = { ...initial }
  render(App)
  await input('Keep my work')
  await fireEvent.click(screen.getByText('Start a scratch task'))
  await fireEvent.input(screen.getByLabelText('Scratch folder name'), { target: { value: 'Example' } })
  await fireEvent.click(screen.getByText('Create folder'))
  await screen.findByLabelText('Model')
  expect(field().value).toBe('Keep my work')
  expect(actions('project')[0][2]).toEqual({ scratch: true, name: 'Example' })
  shell(false)
  await waitFor(() => expect(actions('close')).toHaveLength(1))
  expect(actions('draft')[0][2]).toMatchObject({ threadId: 'b', text: 'Keep my work' })
  expect(actions('close')[0][2]).toEqual({ mode: 'quit' })
  expect(actions('send')).toHaveLength(0)
})

it('runs search from the keyboard and requests a surrounding page at the selected message', async () => {
  render(App)
  await screen.findByText('Original question')
  await fireEvent.keyDown(field(), { key: 'k', ctrlKey: true })
  const search = screen.getByTestId('search-input')
  await fireEvent.input(search, { target: { value: 'question' } })
  await screen.findByText('Search match')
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
  await screen.findByText('Queue paused')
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
  await fireEvent.click(screen.getByText('Fork'))
  await fireEvent.click(screen.getByText('Create task'))
  const origin = await screen.findByText('Forked from Offline task')
  expect(actions('fork')[0][2]).toMatchObject({ threadId: 'a', readOnly: true })
  expect(field().value).toBe('')
  await fireEvent.click(origin)
  expect(field().value).toBe('Parent draft')
  expect(actions('send')).toHaveLength(0)
})

it('requires a positive goal budget and explicit start, then shows the backend goal', async () => {
  state.threads = [{ ...sample, nativeId: 'existing' }]
  state.connected = true
  state.account = 'Fixture'
  render(App)
  await screen.findByText('Original question')
  await fireEvent.click(screen.getByLabelText('Thread details'))
  await fireEvent.click(screen.getByLabelText('Activity'))
  await fireEvent.click(screen.getByText('Set goal'))
  await fireEvent.input(screen.getByLabelText('Objective'), { target: { value: 'Pass checks' } })
  const budget = screen.getByLabelText('Token budget')
  await fireEvent.input(budget, { target: { value: '0' } })
  const start = screen.getByText('Start goal') as HTMLButtonElement
  expect(start.disabled).toBe(true)
  await fireEvent.input(budget, { target: { value: '4000' } })
  expect(actions('goal')).toHaveLength(0)
  await fireEvent.click(start)
  await screen.findByText('Pass checks')
  expect(actions('goal')[0][2]).toEqual({
    threadId: 'a',
    op: 'set',
    objective: 'Pass checks',
    tokenBudget: 4000,
  })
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
  expect(bindingError(keys, 'search', 'Ctrl+N')).toContain('new task')
  expect(bindingError(keys, 'send', 'Shift+Enter')).toBeTruthy()
  expect(bindingError(keys, 'send', 'Ctrl+Enter')).toBe('')
})

it('copies the selected local or Codex thread ID from task management', async () => {
  state.threads = [{ ...sample, nativeId: 'native-session' }]
  const writeText = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  render(App)
  for (const [name, id] of [['Copy thread ID', sample.id], ['Copy Codex thread ID', 'native-session']]) {
    await fireEvent.click(await screen.findByLabelText('Manage current task'))
    expect(screen.getByRole('menu')).toBeTruthy()
    expect(screen.queryByRole('dialog')).toBeNull()
    await fireEvent.click(screen.getByLabelText(name))
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(id))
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
  const start = screen.getByLabelText('Start task in Demo')
  await fireEvent.click(start)
  await fireEvent.click(start)
  expect(actions('create')).toHaveLength(0)
  await input('My new draft')
  await waitFor(()=>expect(screen.getAllByTestId('thread-row')).toHaveLength(3))
  expect(screen.getByLabelText('Manage My new draft')).toBeTruthy()
  expect(screen.getByLabelText('Manage Keep me')).toBeTruthy()
  await fireEvent.click(start)
  expect(field().value).toBe('')
  await fireEvent.click(screen.getAllByTestId('thread-row')[1])
  expect(field().value).toBe('My new draft')
  expect(actions('delete')).toHaveLength(0)
})

it('opens project actions at the row and renames only on request', async () => {
  render(App)
  const trigger = await screen.findByLabelText('Manage project Demo')
  await fireEvent.click(trigger)
  expect(screen.queryByLabelText('Name')).toBeNull()
  await fireEvent.click(screen.getByRole('menuitem',{name:'Rename…'}))
  expect(screen.queryByRole('dialog')).toBeNull()
  const name = screen.getByLabelText('Name')
  expect(document.activeElement).toBe(name)
  await fireEvent.keyDown(name,{key:'Escape'})
  expect(screen.queryByLabelText('Name')).toBeNull()
  expect(actions('updateProject')).toHaveLength(0)
})

it('keeps pending requests visible through filters, hidden projects and a closed sidebar',async()=>{
  state.threads.push({...sample,id:'b',title:'Waiting task',status:'waiting'})
  state.requests=[{threadId:'b',requestId:'r',method:'item/commandExecution/requestApproval',
    params:{command:'git status'},decisions:['decline']}]
  render(App)
  const pending = await screen.findByLabelText('Review pending requests (1)')
  await fireEvent.click(screen.getByLabelText('Filter tasks'))
  await fireEvent.click(screen.getByRole('option',{name:'Pinned tasks'}))
  expect(screen.queryByText('Waiting task')).toBeNull()
  await fireEvent.click(screen.getByLabelText('Hide sidebar'))
  await fireEvent.click(pending)
  await screen.findByText('git status')
  state.requests=[]
  session({kind:'changed',seq:6})
  await waitFor(()=>expect(screen.queryByLabelText('Review pending requests (1)')).toBeNull())
})

it('hides and restores a project without deleting tasks or losing access to pending work', async()=>{
  state.threads=[{...sample,status:'waiting'}]
  state.requests=[{threadId:sample.id,requestId:'r',method:'item/commandExecution/requestApproval',
    params:{command:'git status'},decisions:['decline']}]
  render(App)
  await fireEvent.click(await screen.findByLabelText('Manage project Demo'))
  await fireEvent.click(screen.getByRole('menuitem',{name:'Hide project'}))
  expect(screen.queryByTestId('thread-row')).toBeNull()
  expect(screen.getByLabelText('Review pending requests (1)')).toBeTruthy()
  await fireEvent.click(screen.getByText('Hidden projects (1)'))
  await fireEvent.click(screen.getByRole('button',{name:/Demo\s*Show/}))
  expect(screen.getByTestId('thread-row')).toBeTruthy()
  expect(actions('delete')).toHaveLength(0)
})
