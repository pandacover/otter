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
  localStorage.clear()
  ipc.on.mockResolvedValue(vi.fn())
  ipc.call.mockImplementation(async (_,action) => ({
    status: {head:'a',branch:'main',changes:[]},
    branchRefs: [],
    validate: {stale:[]},
    history: [{id:1,started:'2026-01-01',complete:false}],
    turn: {complete:false,rows:[{path:'file.ts',kind:'M',liveHash:'current'}]},
    read: {text:'first\nsecond\nthird',revision:'revision'},
    diff: {head:'a',revision:'diff-id',text:'@@ -1 +1 @@\n-old\n+new'},
    compareRevision:{baseId:'abc',headId:'def',rows:[{path:'file.ts',kind:'M'}]},
  } as Record<string,unknown>)[action])
})
afterEach(() => {
  cleanup()
  chooseEditor('notepad')
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

it('shows the latest turn and marks live differences without exposing restore or retention controls', async () => {
  const view = render(GitPanel,{props:{...props,checkpoint:{...props,id:1}}})
  await view.findByText(/Later edits may be included/)
  expect(view.getByRole('combobox',{name:'Diff scope: Latest turn'})).toBeTruthy()
  expect(view.queryByText(/coverage|checkpoints|restore/i)).toBeNull()
  expect(view.queryByRole('button',{name:'Restore'})).toBeNull()
  await waitFor(()=>expect(ipc.call).toHaveBeenCalledWith('git','diff',expect.objectContaining({
    path:'file.ts',id:1,mode:'live',liveHash:'current'
  })))
})

it('coalesces repository events without reopening collapsed diffs',async()=>{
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
  await fireEvent.click(await view.findByRole('combobox',{name:'Diff scope: Changes'}))
  await fireEvent.click(await view.findByRole('option',{name:'Commits'}))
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

it('switches layouts, reveals files from the tree and hides test paths',async()=>{
  ipc.call.mockImplementation(async (_,action) => {
    if (action==='status') return {head:'a',branch:'main',changes:[
      {path:'src/a.ts',unstaged:'M'},{path:'src/a.test.ts',unstaged:'M'}
    ]}
    if (action==='diff') return {text:'@@ -1 +1 @@\n-before\n+after'}
    return []
  })
  const view = render(GitPanel,{props:{...props,threadId:'layout'}})
  const button = (name:string)=>view.getByRole('button',{name})
  await view.findByTitle('src/a.ts')
  await fireEvent.click(button('Split diff view'))
  expect(button('Split diff view').getAttribute('aria-pressed')).toBe('true')
  await waitFor(()=>expect(view.container.querySelectorAll('.code.split')).toHaveLength(2))
  await fireEvent.click(button('Hide test files'))
  expect(view.queryByTitle('src/a.test.ts')).toBeNull()
  await fireEvent.click(button('Collapse all files'))
  await fireEvent.click(button('Show file tree'))
  await fireEvent.click(button('a.ts'))
  expect(button('Collapse src/a.ts').getAttribute('aria-expanded')).toBe('true')
})

it('validates a line comment against the same immutable branch comparison',async()=>{
  const checkpoint={...props,threadId:'branch',reference:'release'}
  const view = render(GitPanel,{props:{...props,threadId:'branch',checkpoint}})
  await fireEvent.click(await view.findByRole('button',{name:'Comment on line 1'}))
  await fireEvent.input(await view.findByRole('textbox',{name:'Review comment'}),{target:{value:'Check this'}})
  await fireEvent.click(view.getByRole('button',{name:'Add comment'}))
  await fireEvent.click(view.getByRole('button',{name:'Add to chat'}))
  await waitFor(()=>expect(props.compose).toHaveBeenCalledWith(expect.stringContaining('Check this')))
  expect(ipc.call).toHaveBeenCalledWith('git','validate',expect.objectContaining({
    comments:[expect.objectContaining({path:'file.ts',mode:'branch',baseId:'abc',headId:'def',revision:'diff-id',range:'1'})]
  }))
})

it('uses a preview token when staging a file from the commit menu',async()=>{
  ipc.call.mockImplementation(async (_,action) => {
    if (action==='status') return {head:'a',branch:'main',changes:[{path:'a.ts',unstaged:'M'}]}
    if (action==='stagePreview') return {path:'a.ts',token:'preview-token'}
    if (action==='stage') return {}
    if (action==='diff') return {text:''}
    return []
  })
  const view = render(GitPanel,{props:{...props,threadId:'stage'}})
  await fireEvent.click(await view.findByRole('button',{name:'Git actions'}))
  await fireEvent.click(view.getByRole('menuitem',{name:'Commit'}))
  await fireEvent.click(await view.findByRole('button',{name:'Stage'}))
  await fireEvent.click(await view.findByRole('button',{name:'Stage file'}))
  expect(ipc.call).toHaveBeenCalledWith('git','stage',expect.objectContaining({path:'a.ts',token:'preview-token'}))
})
