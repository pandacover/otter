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
      case 'snapshot':
        return structuredClone(state)
      case 'history':
        return {
          messages: [
            { id: 'm', role: 'user', text: 'Original question', seq: 14, threadId: payload?.threadId },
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
  await screen.findByLabelText('Permission scope')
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
