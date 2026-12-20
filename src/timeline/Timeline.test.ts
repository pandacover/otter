// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte'
import Timeline from '../Timeline.svelte'
import type { PendingRequest, Thread } from '../session'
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

it('prevents automatic follow while reading earlier messages until the explicit latest jump', async () => {
  const view = render(Timeline, { props: props() })
  await view.findByText('Example 1')
  const viewport = view.getByRole('region', { name: 'Conversation' })
  await waitFor(() => expect(viewport.getAttribute('aria-busy')).toBe('false'))
  Object.defineProperties(viewport, { scrollHeight: { value: 1000 }, clientHeight: { value: 300 } })
  viewport.scrollTop = 200
  await fireEvent.scroll(viewport)
  ipc.on.mock.calls[0][1]({ kind: 'message', seq: 2, message: message(2) })
  await view.findByText('Newer messages')
  expect(viewport.scrollTop).toBe(200)
  expect(view.queryByText('Example 2')).toBeNull()
  ipc.call.mockResolvedValue({ messages: [message(1), message(2)], hasMore: false })
  await fireEvent.click(await view.findByText('Jump to latest'))
  await view.findByText('Example 2')
  await waitFor(() => expect(viewport.scrollTop).toBe(1000))
})
