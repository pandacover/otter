// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte'
import { tick } from 'svelte'
import Composer from '../Composer.svelte'
import { call } from '../bridge'
import type { Thread } from '../session'

vi.mock('../bridge', () => ({ call:vi.fn(), on:vi.fn() }))
const ipc=vi.mocked(call)
const thread:Thread = { id:'a',projectId:'p',title:'Task',cwd:'C:\\demo',draft:'',revision:0,
  attachments:[],status:'completed',runId:'r1',turnId:'t1',readOnly:false,pinned:false,archived:false,updated:1 }
function mount(overrides:Partial<Thread>={}) {
  return render(Composer,{thread:{...thread,...overrides}, models:[{model:'test',displayName:'Test',isDefault:true,
    defaultReasoningEffort:'low',supportedReasoningEfforts:[]}],queue:[],notify:vi.fn(),refresh:vi.fn(),
    revision:1,choose:vi.fn(),ensure:async()=>thread,accountReady:true,suggest:true,connect:vi.fn(),
    sendKey:'Enter',stopKey:'Ctrl+Escape'})
}
const field=()=>screen.getByLabelText('Message Codex') as HTMLTextAreaElement
const hint=()=>screen.queryByRole('button',{name:/Accept suggestion/})
async function settle() {
  await tick()
  await vi.advanceTimersByTimeAsync(400)
  await tick()
}
beforeEach(()=>{
  localStorage.clear()
  vi.useFakeTimers()
  vi.spyOn(document,'hasFocus').mockReturnValue(true)
  vi.spyOn(document,'hidden','get').mockReturnValue(false)
  ipc.mockReset().mockImplementation(async (_,action)=>action==='suggest'?'Review the changes':{revision:1})
})
afterEach(()=>{cleanup(); vi.useRealTimers(); vi.restoreAllMocks()})

it('keeps the preview outside the draft until explicit acceptance and never sends it',async()=>{
  mount()
  await settle()
  expect(hint()).toBeTruthy()
  expect(field().value).toBe('')
  expect(ipc.mock.calls.map(x=>x[1])).toEqual(['suggest'])
  await fireEvent.input(field(),{target:{value:'Review'}})
  expect(hint()).toBeTruthy()
  await fireEvent.keyDown(field(),{key:'Tab',shiftKey:true})
  await fireEvent.keyDown(field(),{key:'Tab',isComposing:true})
  expect(field().value).toBe('Review')
  await fireEvent.keyDown(field(),{key:'Tab'})
  expect(field().value).toBe('Review the changes')
  expect(hint()).toBeNull()
  expect(ipc.mock.calls.some(x=>x[1]==='send')).toBe(false)
})
it('reuses each thread’s suggestion after unrelated input and navigation',async()=>{
  ipc.mockImplementation(async (_,action,payload)=>action==='suggest'
    ? (payload as {threadId:string}).threadId==='a'?'Review the changes':'Run tests'
    : {revision:1})
  const view=mount()
  await settle()
  await fireEvent.input(field(),{target:{value:'Something else'}})
  expect(hint()).toBeNull()
  await view.rerender({thread:{...thread,id:'b',turnId:'t2',runId:'r2'}})
  await settle()
  expect(hint()?.title).toContain('Run tests')
  await view.rerender({thread})
  expect(field().value).toBe('Something else')
  await fireEvent.input(field(),{target:{value:'Review'}})
  expect(hint()?.title).toContain('Review the changes')
  await fireEvent.input(field(),{target:{value:''}})
  await settle()
  expect(hint()?.title).toContain('Review the changes')
  expect(ipc.mock.calls.filter(x=>x[1]==='suggest')).toHaveLength(2)
})
it('restores a cached suggestion alongside a saved draft after restart',async()=>{
  mount()
  await settle()
  cleanup()
  mount({draft:'Review'})
  await settle()
  expect(field().value).toBe('Review')
  expect(hint()?.title).toContain('Review the changes')
  await fireEvent.input(field(),{target:{value:''}})
  await settle()
  expect(hint()).toBeTruthy()
  expect(ipc.mock.calls.filter(x=>x[1]==='suggest')).toHaveLength(1)
})

it.each(['Tab','ArrowRight','click'])('retains the same suggestion after accepting via %s, clearing and restarting',async key=>{
  const view=mount()
  await settle()
  if (key==='click') await fireEvent.click(hint()!)
  else await fireEvent.keyDown(field(),{key})
  expect(field().value).toBe('Review the changes')
  expect(hint()).toBeNull()
  await fireEvent.input(field(),{target:{value:''}})
  expect(hint()?.title).toContain('Review the changes')
  await fireEvent.keyDown(field(),{key:'Escape'})
  await view.rerender({thread:{...thread,updated:2}})
  expect(hint()).toBeTruthy()
  cleanup()
  mount()
  await settle()
  expect(hint()?.title).toContain('Review the changes')
  expect(ipc.mock.calls.filter(x=>x[1]==='suggest')).toHaveLength(1)
})

it('ignores an earlier run after restart',async()=>{
  mount()
  await settle()
  cleanup()
  ipc.mockResolvedValue('Run tests')
  mount({runId:'r2',turnId:'t2'})
  await settle()
  expect(hint()?.title).toContain('Run tests')
})

it('retires the previous suggestion as soon as a new turn starts',async()=>{
  const view=mount()
  await settle()
  await view.rerender({thread:{...thread,status:'running',runId:'r2'}})
  expect(hint()).toBeNull()
  ipc.mockResolvedValue('Run tests')
  await view.rerender({thread:{...thread,runId:'r2',turnId:'t2'}})
  expect(hint()).toBeNull()
  await settle()
  expect(hint()?.title).toContain('Run tests')
})
it('skips busy threads, drafts, attachments, hidden windows and disabled suggestions',async()=>{
  const view=mount({status:'running'})
  await settle()
  await view.rerender({thread:{...thread,draft:'',attachments:['a.png'],id:'b'}})
  await settle()
  await view.rerender({thread:{...thread,draft:'keep',id:'c'}})
  await settle()
  await view.rerender({thread,suggest:false})
  await settle()
  vi.spyOn(document,'hasFocus').mockReturnValue(false)
  window.dispatchEvent(new Event('blur'))
  await view.rerender({suggest:true})
  await settle()
  expect(ipc).not.toHaveBeenCalled()
})
it('cancels an in-flight sample on input and ignores its late reply',async()=>{
  let done!:(s:string)=>void
  ipc.mockImplementationOnce(()=>new Promise(resolve=>done=resolve))
  mount()
  await settle()
  await fireEvent.input(field(),{target:{value:'My own prompt'}})
  expect(ipc).toHaveBeenCalledWith('session','cancelSuggestion',{threadId:'a',runId:'r1'})
  done('stale')
  await tick()
  expect(hint()).toBeNull()
  expect(field().value).toBe('My own prompt')
  await fireEvent.input(field(),{target:{value:''}})
  await settle()
  expect(hint()?.title).toContain('Review the changes')
})
it('prevents a reply for an old thread from replacing a newer suggestion',async()=>{
  let done!:(s:string)=>void
  ipc.mockImplementationOnce(()=>new Promise(resolve=>done=resolve))
  const view=mount()
  await settle()
  await view.rerender({thread:{...thread,id:'b',turnId:'t2',runId:'r2'}})
  await settle()
  done('stale')
  await tick()
  await fireEvent.click(hint()!)
  expect(field().value).toBe('Review the changes')
})
