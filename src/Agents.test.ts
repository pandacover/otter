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
const anchor=document.createElement('button')
beforeEach(()=>{
  document.body.append(anchor)
  vi.mocked(on).mockImplementation(async (_,handler)=>{receive=handler;return ()=>{}})
})
afterEach(()=>{cleanup();anchor.remove();vi.resetAllMocks()})

it('scopes the flyout to the current thread and updates open agent details in place',async()=>{
  let row={...stub,result:''}
  vi.mocked(call).mockImplementation(async()=>({agents:[row]}))
  render(Agents,{props:{thread,cardOpen:false,anchor,counts:vi.fn()}})
  expect(call).toHaveBeenLastCalledWith('session','agents',{threadId:'chat',details:true})
  const task=await screen.findByText('inspect sources')
  const details=task.closest('details')!
  await fireEvent.click(task)
  expect(details.open).toBe(true)
  expect(screen.getByText('Running')).toBeTruthy()
  expect(screen.getByText('Newton · model · high')).toBeTruthy()
  row={...stub,status:'completed',result:'Verified outputs'}
  receive({threadId:'another'})
  await new Promise(r=>setTimeout(r,200))
  expect(screen.queryByText('Verified outputs')).toBeNull()
  receive({threadId:'chat'})
  expect(await screen.findByText('Verified outputs')).toBeTruthy()
  expect(details.open).toBe(true)
  expect(screen.getByText('Completed')).toBeTruthy()
  await fireEvent.keyDown(document,{key:'Escape'})
  expect(screen.queryByText('Verified outputs')).toBeNull()
})

it('discards results that arrive after switching chats',async()=>{
  let pending!:(rows:unknown)=>void
  vi.mocked(call).mockImplementation(async(_,__,p)=>p?.details ? new Promise(resolve=>pending=resolve) : {agents:[]})
  const counts = vi.fn()
  const app=render(Agents,{props:{thread,cardOpen:false,anchor,counts}})
  await app.rerender({thread:{...thread,id:'another'},anchor:undefined,cardOpen:true})
  pending({agents:[stub]})
  await waitFor(()=>expect(screen.queryByRole('group')).toBeNull())
  expect(screen.queryByText('inspect sources')).toBeNull()
  expect(counts).not.toHaveBeenCalledWith(1,1,false)
})
