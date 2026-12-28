// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { call } from '../bridge'
import { invoke } from '@tauri-apps/api/core'
import { matches, sceneContext, type Details, type Proposal, type Scene } from './scene'
import Studio from './Studio.svelte'
import CurveEditor from './CurveEditor.svelte'

vi.mock('../bridge',()=>({call:vi.fn()}))
vi.mock('@tauri-apps/api/core',()=>({invoke:vi.fn()}))
const view=vi.hoisted(()=>({
  load:vi.fn(),capture:vi.fn(()=> 'data:image/png;base64,c2NlbmU='),destroy:vi.fn(),
  update:vi.fn(),canCompare:vi.fn(()=>false),canPlay:vi.fn(()=>true),seek:vi.fn()
}))
vi.mock('./viewport.mjs',()=>({viewport:(_canvas:unknown,_pick:unknown,stats:(nodes:unknown,count:number)=>void)=>{
  stats([{name:'Jacket',triangles:123,materials:1}],1)
  return view
}}))

const identity={session:'s',file:'Model.blend',scene:'Main',ticket:'scene-id'}
const material={name:'Orange',color:'#ff681c',uid:7,editable:true,users:1}
const object={name:'Jacket',uid:4,type:'MESH',vertices:94,bones:0,modifiers:['Solidify'],materials:['Orange']}
const scene:Scene={...identity,phase:'online',revision:'1',snapshot:'preview',version:'5.3',headless:true,
  active:'Jacket',uid:4,selected:['Jacket'],objects:[object],material,frame:1,start:1,end:125,mode:'OBJECT',busy:false}
const suggestion:Proposal={threadId:'t',description:'Change Orange on Jacket',
  operation:{...identity,op:'color',color:'#aaaaaa',uid:4,material}}

afterEach(()=>{cleanup();vi.clearAllMocks()})
function open(initial:Scene=scene){
  vi.mocked(call).mockResolvedValue(initial)
  vi.mocked(invoke).mockResolvedValue(new ArrayBuffer(16))
  const props={threadId:'t',cwd:'C:/Studio',busy:false,archived:false,owner:vi.fn(),close:vi.fn(),choose:vi.fn(),notify:vi.fn(),
    compose:vi.fn(),attach:vi.fn(),follow:vi.fn(),proposals:[suggestion],remove:vi.fn()}
  const result=render(Studio,props)
  return {...result,...props}
}

it('loads a single binary preview, attaches real draft context and releases the renderer',async()=>{
  const {unmount,compose,attach}=open()
  await waitFor(()=>expect(view.load).toHaveBeenCalledOnce())
  expect(screen.queryByLabelText('Play animation')).toBeNull()
  expect(invoke).toHaveBeenCalledWith('studio_preview',{threadId:'t',session:'s',snapshot:'preview'})
  await fireEvent.click(screen.getByTitle('Add viewport and selection to draft'))
  expect(attach).toHaveBeenCalledWith('data:image/png;base64,c2NlbmU=')
  expect(compose).toHaveBeenCalledWith(expect.stringContaining('Jacket'))
  expect(call).toHaveBeenCalledTimes(1)
  unmount()
  expect(view.destroy).toHaveBeenCalledOnce()
})

it('keeps a guest’s mesh selected when a remote edit replaces the preview',async()=>{
  const rig={...object,name:'Rig',type:'ARMATURE',uid:5}
  const guest={...scene,guest:true,owner:'owner',uid:rig.uid,active:rig.name,objects:[object,rig]}
  open(guest)
  await waitFor(()=>expect(view.load).toHaveBeenCalledOnce())
  await fireEvent.click(screen.getByTitle('Jacket'))
  expect(screen.getByTitle('Jacket').getAttribute('aria-pressed')).toBe('true')
  vi.mocked(call).mockResolvedValue({...guest,snapshot:'new',revision:'2'})
  await fireEvent(document,new Event('visibilitychange'))
  await waitFor(()=>expect(view.load).toHaveBeenCalledTimes(2))
  expect(screen.getByTitle('Jacket').getAttribute('aria-pressed')).toBe('true')
})

it('plays the inclusive scene range locally and scrubs without writing to Blender',async()=>{
  const playback={start:10,end:19,fps:20}
  const {compose,unmount}=open({...scene,frame:18,playback})
  const play=await screen.findByLabelText('Play animation')
  const slider=screen.getByLabelText('Animation frame') as HTMLInputElement
  expect(slider.value).toBe('18')
  const callbacks:FrameRequestCallback[]=[]
  const raf=vi.spyOn(window,'requestAnimationFrame').mockImplementation(cb=>callbacks.push(cb))
  const clock=vi.spyOn(performance,'now').mockReturnValue(100)
  try{
    await fireEvent.click(play)
    callbacks.shift()!(150)
    expect(view.seek).toHaveBeenLastCalledWith(19)
    callbacks.shift()!(200)
    expect(view.seek).toHaveBeenLastCalledWith(10)
    await fireEvent.input(slider,{target:{value:'13'}})
    expect(view.seek).toHaveBeenLastCalledWith(13)
    expect(screen.getByLabelText('Play animation')).toBeTruthy()
    await fireEvent.click(screen.getByTitle('Add viewport and selection to draft'))
    expect(compose).toHaveBeenCalledWith(expect.stringContaining('Studio preview frame 13'))
    await fireEvent.click(screen.getByTitle('First frame'))
    expect(slider.value).toBe('10')
    const canvas=screen.getByLabelText(/Animation viewport/)
    await fireEvent.keyDown(canvas,{key:'ArrowLeft'})
    expect(slider.value).toBe('10')
    await fireEvent.keyDown(canvas,{key:'ArrowRight'})
    expect(slider.value).toBe('11')
    await fireEvent.keyDown(canvas,{code:'Space'})
    expect(screen.getByLabelText('Pause animation')).toBeTruthy()
    await fireEvent.keyDown(canvas,{code:'Space'})
    expect(screen.getByLabelText('Play animation')).toBeTruthy()
    expect(call).toHaveBeenCalledTimes(1)
    await fireEvent.click(screen.getByText('Go'))
    expect(call).toHaveBeenLastCalledWith('studio','frame',{threadId:'t',...identity,frame:11})
    unmount()
  }finally{clock.mockRestore();raf.mockRestore()}
})

it('keeps frame navigation when the preview has no animation tracks',async()=>{
  view.canPlay.mockReturnValueOnce(false)
  open({...scene,playback:{start:1,end:125,fps:24}})
  await waitFor(()=>expect(view.canPlay).toHaveBeenCalled())
  expect(screen.queryByLabelText('Play animation')).toBeNull()
  expect(screen.getByText('Go')).toBeTruthy()
})

it('waits for human review before applying a bound proposal and reuses unchanged geometry',async()=>{
  const {remove}=open()
  await waitFor(()=>expect(view.load).toHaveBeenCalledOnce())
  expect(call).not.toHaveBeenCalledWith('studio','color',expect.anything())
  await fireEvent.click(screen.getByText('Apply'))
  await waitFor(()=>expect(remove).toHaveBeenCalledWith(suggestion))
  expect(call).toHaveBeenCalledWith('studio','color',{threadId:'t',...suggestion.operation})
  expect(view.load).toHaveBeenCalledOnce()
})

it('can revoke live edits during preview loading without dropping guest or object protections',async()=>{
  const collab={live:true,epoch:'access-v1',guests:['other'],protected:[4],assignments:[{task:'other',role:'Materials',objects:[4]}]}
  open({...scene,collab})
  let finish!:(bytes:ArrayBuffer)=>void
  vi.mocked(invoke).mockImplementationOnce(()=>new Promise<ArrayBuffer>(resolve=>finish=resolve))
  const pause=await screen.findByTitle('Pause live agent edits')
  await waitFor(()=>expect(invoke).toHaveBeenCalledOnce())
  vi.mocked(call).mockResolvedValueOnce({...scene,collab:{...collab,live:false,epoch:'access-v2'}})
  await fireEvent.click(pause)
  expect(call).toHaveBeenLastCalledWith('studio','collab',{...identity,threadId:'t',...collab,live:false})
  expect(view.load).not.toHaveBeenCalled()
  finish(new ArrayBuffer(16))
  await waitFor(()=>expect(view.load).toHaveBeenCalledOnce())
  expect(screen.queryByTitle('Pause live agent edits')).toBeNull()
})

it('blocks stale material and session proposals and limits draft details',()=>{
  expect(matches(suggestion.operation,scene)).toBe(true)
  for(const change of [{uid:54},{session:'next'},{ticket:'gone'},{material:{...material,color:'#000000'}}]){
    expect(matches(suggestion.operation,{...scene,...change})).toBe(false)
  }
  const text=sceneContext(scene,undefined,{...object,modifiers:Array(100).fill('x'.repeat(1000))},false)
  expect(text.length).toBeLessThan(1100)
  expect(text).not.toContain(scene.ticket)
})

it('retimes only onto free frames and preserves the other bone axes when editing one value',async()=>{
  const edit=vi.fn()
  const pose:Details={name:'Rig',uid:2,stamp:'v1',bones:[],keys:{location:[],rotation:[10,20],scale:[]},
    location:[0,0,0],rotation:[0,0,0],scale:[1,1,1],
    curve:[{frame:10,value:[2,3,4],interpolation:'BEZIER'},{frame:20,value:[4,5,6],interpolation:'LINEAR'}]
  }
  render(CurveEditor,{start:1,end:40,frame:12,channel:'rotation',bone:'Hand',name:'Rig',readError:'',details:pose,
    readOnly:false,pending:false,edit,close:vi.fn(),seek:vi.fn(),compose:vi.fn()})
  await fireEvent.change(screen.getByLabelText('Select keyframe'),{target:{value:'10'}})
  await fireEvent.input(screen.getByLabelText('Move key to frame'),{target:{value:'20'}})
  expect((screen.getByText('Occupied') as HTMLButtonElement).disabled).toBe(true)
  await fireEvent.click(screen.getByTitle('Discard key edit'))
  await fireEvent.click(screen.getByLabelText('Y curve'))
  await fireEvent.input(screen.getByLabelText('Key value'),{target:{value:'30'}})
  expect(edit).not.toHaveBeenCalled()
  await fireEvent.click(screen.getByText('Set key'))
  expect(edit).toHaveBeenCalledWith({kind:'key',bone:'Hand',channel:'rotation',frame:10,value:[2,30,4]})
})
