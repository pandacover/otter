// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, render, waitFor, fireEvent } from '@testing-library/svelte'
import Timeline from '../Timeline.svelte'
import { positions } from './history'
import type { Thread } from '../session'

const ipc = vi.hoisted(() => ({ call: vi.fn(), on: vi.fn() }))
vi.mock('../bridge', () => ipc)

const thread: Thread = {
  id:'thread', projectId:'project', title:'Project', cwd:'C:/work', status:'completed',
  runId:'run', readOnly:false, pinned:false, archived:false, updated:0, draft:'', attachments:[], revision:0,
}
const row = (seq:number) => ({
  id:String(seq), threadId:thread.id, runId:'run', seq, role:'assistant', text:'Line '+seq,
})
const props = {thread, notify:vi.fn(), revision:1, preview:vi.fn(), refresh:vi.fn(), requests:[]}
let resize:()=>void
beforeEach(()=>{
  vi.stubGlobal('ResizeObserver',class {
    constructor(callback:()=>void){resize = callback}
    observe(){} disconnect(){}
  })
  ipc.on.mockResolvedValue(()=>{})
})
afterEach(()=>{
  cleanup()
  positions.clear()
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

it('backfills short folded views without evicting the final answer or losing live follow',async()=>{
  ipc.call.mockImplementation(async (_service,_action,{before=251,limit})=>({
    messages:Array.from({length:limit},(_,i)=>row(before-limit+i)),hasMore:before>limit+1,
  }))
  const view = render(Timeline,{props})
  await view.findByText('Line 250')
  const viewport=view.getByRole('region',{name:'Conversation'})
  Object.defineProperties(viewport,{scrollHeight:{value:400},clientHeight:{value:400}})
  resize()
  await waitFor(()=>expect(ipc.call).toHaveBeenCalledTimes(4))
  resize()
  expect(view.getByText('Line 250')).toBeTruthy()
  expect(view.queryByText('Jump to latest')).toBeNull()
  expect(ipc.call).toHaveBeenCalledTimes(4)
  await fireEvent.keyDown(viewport,{key:'PageUp'})
  await view.findByText('Jump to latest')
  expect(ipc.call).toHaveBeenCalledTimes(5)
})

it('keeps previous checkpoint links mounted during status refresh and skips usage-only reads',async()=>{
  let queries=0
  ipc.call.mockImplementation(async (_service,action)=>{
    if(action==='history')return {messages:[row(1)],hasMore:false}
    if(action==='summaries'){
      if(++queries===1)return [{runId:'run',id:1,count:1,complete:true}]
      return new Promise(()=>{})
    }
  })
  const reviewTurn=vi.fn()
  const view=render(Timeline,{props:{...props,reviewTurn}})
  const link=await view.findByText('1 file changed during turn')
  await view.rerender({...props,reviewTurn,thread:{...thread,updated:22}})
  expect(queries).toBe(1)
  await view.rerender({...props,reviewTurn,thread:{...thread,runId:'next',status:'running' as const}})
  expect(queries).toBe(2)
  expect(link.isConnected).toBe(true)
})

it('does not write scrollTop for an unchanged layout at the bottom',async()=>{
  ipc.call.mockResolvedValue({messages:[row(1)],hasMore:false})
  const view=render(Timeline,{props})
  await view.findByText('Line 1')
  const viewport=view.getByRole('region',{name:'Conversation'})
  const move=vi.fn()
  Object.defineProperties(viewport,{
    scrollHeight:{value:800},clientHeight:{value:400},
    scrollTop:{get:()=>399.6,set:move},
  })
  resize()
  expect(move).not.toHaveBeenCalled()
})
