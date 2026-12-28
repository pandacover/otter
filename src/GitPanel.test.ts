// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte'
import GitPanel from './GitPanel.svelte'
import { workspaceLine } from './timeline/files'
import { chooseEditor } from './editor.svelte'

const ipc = vi.hoisted(() => ({ call: vi.fn(), on: vi.fn() }))
vi.mock('./bridge', () => ipc)
vi.mock('lucide-svelte', async () => {
  const icon = (await import('lucide-svelte/icons/arrow-up')).default
  return new Proxy({} as Record<string, typeof icon>, {
    has: () => true,
    get: (_, key) => key === 'then' ? undefined : icon,
  })
})
const props = {threadId:'task',cwd:'C:\\workspace',busy:false,notify:vi.fn(),compose:vi.fn()}
beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  ipc.on.mockResolvedValue(vi.fn())
  ipc.call.mockImplementation(async (_,action) => ({
    status: {head:'a',branch:'main',changes:[]},
    history: [{id:1,started:'2026-01-01',complete:false}],
    turn: {complete:false,initial:[],rows:[{path:'file.ts',kind:'M',liveHash:'current'}],gaps:{}},
    read: {text:'first\nsecond\nthird',revision:'revision'},
    diff: {text:'@@ -1 +1 @@\n-old\n+new'},
    compareRevision:{baseId:'abc',headId:'def',rows:[{path:'file.ts',kind:'M'}]},
  } as Record<string,unknown>)[action])
})
afterEach(() => {
  cleanup()
  chooseEditor('notepad')
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

it('offers only a live comparison when the end snapshot is missing', async () => {
  const view = render(GitPanel,{props:{...props,checkpoint:{...props,id:1}}})
  await view.findByText(/No end snapshot/)
  expect(view.queryByRole('button',{name:'Restore'})).toBeNull()
  await waitFor(()=>expect(ipc.call).toHaveBeenCalledWith('git','diff',expect.objectContaining({
    path:'file.ts',id:1,mode:'live',liveHash:'current'
  })))
})

it('coalesces checkpoint events without reopening collapsed diffs',async()=>{
  ipc.call.mockImplementation(async (_,action) => action==='status'
    ? {head:'a',branch:'main',changes:[{path:'changed.ts',unstaged:'M'}]}
    : {text:'@@ -1 +1 @@\n-old\n+new'})
  const view = render(GitPanel,{props:{...props,threadId:'stable'}})
  const row = await view.findByTitle('changed.ts')
  await fireEvent.click(row)
  const emit = ipc.on.mock.calls[0][1]
  for (const action of ['before','after','after','after']) emit({cwd:props.cwd,action})
  await waitFor(()=>expect(ipc.call.mock.calls.filter(([,action])=>action==='status')).toHaveLength(2))
  expect(view.getByTitle('changed.ts')).toBe(row)
  expect(row.getAttribute('aria-expanded')).toBe('false')
})

it('loads a single commit into an immutable patch, excluding the working tree',async()=>{
  const view = render(GitPanel,{props:{...props,threadId:'commit'}})
  await fireEvent.click(await view.findByRole('combobox',{name:'Diff source'}))
  await fireEvent.click(await view.findByRole('option',{name:'Single commit'}))
  await waitFor(()=>expect(ipc.call).toHaveBeenCalledWith('git','diff',expect.objectContaining({
    mode:'commit',baseId:'abc',headId:'def'
  })))
  expect(view.queryByText('Restore')).toBeNull()
})

it('previews a linked line and opens that line in the selected editor',async()=>{
  chooseEditor('vscode')
  expect(workspaceLine('src/file.ts:2:4')).toBe(2)
  const file={path:'file.ts',line:workspaceLine('file.ts#L2')}
  const checkpoint={...props,threadId:'preview',file}
  const view=render(GitPanel,{props:{...props,threadId:'preview',checkpoint}})
  const mark=await view.findByText('second')
  expect(mark.closest('.marked')).toBeTruthy()
  await fireEvent.click(view.getByRole('button',{name:'File actions for file.ts'}))
  await fireEvent.click(view.getByRole('menuitem',{name:/Open in VS Code/}))
  expect(ipc.call).toHaveBeenCalledWith('shell','editFile',{cwd:props.cwd,editor:'vscode',path:'file.ts',line:2})
})
