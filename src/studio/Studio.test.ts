// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { tick } from 'svelte'
import { invoke } from '@tauri-apps/api/core'
import { call, on } from '../bridge'
import type { Reply, Scene } from './scene'
import Studio from './Studio.svelte'

vi.mock('../bridge',()=>({call:vi.fn(),on:vi.fn()}))
vi.mock('@tauri-apps/api/core',()=>({invoke:vi.fn()}))
const view=vi.hoisted(()=>({
  load:vi.fn(),destroy:vi.fn(),update:vi.fn(),canPlay:vi.fn(()=>true),seek:vi.fn(),
  director:vi.fn(),deltas:vi.fn(),shader:vi.fn(),presence:vi.fn(),
  capture:vi.fn(()=>'data:image/png;base64,c2NlbmU='),annotationPicker:vi.fn(()=>vi.fn())
}))
vi.mock('./viewport.mjs',()=>({viewport:()=>view}))

const scene:Scene={
  session:'s',ticket:'shot',file:'Model.blend',scene:'Main',phase:'online',revision:'1',snapshot:'first',
  version:'5.3',headless:true,busy:false,mode:'OBJECT',frame:18,start:10,end:19,playback:{start:10,end:19,fps:20},
  uid:4,active:'Jacket',selected:['Jacket'],material:null,
  objects:[{uid:4,name:'Jacket',type:'MESH',vertices:94,bones:0,modifiers:[],materials:[]}]
}
const collab={live:true,guests:[],protected:[],epoch:'access'}
function open(initial:Reply=scene) {
  const off=vi.fn(), status=vi.fn<()=>Promise<Reply>>()
    .mockResolvedValue({phase:'unchanged'}).mockResolvedValueOnce(initial)
  let changed!:(event:{threadId:string})=>void
  vi.mocked(on).mockImplementation(async (_service,handler)=>{changed=handler;return off})
  vi.mocked(call).mockImplementation(async (_service,op)=>{
    if(op==='status')return status()
    if(op==='memory')return {memory:'',revision:'1',pinRevision:'1',pins:[]}
    return null
  })
  vi.mocked(invoke).mockResolvedValue(new ArrayBuffer(16))
  const props={threadId:'t',cwd:'C:/Studio',busy:false,archived:false,owner:vi.fn(),close:vi.fn(),choose:vi.fn(),
    notify:vi.fn(),compose:vi.fn(),attach:vi.fn(),follow:vi.fn(),feedback:vi.fn()}
  const result=render(Studio,props)
  function publish(reply:Reply) {
    status.mockResolvedValueOnce(reply)
    changed({threadId:'t'})
  }
  return {...result,...props,publish,off,status}
}
afterEach(()=>{
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.clearAllMocks()
})

it('keeps playing the visible clip during a GLB swap and commits the latest local scrub',async()=>{
  const {publish}=open()
  const play=await screen.findByLabelText('Play animation')
  const canvas=screen.getByLabelText(/Animation viewport/)
  const slider=screen.getByLabelText('Animation frame') as HTMLInputElement
  const callbacks:FrameRequestCallback[]=[]
  vi.spyOn(window,'requestAnimationFrame').mockImplementation(cb=>callbacks.push(cb))
  vi.spyOn(performance,'now').mockReturnValue(100)
  await fireEvent.click(play)
  let finish!:()=>void
  view.load.mockImplementationOnce(()=>new Promise<void>(resolve=>finish=resolve))
  publish({phase:'patch',base:'1',revision:'2',busy:true,collab,fields:{snapshot:'second'}})
  await waitFor(()=>expect(view.load).toHaveBeenCalledTimes(2))

  expect(screen.getByLabelText('Animation frame')).toBe(slider)
  expect(screen.getByLabelText('Pause animation')).toBe(play)
  expect((screen.getByLabelText('Annotate viewport') as HTMLButtonElement).disabled).toBe(false)
  callbacks.shift()!(150)
  expect(view.seek).toHaveBeenLastCalledWith(19)
  callbacks.shift()!(200)
  expect(view.seek).toHaveBeenLastCalledWith(10)
  await fireEvent.input(slider,{target:{value:'13'}})
  view.seek.mockClear()
  finish()
  await waitFor(()=>expect(view.seek).toHaveBeenLastCalledWith(13))
  expect(screen.getByLabelText(/Animation viewport/)).toBe(canvas)
  expect(screen.getByLabelText('Play animation')).toBe(play)
  await fireEvent.keyDown(canvas,{key:'ArrowRight'})
  expect(slider.value).toBe('14')
  expect(call).not.toHaveBeenCalledWith('studio','frame',expect.anything())
})

it('drops superseded decodes, applies patches to their own GLB and rejoins the latest director frame',async()=>{
  const {publish}=open()
  const slider=await screen.findByLabelText('Animation frame') as HTMLInputElement
  await fireEvent.click(screen.getByLabelText('Pause live follow'))
  let finish!:()=>void
  view.load.mockImplementationOnce(()=>new Promise<void>(resolve=>finish=resolve))
  publish({...scene,snapshot:'second',revision:'2'})
  await waitFor(()=>expect(view.load).toHaveBeenCalledTimes(2))
  const valid=view.load.mock.calls[1][4]
  const directorView={frame:12,actor:'t',name:'Jacket',angle:'front'}
  const deltas=[{uid:4,name:'Jacket',location:[1,2,3],rotation:[0,0,0],scale:[1,1,1]}] as Scene['deltas']
  publish({phase:'patch',base:'2',revision:'3',busy:false,collab,fields:{snapshot:'third',directorView,deltas}})
  await waitFor(()=>expect(valid()).toBe(false))
  expect(view.deltas).not.toHaveBeenCalled()
  finish()
  await waitFor(()=>expect(view.deltas).toHaveBeenCalledWith(deltas))
  expect(invoke).toHaveBeenLastCalledWith('studio_preview',{threadId:'t',session:'s',snapshot:'third'})
  expect(slider.value).toBe('18')
  expect(view.director).toHaveBeenLastCalledWith(null)
  await fireEvent.click(screen.getByLabelText('Rejoin live'))
  expect(view.director).toHaveBeenLastCalledWith(directorView)
  expect(slider.value).toBe('12')
  publish({phase:'patch',base:'3',revision:'4',busy:false,collab,fields:{directorView:{...directorView,frame:15}}})
  await waitFor(()=>expect(slider.value).toBe('15'))
  expect(view.load).toHaveBeenCalledTimes(3)
})

it('delivers a frozen drawing with its original frame and retry ID after a newer preview arrives',async()=>{
  // jsdom has no image decoder, 2D renderer or pointer capture. Use the real
  // Markup controls and submit flow with just those browser APIs substituted.
  vi.stubGlobal('Image',class {
    naturalWidth=300
    naturalHeight=200
    onload?:()=>void
    set src(_value:string){queueMicrotask(()=>this.onload?.())}
  })
  vi.spyOn(HTMLCanvasElement.prototype,'getContext').mockReturnValue({
    drawImage:vi.fn(),beginPath:vi.fn(),arc:vi.fn(),fill:vi.fn(),stroke:vi.fn(),fillText:vi.fn()
  } as unknown as CanvasRenderingContext2D)
  const png='data:image/png;base64,bWFyaw=='
  vi.spyOn(HTMLCanvasElement.prototype,'toDataURL').mockReturnValue(png)
  const {publish,feedback,attach,compose}=open({...scene,source:'project'})
  await screen.findByLabelText('Animation frame')
  let finish!:(data:ArrayBuffer)=>void
  vi.mocked(invoke).mockImplementationOnce(()=>new Promise<ArrayBuffer>(resolve=>finish=resolve))
  publish({...scene,source:'project',snapshot:'second',revision:'2',frame:11})
  await waitFor(()=>expect(invoke).toHaveBeenCalledTimes(2))
  await fireEvent.click(screen.getByLabelText('Annotate viewport'))
  const sheet=screen.getByLabelText('Mark the captured viewport')
  sheet.setPointerCapture=vi.fn()
  sheet.hasPointerCapture=()=>true
  sheet.getBoundingClientRect=()=>new DOMRect(0,0,300,200)
  const point={pointerId:1,button:0,clientX:150,clientY:100}
  await fireEvent.pointerDown(sheet,point)
  await fireEvent.pointerUp(sheet,point)
  await fireEvent.input(screen.getByLabelText('Annotation instructions'),{target:{value:'Soften this fold'}})
  finish(new ArrayBuffer(16))
  await waitFor(()=>expect(view.seek).toHaveBeenLastCalledWith(11))
  feedback.mockRejectedValueOnce(Error('Try again'))
  await fireEvent.click(screen.getByText('Send feedback'))
  await screen.findByText(/Try again/)
  await fireEvent.click(screen.getByText('Send feedback'))
  await waitFor(()=>expect(screen.queryByLabelText('Annotation instructions')).toBeNull())
  expect(feedback).toHaveBeenCalledTimes(2)
  expect(feedback.mock.calls[1]).toEqual(feedback.mock.calls[0])
  expect(feedback).toHaveBeenCalledWith(expect.stringMatching(/frame 18[\s\S]*Soften this fold/),png,expect.any(String))
  expect(call).not.toHaveBeenCalledWith('studio','savePins',expect.anything())
  expect(attach).not.toHaveBeenCalled()
  expect(compose).not.toHaveBeenCalled()
})

it('waits for an agent session and keeps the canvas during recovery, even with a reused snapshot name',async()=>{
  const {publish,unmount,off}=open({phase:'offline'})
  await screen.findByText('Open model')
  expect(on).toHaveBeenCalledWith('studio-changed',expect.any(Function))
  publish(scene)
  const canvas=await screen.findByLabelText(/Animation viewport/)
  publish({phase:'lost',session:'s',error:'Blender closed'})
  await screen.findByText('Recovering…')
  expect(screen.getByLabelText(/Animation viewport/)).toBe(canvas)
  publish({...scene,session:'recovered'})
  await waitFor(()=>expect(view.load).toHaveBeenCalledTimes(2))
  expect(invoke).toHaveBeenLastCalledWith('studio_preview',{threadId:'t',session:'recovered',snapshot:'first'})
  expect(call).not.toHaveBeenCalledWith('studio','background',expect.anything())
  unmount()
  await tick()
  expect(view.destroy).toHaveBeenCalledOnce()
  expect(off).toHaveBeenCalledOnce()
})
