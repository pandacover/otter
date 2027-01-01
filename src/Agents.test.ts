// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { call, on } from './bridge'
import Agents from './Agents.svelte'
import type { Thread } from './session'

vi.mock('./bridge',()=>({call:vi.fn(),on:vi.fn()}))
const thread={id:'chat',nativeId:'native',status:'running'} as Thread
const stub={id:'child',name:'/root/inspect_sources',nickname:'Newton',status:'running',model:'model',effort:'high'}
let receive:(e:unknown)=>void
beforeEach(()=>{
  vi.mocked(on).mockImplementation(async (_,handler)=>{receive=handler;return ()=>{}})
})
afterEach(()=>{cleanup();vi.resetAllMocks()})

it('scopes the panel to the current thread and updates open agent details in place',async()=>{
  let row={...stub,result:''}
  vi.mocked(call).mockImplementation(async()=>({agents:[row]}))
  render(Agents,{props:{thread,panel:true,counts:vi.fn()}})
  expect(call).toHaveBeenLastCalledWith('session','agents',{threadId:'chat',details:true})
  const task=await screen.findByText('inspect sources')
  await fireEvent.click(task)
  expect(screen.getByText('Running')).toBeTruthy()
  expect(screen.getByText('Newton · model · high')).toBeTruthy()
  row={...stub,status:'completed',result:'Verified outputs'}
  receive({threadId:'another'})
  await new Promise(r=>setTimeout(r,200))
  expect(screen.queryByText('Verified outputs')).toBeNull()
  receive({threadId:'chat'})
  expect(await screen.findByText('Verified outputs')).toBeTruthy()
  expect(screen.getByText('Completed')).toBeTruthy()
  await fireEvent.click(screen.getByLabelText('Back to subagents'))
  expect(screen.getByText('inspect sources')).toBeTruthy()
})

it('discards results that arrive after switching chats',async()=>{
  let pending!:(rows:unknown)=>void
  vi.mocked(call).mockImplementation(async(_,__,p)=>p?.details ? new Promise(resolve=>pending=resolve) : {agents:[]})
  const counts = vi.fn()
  const app=render(Agents,{props:{thread,panel:true,counts}})
  await app.rerender({thread:{...thread,id:'another'},panel:false,cardOpen:true})
  pending({agents:[stub]})
  await waitFor(()=>expect(screen.queryByText('Loading…')).toBeNull())
  expect(screen.queryByText('inspect sources')).toBeNull()
  expect(counts).not.toHaveBeenCalledWith(1,1,false)
})

it('shows running agents immediately and pages previous agents from six in steps of twelve',async()=>{
  const agents=Array.from({length:21},(_,i)=>({...stub,id:String(i),name:'Worker '+i,status:'completed',result:'Output '+i}))
  vi.mocked(call).mockResolvedValue({agents:[stub,...agents]})
  const openAgents=vi.fn()
  render(Agents,{props:{thread,cardOpen:true,openAgents}})
  await screen.findByText('inspect sources')
  expect(screen.queryByText('Worker 0')).toBeNull()
  await fireEvent.click(screen.getByText('Previous agents'))
  expect(call).toHaveBeenLastCalledWith('session','agents',{threadId:'chat',details:true})
  expect(screen.getByText('Worker 5')).toBeTruthy()
  expect(screen.queryByText('Worker 6')).toBeNull()
  await fireEvent.click(screen.getByText('Show 12 more'))
  await fireEvent.click(screen.getByText('Show 3 more'))
  const last=screen.getByText('Worker 20').closest('button')!
  await fireEvent.mouseEnter(last)
  expect(screen.getByRole('tooltip').textContent).toContain('Output 20')
  await fireEvent.click(last)
  expect(openAgents).toHaveBeenCalledWith('20')
  await fireEvent.click(screen.getByText('Previous agents'))
  expect(screen.queryByText('Worker 20')).toBeNull()
})
