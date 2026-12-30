<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import { invoke } from '@tauri-apps/api/core'
  import { Box,Boxes,Camera,Check,ChevronDown,ChevronRight,CircleDot,Columns2,Cuboid,
    Download,Eye,EyeOff,Focus,FolderOpen,Grid3X3,Headphones,Layers,Link2,Minus,Mouse,
    PanelLeft,Play,Pause,PersonStanding,Plus,RefreshCw,RotateCcw,Scan,Search,Shirt,SlidersHorizontal,SkipBack,
    Smile,Triangle,Unplug,X,Copy,Maximize,Minimize,MessageSquarePlus,Users,ShieldCheck,Pencil,Bone,ChevronLeft,
    Move3d, Rotate3d, Scale3d, ChartSpline, BookOpen, Wrench, Gamepad2 } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import { matches,sceneContext,type Mesh,type Proposal,type Reply,type Result,type Task,type Collab,type Details,type Channel,type Edit } from './scene'
  import Presence from './Presence.svelte'
  import type { Notes, Pin } from './scene'
  import Workbench from './Workbench.svelte'
  import Godot from './Godot.svelte'
  import Checkpoints from './Checkpoints.svelte'
  import Inspection from './Inspection.svelte'
  import ReferenceLayer from './ReferenceLayer.svelte'
  import VisualLibrary from './VisualLibrary.svelte'
  import JointMotion from './JointMotion.svelte'
  import CurveEditor from './CurveEditor.svelte'
  import Collaboration from './Collaboration.svelte'
  import Transform from './Transform.svelte'
  import Markup from './Markup.svelte'
  import type { viewport } from './viewport.mjs'
  import './studio.css'

  let {threadId,archived,owner,close,choose,notify,compose,attach,follow,proposals,remove,tasks=[],createTask}:{
    threadId:string;archived:boolean;owner:(id:string)=>void;close:()=>void;choose:()=>void
    notify:(s:string)=>void;compose:(s:string)=>void;attach:(path:string)=>Promise<void>
    follow:(id:string)=>Promise<void>;proposals:Proposal[];remove:(p:Proposal)=>void
    project?:string;cwd:string;busy:boolean;tasks?:Task[];createTask?:(title:string,brief:string,reviewer?:boolean)=>Promise<string>
  }=$props()
  let canvas:HTMLCanvasElement
  let renderer=$state.raw<ReturnType<typeof viewport>>()
  let connection=$state.raw<Result>({phase:'offline'})
  const live=$derived(connection.phase==='online'?connection:null)
  const linked=$derived('session' in connection)
  const canEdit=$derived(!!threadId&&!archived)
  let creating=$state(false), godot=$state(false)
  let hit=$state.raw<{name:string;point:number[]}>()
  let selected=$state(-1),hidden=$state<number[]>([]),materialCount=$state(0)
  let meshes=$state.raw<Mesh[]>([])
  const part=$derived(meshes[selected])
  // Viewer selection is local. Keep its identity across incoming scene snapshots.
  let guestSelection:number|undefined
  const object=$derived(live?.objects.find(o=>live?.guest&&part?o.name===part.name:o.uid===live?.uid))
  const others=$derived(live?.objects.filter(o=>o.type!=='MESH')??[])
  const access=$derived(live?.guest?undefined:live?.collab)
  type MarkupPin={marker:number;x:number;y:number}
  type PickPins=ReturnType<ReturnType<typeof viewport>['annotationPicker']>
  let team=$state(false), markup=$state.raw<{image:string;text:string;id:string;key:string;pick?:PickPins}>()
  const candidates=$derived(tasks.filter(t=>t.id!==threadId))
  const names=$derived(new Map(candidates.map(t=>[t.id,t.title])))
  function actor(id:string){
    return id==='You'||id==='Blender'||id==='Script'?id:id===threadId?'Task agent':names.get(id)??'Shared task '+id.slice(0,8)
  }
  let notes=$state.raw<Notes>(), editingMemory=$state(false), direction=$state(''), saving=$state(false)
  const pins=$derived(notes?.pins??[])
  const notesKey=$derived(live?.source?JSON.stringify([threadId,live.ticket,live.file,live.scene]):'')
  $effect(()=>{
    const key=notesKey
    notes=undefined
    editingMemory=false
    if(!key||archived)return
    let stale=false
    const payload=untrack(()=>({threadId,...args()}))
    call<Notes>('studio','memory',payload).then(doc=>{if(!stale)notes=doc})
      .catch(e=>{if(!stale)notify(reason(e))})
    return ()=>{stale=true}
  })
  async function onpins(next:Pin[]){
    if(!notes)throw new Error('Wait for Studio notes to load.')
    const key=notesKey
    const doc=await call<Notes>('studio','savePins',{threadId,...args(),snapshot,revision:notes.pinRevision,pins:next})
    if(key===notesKey&&notes)notes={...notes,pins:doc.pins,pinRevision:doc.pinRevision}
  }
  async function saveMemory(){
    if(!notes||saving)return
    const key=notesKey
    saving=true
    try{
      const doc=await call<Notes>('studio','saveMemory',{threadId,...args(),revision:notes.revision,memory:direction})
      if(key===notesKey&&notes){
        notes={...notes,revision:doc.revision,memory:doc.memory}
        editingMemory=false
      }
    }catch(e){notify(reason(e))}finally{saving=false}
  }
  let revoking=$state(false)
  async function configure(patch:Partial<Collab>){
    if(!access||revoking)return
    const request={epoch:access.epoch,guests:access.guests,live:access.live,protected:access.protected,assignments:access.assignments??[],...patch}
    if(!pending)return run('collab',request)
    // Revocation must not queue behind a scene command or a GLB decode.
    if(patch.live!==false)return
    revoking=true
    try{
      const result=await service('collab',{...args(),...request})
      if(!disposed&&'phase' in result&&result.phase==='online'&&live?.ticket===result.ticket){
        connection={...live,collab:result.collab}
      }
    }catch(e){if(!disposed)error=reason(e)}
    finally{revoking=false}
  }
  const triangles=$derived(meshes.reduce((total,m)=>total+m.triangles,0))
  let wire=$state(false),grid=$state(true),compare=$state(false),previous=$state(false)
  let expanded=$state(true),filter=$state(''),search=$state(false),sidebar=$state(false),wide=$state(false)
  let page=$state(0)
  const filtered=$derived.by(()=>{
    const q=filter.trim().toLowerCase()
    return meshes.map((m,i)=>({m,i})).filter(({m})=>!q||m.name.toLowerCase().includes(q))
  })
  const pageSize=80
  let color=$state('#ff681c'),frame=$state(1),sample=$state(false)
  let sampleMaterial:{color:{set:(c:string)=>void}}|undefined
  let playing=$state(false), idleFrame=$state(0), animation=0
  let previewFrame=$state(1), speed=$state(1), animated=$state(false)
  let pose:((n:number)=>void)|undefined
  function pause(){
    playing=false
    cancelAnimationFrame(animation)
  }
  function seek(n:number){
    if(!timeline)return
    previewFrame=frame=n
    renderer?.seek(n)
  }
  function scrub(n:number){
    pause()
    seek(n)
  }
  function viewportKey(event:KeyboardEvent){
    if(!timeline||pending||event.altKey||event.ctrlKey||event.metaKey)return
    if(event.code==='Space'){
      event.preventDefault()
      if(!event.repeat)animate()
    }else if(event.key==='ArrowLeft'||event.key==='ArrowRight'){
      event.preventDefault()
      scrub(Math.min(timeline.end,Math.max(timeline.start,previewFrame+(event.key==='ArrowLeft'?-1:1))))
    }
  }
  function animate(){
    if(playing){pause();return}
    if(!sample&&!timeline)return
    playing=true
    const {start,end,fps}=timeline??{start:0,end:119,fps:30}
    let cursor=sample?idleFrame:previewFrame
    let previous=performance.now()
    const loop=(now:number)=>{
      if(!playing||disposed||(!sample&&!timeline)){pause();return}
      const elapsed=Math.max(0,now-previous)
      previous=now
      cursor=start+(cursor-start+elapsed*fps*(sample?1:speed)/1000)%(end-start+1)
      const next=Math.floor(cursor)
      if(sample){
        if(next!==idleFrame){idleFrame=next;pose?.(next)}
      }else if(next!==previewFrame){
        seek(next)
      }
      animation=requestAnimationFrame(loop)
    }
    animation=requestAnimationFrame(loop)
  }
  const icons=[Shirt,Layers,Headphones,Smile,PersonStanding,Box]
  const swatches=['#ff681c','#ffbf34','#21ad97','#3868ce','#9867db','#ec65a3','#eae7e1']
  let modal=$state<'connect'|'disconnect'|'pair'>(),pending=$state(''),error=$state('')
  let disposed=false, polling=false, epoch=0, timer:number|undefined
  let snapshot=$state(''), ticket='', lastFrame=0, materialKey='', retryPreview=false
  const current=$derived(!!live && !!snapshot && snapshot===live.snapshot)
  const timeline=$derived(current && animated ? live?.playback : null)
  let chosen=$state.raw<Proposal>(), preview=$state(false), showing=$state(false)
  const proposal=$derived(chosen&&proposals.includes(chosen)?chosen:proposals[0])
  const index=$derived(proposals.indexOf(proposal))
  const draft=$derived(current&&!live?.guest&&preview&&proposal?.operation.op==='edit'&&matches(proposal.operation,live)?proposal.operation:null)
  function chooseProposal(p:Proposal){
    pause()
    compare=false
    chosen=p
    preview=p.operation.op==='edit'
  }
  const loading=$derived(!!pending||connection.phase==='starting')
  let tool=$state<Channel>(), curves=$state(false), channel=$state<Channel>('location')
  let details=$state.raw<Details>(), bone=$state(''), readError=$state('')
  const canTransform=$derived(current&&canEdit&&!live?.guest&&live?.mode==='OBJECT'&&
    object?.plain&&object.stamp&&object.location&&object.rotation&&object.scale&&
    part?.name===object.name&&!compare&&!draft&&!hidden.includes(selected))
  const toolKey=$derived(canTransform&&tool&&!pending&&!markup
    ? [snapshot,object?.uid,object?.stamp,tool].join(':') : '')
  const tools=[
    {channel:'location',name:'Move',icon:Move3d},{channel:'rotation',name:'Rotate',icon:Rotate3d},
    {channel:'scale',name:'Scale',icon:Scale3d}
  ] as const
  $effect(()=>{
    const key=toolKey, view=renderer
    if(!view?.tool)return
    // Do not interrupt a drag when an unrelated agent or object changes.
    untrack(()=>{
      const source=key?object:undefined
      void view.tool(source,tool,(edit:Edit)=>{
        if(source&&key===toolKey)void run('edit',{uid:source.uid,name:source.name,stamp:source.stamp,edit})
      }).catch(e=>{if(key===toolKey&&!disposed){tool=undefined;error=reason(e)}})
    })
  })
  const display=$derived(sample?'Kiko':live?.file??'Blender')
  const operationLabels:Record<string,string>={sync:'Refreshing scene',sample:'Preparing Kiko',open:'Opening file',copy:'Saving a copy',select:'Selecting object',frame:'Loading frame',color:'Updating material',launch:'Starting Blender',background:'Starting Blender',disconnect:'Disconnecting',attach:'Preparing connection',preview:'Loading preview'}

  function stats(nodes:Mesh[],count:number){
    const same=!!ticket&&ticket===live?.ticket
    const invisible=new Set(same?hidden.map(i=>meshes[i]?.name):[])
    meshes=nodes;materialCount=count
    hidden=nodes.flatMap((m,i)=>invisible.has(m.name)?[i]:[])
    if(!same){filter='';page=0}
  }
  function highlight(name:string){
    selected=meshes.findIndex(m=>m.name===name)
    if(!filter)page=Math.max(0,Math.floor(selected/pageSize))
  }
  function pick(i:number, surface?:{name:string;point:number[]}){
    if(pending)return
    renderer?.stopFollowing?.()
    hit=creating?surface:undefined
    if(!live||live.guest){
      guestSelection=live?.objects.find(o=>o.name===meshes[i].name)?.uid
      selected=i
      return
    }
    if(!current)return
    const o=live.objects.find(x=>x.name===meshes[i].name)
    if(!o){error='This mesh has no matching source object. Refresh the scene.';return}
    if(o.uid===live.uid){selected=i;return}
    void run('select',{uid:o.uid,name:o.name})
  }
  function toggle(i:number){hidden=hidden.includes(i)?hidden.filter(n=>n!==i):[...hidden,i]}
  function setColor(value:string){
    color=value
    if(sample){
      sampleMaterial?.color.set(value)
      renderer?.update({selected,hidden,grid,wire,compare})
    }
  }
  function context(){
    let text=sceneContext(live,part,object,!showing&&compare)
    if(showing)text+='\nLeft is current. Right is a proposal preview. '+proposal.description
    return timeline&&previewFrame!==live?.frame ? text+'\nStudio preview frame '+previewFrame : text
  }
  function captureKey(){
    return JSON.stringify([notesKey,snapshot,timeline?previewFrame:live?.frame,hidden,live?.deltas])
  }
  function annotate(){
    if(!renderer)return
    pause()
    try{
      // capture() synchronously updates the camera before the picker clones it.
      const image=renderer.capture()
      markup={image,text:context(),id:crypto.randomUUID(),key:captureKey(),
        pick:current?renderer.annotationPicker():undefined}
      team=false
    }catch(e){notify(reason(e))}
  }
  async function saveMarkup(image:string,description:string,marks:MarkupPin[],note:string){
    if(!markup)return
    const {text,pick,id,key}=markup
    const missed:number[]=[]
    if(pick&&marks.length){
      if(!current||!live||key!==captureKey())throw Error('The scene changed. Capture the viewport again.')
      const scene=live
      // A retried image attachment must never duplicate saved surface pins.
      const next=pins.filter(p=>!p.id.startsWith(id+':'))
      const hits=pick(marks)
      for(const [i,mark] of marks.entries()){
        const hit=hits[i]
        const item=hit&&scene.objects.find(o=>o.name===hit.name)
        if(!hit||!item){missed.push(mark.marker);continue}
        next.push({...hit,id:id+':'+mark.marker,author:threadId,uid:item.uid,scene:scene.scene,
          file:scene.file,frame:timeline?previewFrame:scene.frame,text:note||'Pin '+mark.marker})
      }
      if(missed.length<marks.length)await onpins(next)
      if(disposed||markup?.id!==id)return
    }else missed.push(...marks.map(m=>m.marker))
    if(missed.length)description+='\nImage only (no live surface) · '+missed.join(', ')
    await attach(image)
    if(disposed||markup?.id!==id)return
    compose(text+'\n'+description)
    markup=undefined
    notify(missed.length?'Added to draft. Image-only pins · '+missed.join(', '):'Annotated view added to your draft.')
  }
  async function capture(){
    try{
      if(!renderer)return
      const text=context()
      await attach(renderer.capture())
      if(!disposed){compose(text);notify('Viewport and selection added to your draft.')}
    }catch(e){if(!disposed)notify(reason(e))}
  }
  function args(){
    if(!live)return 'session' in connection?{session:connection.session}:{}
    const {session,ticket,scene,file}=live
    return {session,ticket,scene,file}
  }
  function service(op:string,extra:Record<string,unknown>={}){
    return call<Reply>('studio',op,{...extra,threadId})
  }
  async function starter(){
    if(!renderer)return
    if(sample)return
    const mod=await import('./sample.mjs')
    if(disposed||linked)return
    const model=mod.sample()
    sampleMaterial=model.orange
    renderer.sample(model.root)
    idleFrame=0
    pose=n=>{
      const t=n/120*Math.PI*2
      model.head.rotation.y=-.142+.27*Math.sin(t)
      model.head.rotation.z=.045*Math.cos(t)
      model.head.position.y=2.81+.022*Math.sin(t*2)
      model.arms.forEach((arm:{rotation:{x:number}},i:number)=>arm.rotation.x=(i?1:-1)*.108*Math.sin(t))
      renderer?.update({selected,hidden,grid,wire,compare})
    }
    color='#ff681c';sample=true;selected=0
    previous=compare=false;snapshot=ticket=materialKey=''
  }
  async function accept(result:Reply):Promise<void>{
    if(disposed||'canceled' in result)return
    if('saved' in result){notify('Saved '+result.path);return}
    if(result.phase==='unchanged')return
    if(result.phase==='patch'){
      if(!live||result.base!==live.revision)return
      const {busy,revision,collab,fields,rows}=result
      if(!fields){connection={...live,busy,revision,collab};return}
      const objects=rows?.length?live.objects.slice():live.objects
      for(const [index,item] of rows??[])objects[index]=item
      return accept({...live,...fields,objects,busy,revision,collab})
    }
    const old=live
    // A live agent export changes the GLB even while the user is reviewing
    // a different local frame. Only an explicit Blender frame change follows it.
    const keepCursor=result.phase==='online'&&old?.session===result.session&&old.ticket===result.ticket
      &&lastFrame===result.frame&&animated&&!!result.playback
    const resume=keepCursor&&playing
    if(result.phase!=='online'||result.snapshot!==snapshot)pause()
    const firstPair=result.phase==='starting'&&connection.phase!=='starting'
    connection=result
    owner(result.phase==='occupied'?result.threadId:live?.owner??('session' in result?threadId:''))
    if(result.phase==='offline'||result.phase==='occupied'){
      markup=undefined;team=preview=curves=false;tool=undefined
      modal=undefined
      await starter()
      return
    }
    if(result.phase==='starting'){
      if(firstPair)modal=result.console?'pair':undefined
      return
    }
    if(modal!=='disconnect')modal=undefined
    if(result.phase==='lost')return
    const newScene=old?.session!==result.session||old.ticket!==result.ticket
    if(newScene){
      for(const p of proposals)if(p.operation.session!==result.session||p.operation.ticket!==result.ticket)remove(p)
      creating=godot=false;hit=undefined
      markup=chosen=undefined
      curves=preview=team=false
    }
    if(newScene||!result.guest)guestSelection=undefined
    if(newScene||old?.uid!==result.uid){
      details=undefined;readError=bone='';tool=undefined
    }
    if(newScene&&!result.guest&&!result.snapshot&&result.mode==='OBJECT'){
      pending='sync'
      await accept(await service('sync',args()))
      return
    }
    retryPreview=false
    const changed=!!result.snapshot&&snapshot!==result.snapshot
    if(changed&&renderer){
      let data:ArrayBuffer
      try{
        data=await invoke<ArrayBuffer>('studio_preview',{threadId,session:result.session,snapshot:result.snapshot})
      }catch(e){
        if(!/Blender is busy|preview changed/i.test(reason(e)))throw e
        retryPreview=true
        return
      }
      if(disposed)return
      const cursor=keepCursor&&result.playback
        ?Math.min(result.playback.end,Math.max(result.playback.start,previewFrame)):result.frame
      await renderer.load(data,ticket===result.ticket,result.playback,cursor)
      if(disposed)return
      animated=!!result.playback&&renderer.canPlay()
      pause();pose=undefined;sampleMaterial=undefined;sample=false
      snapshot=result.snapshot;ticket=result.ticket;previous=renderer.canCompare();compare=false
    }
    if(result.deltas?.length)renderer?.deltas(result.deltas)
    if(changed||result.objects!==old?.objects){
      for(const o of result.objects)if(o.shader){
        for(const slot of o.shader)renderer?.shader(o.name,slot.material,slot.graph,true)
      }
    }
    if(changed||result.active!==old?.active||old?.uid!==result.uid){
      const local=guestSelection===undefined?undefined:result.objects.find(o=>o.uid===guestSelection)
      if(!local)guestSelection=undefined
      highlight(local?.name??result.active)
    }
    if(changed||result.frame!==lastFrame||!old){
      pause()
      frame=lastFrame=result.frame
      if(timeline){
        seek(Math.min(timeline.end,Math.max(timeline.start,keepCursor?previewFrame:result.frame)))
        if(resume)animate()
      }
    }
    const key=JSON.stringify([result.ticket,result.uid,result.material])
    if(key!==materialKey){materialKey=key;color=result.material?.color??'#cccccc'}
  }
  function schedule(){
    clearTimeout(timer)
    if(!disposed&&!document.hidden&&linked){
      timer=window.setTimeout(poll,connection.phase==='starting'?500:retryPreview||live?.collab?.live||live?.collab?.guests.length?300:live?.headless?1000:500)
    }
  }
  async function poll(){
    if(pending||polling||disposed||document.hidden||!threadId)return
    polling=true
    const id=epoch
    try{
      // A newer edit can invalidate the binary preview while we fetch it.
      // Retry only transient races, never continuously decode a broken GLB.
      const result=await service('status',{revision:retryPreview?undefined:live?.revision})
      if(id!==epoch||disposed)return
      if('phase' in result&&result.phase==='online'&&result.snapshot!==snapshot)pending='preview'
      await accept(result)
    }catch(e){if(!disposed)error=reason(e)}
    finally{polling=false;if(id===epoch){pending='';schedule()}}
  }
  async function run(op:string,extra:Record<string,unknown>={},suggestion?:Proposal){
    if(pending||!threadId||live?.guest){
      if(op==='create'&&!suggestion)throw Error('Wait for the scene owner to finish.')
      return
    }
    pause()
    if(suggestion&&!matches(suggestion.operation,live)){error='The scene changed. Ask for a fresh proposal.';return}
    pending=op;error='';epoch++
    try{
      let result:Reply
      if(op==='sample'){
        const bytes=await (await import('./sample.mjs')).sampleBytes(color)
        if(disposed)return
        result=await invoke<Reply>('studio_sample',bytes,{headers:{'x-zero-thread':threadId}})
      }else result=await service(op,{...args(),...extra,proposalActor:suggestion?.actor})
      if(suggestion){
        preview=false
        const op=suggestion.operation
        for(const p of proposals)if(p===suggestion||op.op==='edit'&&op.group&&p.operation.op==='edit'&&p.operation.group===op.group)remove(p)
      }
      if(op==='disconnect')for(const p of proposals)remove(p)
      await accept(result)
    }catch(e){
      if(op==='create'&&!suggestion)throw e
      if(!disposed){
        error=reason(e)
        modal=undefined
        // A command can take effect even when its reply or preview fails.
        if(suggestion){preview=false;remove(suggestion)}
      }
    }
    finally{pending='';schedule()}
  }
  async function connect(){
    if(!threadId){choose();return}
    if(live?.guest&&live.owner){await follow(live.owner);return}
    if(connection.phase==='occupied'){await follow(connection.threadId);return}
    if(!linked){modal='connect';return}
    if(connection.phase==='starting'&&connection.console){modal='pair';return}
    modal='disconnect'
  }
  function visibility(){if(document.hidden){pause();clearTimeout(timer)}else void poll()}
  onMount(()=>{
    document.addEventListener('visibilitychange',visibility)
    void (async()=>{
      try{
        const mod=await import('./viewport.mjs')
        if(disposed)return
        renderer=mod.viewport(canvas,pick,stats)
        if(threadId)await poll()
        if(!linked&&!sample)await starter()
      }catch(e){if(!disposed)error=reason(e)}
    })()
    return ()=>{
      disposed=true;clearTimeout(timer)
      document.removeEventListener('visibilitychange',visibility)
      cancelAnimationFrame(animation)
      renderer?.destroy()
    }
  })
  $effect(()=>{renderer?.update({selected,hidden,grid,wire,compare})})
  $effect(()=>{
    snapshot
    live?.deltas
    showing=!!renderer?.variant?.(draft)
  })
</script>

{#if editingMemory}
  <Modal title="Project memory" close={()=>editingMemory=false}>
    <p>Keep character details, style decisions and asset conventions here. Linked agents receive these notes when inspecting a scene in this project.</p>
    <textarea data-focus aria-label="Project direction" style="width:100%;resize:vertical;padding:10px" rows="10" maxlength="4000"
      placeholder="Describe the visual direction and constraints to preserve…" bind:value={direction}></textarea>
    <div class="z-flex">
      <span class="z-fill">{direction.length} / 4000</span>
      <button class="z-btn" disabled={saving} onclick={()=>editingMemory=false}>Cancel</button>
      <button class="z-btn primary" disabled={saving||direction===notes?.memory} onclick={saveMemory}>Save memory</button>
    </div>
  </Modal>
{/if}

<div class={['studio-work',{wide,sidebar}]} aria-label="Studio workspace" role="region">
  <div class="sw-header">
    <button class="sw-icon" title="Toggle scene" onclick={()=>sidebar=!sidebar}><PanelLeft/></button>
    <strong>Studio</strong>
    <span class="sw-divider"></span>
    <span class="sw-file z-clip" title={display}>{display}</span>
    <span class="z-fill"></span>
    {#if threadId&&connection.phase!=='occupied'&&!live?.guest}
      {#if notes}
        <button class="sw-icon" title="Project memory" onclick={()=>{direction=notes?.memory??'';editingMemory=true}}><BookOpen/></button>
      {/if}
      {#if live&&renderer}
        <VisualLibrary {threadId} scene={live} {notify} frame={timeline?previewFrame:live.frame}
          refresh={poll} capture={()=>renderer!.capture()}/>
      {/if}
      <Checkpoints {threadId} scene={live} {archived} {notify} {pending} refresh={poll}/>
    {/if}
    {#if live?.headless&&!live.guest}
      <button class="sw-btn" title="Save a new Blender file" disabled={!!pending} onclick={()=>run('copy')}><Download/><span>Save copy</span></button>
    {:else if !linked&&connection.phase!=='occupied'}
      <button class="sw-btn" title="Open .blend, GLB or VRM in headless Blender" disabled={!!pending||!renderer||archived} onclick={()=>threadId?run('open'):choose()}><FolderOpen/><span>Open model</span></button>
    {/if}
    <button class={['sw-connect',{online:!!live}]} onclick={connect} disabled={!!pending||(!linked&&archived)} title="Blender connection">
      {#if live?.guest}<i></i>Back to owner
      {:else if live}<i></i>Blender {live.version}
      {:else if connection.phase==='occupied'}Return to Blender
      {:else if linked}Disconnect
      {:else}<Link2/>Blender{/if}
    </button>
    <button class="sw-icon" title="Close Studio" onclick={close}><X/></button>
  </div>

  <section class="sw-scene">
    <div class="sw-line sw-title"><Layers/>Scene<span class="z-fill"></span>
      <button class="sw-icon" title="Search scene" onclick={async()=>{search=!search;filter='';page=0;expanded=true;await tick();document.getElementById('search-mesh')?.focus()}}>{#if search}<X/>{:else}<Search/>{/if}</button>
    </div>
    {#if search}<input class="sw-search" id="search-mesh" aria-label="Filter meshes" bind:value={filter} oninput={()=>page=0} placeholder="Find a mesh"/>{/if}
    <div class="sw-tree">
      {#if others.length&&!live?.guest}
        <div class="sw-other">
          <Bone/>
          <select aria-label="Rig or other Blender object" value={object?.type==='MESH'?'':object?.uid??''}
            disabled={!!pending||!canEdit}
            onchange={e=>{
              const o=others.find(o=>o.uid===Number(e.currentTarget.value))
              renderer?.stopFollowing?.()
              if(o)void run('select',{name:o.name,uid:o.uid})
            }}>
            <option value="" disabled>Rigs &amp; objects</option>
            {#each others as o}<option value={o.uid}>{o.name} · {o.type.toLowerCase()}</option>{/each}
          </select>
        </div>
      {/if}
      <button class="sw-line sw-root" aria-expanded={expanded} onclick={()=>expanded=!expanded}>
        {#if expanded}<ChevronDown/>{:else}<ChevronRight/>{/if}<Boxes/><strong class="z-clip">{live?.scene??display}</strong><span class="z-fill"></span><small>{meshes.length}</small>
      </button>
      {#if expanded}
        {#each filtered.slice(page*pageSize,(page+1)*pageSize) as {m,i} (i)}
          {const Icon=$derived(sample?icons[i]:Box)}
          <div class={['sw-row',{active:i===selected,hidden:hidden.includes(i)}]}>
            <button class="sw-item" aria-pressed={i===selected} title={m.name} onclick={()=>pick(i)}>
              {#if access?.active?.name===m.name}<Users/>{:else}<Icon/>{/if}<span class="z-clip">{m.name}</span>
            </button>
            <button class="sw-icon" title={(hidden.includes(i)?'Show ':'Hide ')+m.name+' in preview'} onclick={()=>toggle(i)}>{#if hidden.includes(i)}<EyeOff/>{:else}<Eye/>{/if}</button>
          </div>
        {:else}<p>No matching meshes</p>{/each}
        {#if filtered.length>pageSize}
          <div class="sw-line"><button class="sw-btn" disabled={!page} onclick={()=>page--}>Prev</button>{page+1} / {Math.ceil(filtered.length/pageSize)}<button class="sw-btn" disabled={(page+1)*pageSize>=filtered.length} onclick={()=>page++}>Next</button></div>
        {/if}
      {/if}
    </div>
    <div class="sw-info">
      <div class="sw-line sw-title"><SlidersHorizontal/>Inspector
        {#if live&&!live.guest}
          <span class="z-fill"></span>
          <JointMotion {threadId} scene={live} {pending} {compose}/>
          <Inspection {threadId} scene={live} {pending} {compose}/>
        {/if}
      </div>
      {#if part||object}
        <div class="sw-line"><Box/><strong class="z-clip">{part?.name??object?.name}</strong>
          <span class="z-fill"></span>
          {#if live&&access?.protected.includes(live.uid)}<button class="sw-icon" title="Protected from live edits" onclick={()=>team=true}><ShieldCheck/></button>{/if}
          <button class="sw-icon" disabled={!part} title="Frame selection" onclick={()=>renderer?.focus()}><Focus/></button>
        </div>
        {#if part}
          <div class="sw-detail">Triangles<b>{part.triangles.toLocaleString()}</b></div>
          <div class="sw-detail">Materials<b>{part.materials}</b></div>
        {/if}
        {#if object?.bones}<div class="sw-detail">Bones<b>{object.bones}</b></div>{/if}
        {#if live&&!live.guest&&object?.stamp}
          {#key live.ticket+':'+object.uid}
            <Transform item={object} frame={live.frame} pending={!!pending||!canEdit||!current}
              bind:curves bind:channel bind:bone bind:details bind:readError
              read={(offset,track)=>call<Details>('studio','details',{...args(),threadId,uid:object!.uid,name:object!.name,offset,...track})}
              edit={edit=>run('edit',{uid:object!.uid,name:object!.name,stamp:object!.stamp,edit})}
              go={frame=>run('frame',{frame})} compose={note=>compose(context()+'\n'+note)}/>
          {/key}
        {/if}
        {#if !live?.guest&&(live?.material||sample&&[0,2,5].includes(selected))}
          <div class="sw-detail sw-tone">
            <span class="z-clip">{live?.material?.name??'Accent'}</span>
            <input type="color" aria-label="Material color" disabled={!!live&&!live.material?.editable} value={color} oninput={e=>setColor(e.currentTarget.value)}/><code>{color.toUpperCase()}</code>
          </div>
          {#if !live||live.material?.editable}
            <div class="sw-palette">
              {#each swatches as c}
                <button style:--color={c} title={'Set color '+c} aria-pressed={c===color} onclick={()=>setColor(c)}></button>
              {/each}
            </div>
            {#if live?.material&&live.material.color!==color}
              {#if live.material.users>1}<small>Shared by {live.material.users} users</small>{/if}
              <button class="sw-primary" disabled={!!pending||!current} onclick={()=>run('color',{uid:live?.uid,material:live?.material,color})}>Apply in Blender</button>
            {/if}
          {:else}<small>Linked or read-only shader</small>{/if}
        {/if}
        <button class="sw-btn sw-add" disabled={!canEdit} onclick={()=>compose(context())}><MessageSquarePlus/>Add selection to draft</button>
      {:else}<p>Select a mesh to inspect it.</p>{/if}
    </div>
  </section>
  <section class="sw-view">
    <div class="sw-line sw-bar">
      <button title="Shaded" aria-pressed={!wire} onclick={()=>wire=false}><CircleDot/><span>Shaded</span></button>
      <button title="Wireframe" aria-pressed={wire} onclick={()=>wire=true}><Cuboid/><span>Wireframe</span></button>
      <span class="z-fill"></span>
      {#if access}
        <button class={{'agent-live':access.live}} title="Collaboration and history" aria-expanded={team}
          onclick={()=>team=!team}><Users/><span>{access.live?'Live':'Review'}{access.guests.length?' · '+(access.guests.length+1):''}</span></button>
        {#if access.live}
          <button title="Pause live agent edits" disabled={revoking||pending==='collab'} onclick={()=>configure({live:false})}><Pause/></button>
        {/if}
      {/if}
      {#if live&&!live.guest}
        <button title="Creation tools" aria-expanded={creating} disabled={!object?.stamp||!current||!canEdit||!!pending}
          onclick={()=>{creating=!creating;godot=false;tool=undefined;hit=undefined;team=compare=preview=false;pause()}}>
          <Wrench/><span>Create</span>
        </button>
        <button title="Godot preview and validation" aria-expanded={godot}
          onclick={()=>{godot=!godot;creating=team=compare=preview=false;hit=undefined;tool=undefined}}>
          <Gamepad2/><span>Godot</span>
        </button>
      {/if}
      <button title="Grid" aria-pressed={grid} onclick={()=>grid=!grid}><Grid3X3/></button>
      <button title="Annotate viewport" disabled={!!markup||!canEdit||!meshes.length||!!pending} onclick={annotate}><Pencil/></button>
      <button title="Add viewport and selection to draft" disabled={!canEdit||!meshes.length} onclick={capture}><Camera/></button>
      <button title={wide?'Exit focus':'Focus viewport'} onclick={()=>wide=!wide}>{#if wide}<Minimize/>{:else}<Maximize/>{/if}</button>
    </div>
    <div class="sw-stage">
    <div class={['sw-viewport',{grid}]}>
      <canvas bind:this={canvas} tabindex={timeline?0:undefined} onkeydown={viewportKey}
        aria-label={timeline?'Animation viewport. Space to play or pause, arrow keys to step.':'Drag to orbit, Shift-drag to pan and scroll to zoom'}></canvas>
      {#if live||sample}
        <ReferenceLayer frame={sample?idleFrame:timeline?previewFrame:live?.frame??0} start={timeline?.start??live?.start??0}
          hidden={compare||showing||!!markup}
          fps={timeline?.fps??30} {playing} speed={sample?1:speed} {notify}/>
      {/if}
      {#if live&&!compare&&!showing&&!markup&&renderer}
        {#key live.ticket}
          <Presence scene={live} viewport={renderer} {pins} {onpins} {threadId} {actor}
            frame={timeline?previewFrame:live.frame} seek={n=>{if(timeline)scrub(n)}} {compose} {notify}
            ready={current} writable={canEdit&&!!notes} prepare={()=>{pause();tool=undefined}}/>
        {/key}
      {/if}
      {#if showing}
        <span class="sw-tag">Current</span><span class="sw-tag sw-right">Proposal</span>
      {:else if compare}
        <span class="sw-tag">Previous</span><span class="sw-tag sw-right">Current</span>
      {:else}
        <span class="sw-tag z-clip">{sample?'Sample':live?.mode??'Studio'} · {part?.name??live?.active??'Scene'}</span>
        <div class="sw-axis"><button title="Top" onclick={()=>renderer?.reset(0,1.56)}>Y</button><button title="Side" onclick={()=>renderer?.reset(Math.PI/2)}>X</button><button title="Front" onclick={()=>renderer?.reset(0)}>Z</button></div>
      {/if}
      <div class="sw-tools">
        <button class="sw-icon" title="Zoom in" onclick={()=>renderer?.scale(1.16)}><Plus/></button>
        <button class="sw-icon" title="Zoom out" onclick={()=>renderer?.scale(.86)}><Minus/></button>
        <button class="sw-icon" title="Fit scene" onclick={()=>renderer?.reset()}><Scan/></button>
        <button class="sw-icon" title="Reset view" onclick={()=>sample?renderer?.portrait():renderer?.reset()}><RotateCcw/></button>
      </div>
      {#if canTransform}
        <div class="sw-tools sw-gizmo">
          {#each tools as action}
            <button class="sw-icon" title={action.name+' in Blender · drag local axes, Esc cancels'} disabled={!!pending}
              aria-label={action.name+' in Blender'} aria-pressed={tool===action.channel}
              onclick={()=>tool=tool===action.channel?undefined:action.channel}><action.icon/></button>
          {/each}
        </div>
      {/if}
      {#if loading||!renderer&&!error}<span class="sw-loading" role="status">{operationLabels[pending]??(linked?'Connecting to Blender':'Loading Studio')}…</span>
      {:else if live&&!current}<span class="sw-loading">{live.guest?'Waiting for owner preview':'Refresh to load this scene'}</span>
      {:else if sample&&!linked&&connection.phase!=='occupied'}
        <button class="sw-start" disabled={!renderer||!canEdit} onclick={()=>run('sample')} title="Start a headless Blender session with this sample"><Box/>Edit sample in Blender</button>
      {/if}
      {#if error||connection.phase==='lost'}
        <div class="sw-alert" role="alert">{error||(connection.phase==='lost'?connection.error:'')}
          {#if error}<button title="Dismiss" onclick={()=>error=''}><X/></button>{/if}
        </div>
      {/if}
      {#if live&&access}
        {#if team}
          <Collaboration scene={live} memory={notes?.memory??''} {access} tasks={candidates} {actor} {createTask} openTask={follow} close={()=>team=false}
            pending={!!pending||!canEdit} update={configure} undo={changeId=>run('undoEdit',{changeId})}/>
        {/if}
      {/if}
      {#if markup}<Markup image={markup.image} save={saveMarkup} close={()=>markup=undefined}/>{/if}
    </div>
    {#if godot&&live&&!live.guest}
      {#key live.session}
        <Godot scene={live} {threadId} busy={!!pending||!current||!canEdit}
          frame={timeline?previewFrame:live.frame} seek={n=>{if(timeline)scrub(n)}} close={()=>godot=false}/>
      {/key}
    {:else if creating&&live&&!live.guest&&object?.stamp&&renderer}
      {#key live.ticket+':'+object.uid}
        <Workbench scene={live} {object} {threadId} viewport={renderer} frame={timeline?previewFrame:live.frame} {hit}
          busy={!!pending||!current||!canEdit||live.mode!=='OBJECT'} close={()=>creating=false}
          commit={(tool,params)=>run('create',{tool,params,uid:object!.uid,name:object!.name,stamp:object!.stamp})}/>
      {/key}
    {/if}
    </div>
    {#if proposal&&!live?.guest}
      <div class="sw-line sw-proposal">
        {#if proposals.length>1}
          <button class="sw-icon" title="Previous proposal" onclick={()=>chooseProposal(proposals[(index+proposals.length-1)%proposals.length])}><ChevronLeft/></button>
        {/if}
        {#if proposal.operation.op==='color'}<i style:background={proposal.operation.color}></i>{/if}
        <div class="z-fill"><b>{proposal.actor?actor(proposal.actor):'Agent proposal'} {proposals.length>1?'· '+(index+1)+' of '+proposals.length:''}</b>
          <div>{proposal.description}</div>
          {#if proposal.operation.op==='create'}
            <details>
              <summary>Review structural edit · saves a recovery copy</summary>
              <code style="overflow-wrap:anywhere">{JSON.stringify(proposal.operation.params,(key,value)=>['token','fingerprint'].includes(key)?undefined:value)}</code>
            </details>
          {/if}
          {#if proposal.operation.op==='edit'&&proposal.operation.edit.kind==='keys'}
            <details>
              <summary>Review {proposal.operation.edit.points.length} keys</summary>
              {#each proposal.operation.edit.points as point}
                <div>Frame {point.frame} · {point.value.join(', ')}</div>
              {/each}
            </details>
          {/if}
          {#if !matches(proposal.operation,live)}<small>Scene changed or unavailable</small>
          {:else if draft&&!showing}<small>Viewport preview unavailable</small>{/if}
          {#if proposal.operation.op==='edit'&&proposal.operation.group}
            {const group=$derived(proposal.operation.group)}
            <div class="sw-options-row">
              {#each proposals as p}
                {#if p.operation.op==='edit'&&p.operation.group===group}
                  <button aria-pressed={p===proposal} title={p.description} onclick={()=>chooseProposal(p)}>
                    {#if p.operation.edit.kind==='color'}<i style:background={p.operation.edit.value}></i>{/if}
                    <span class="z-clip">{p.operation.label}</span>
                  </button>
                {/if}
              {/each}
            </div>
          {/if}
        </div>
        {#if proposals.length>1}
          <button class="sw-icon" title="Next proposal" onclick={()=>chooseProposal(proposals[(index+1)%proposals.length])}><ChevronRight/></button>
        {/if}
        {#if proposal.operation.op==='edit'&&matches(proposal.operation,live)&&['location','rotation','scale','color','roughness','metallic'].includes(proposal.operation.edit.kind)}
          <button class="sw-icon" title="Preview proposal" aria-pressed={!!draft} onclick={()=>preview?preview=false:chooseProposal(proposal)}><Columns2/></button>
        {/if}
        <button class="sw-btn" disabled={!!pending} onclick={()=>{preview=false;remove(proposal)}}>Dismiss</button>
        <button class="sw-primary" disabled={!matches(proposal.operation,live)||!!pending||!canEdit} onclick={()=>run(proposal.operation.op,proposal.operation,proposal)}><Check/>Apply</button>
      </div>
    {/if}
    {#if curves&&live}
      {#key live.ticket}
        <CurveEditor start={live.start} end={live.end} frame={timeline?previewFrame:live.frame} bind:channel {bone}
          name={object?.name??''} {readError} details={details?.stamp===object?.stamp?details:undefined}
          readOnly={!!live.guest||!object?.stamp} pending={!!pending||!canEdit||!current}
          edit={edit=>run('edit',{uid:object!.uid,name:object!.name,stamp:object!.stamp,edit})}
          close={()=>curves=false} seek={n=>timeline?scrub(n):frame=n}
          compose={note=>compose(context()+'\n'+note)}/>
      {/key}
    {/if}
    {#if timeline}
      <div class="sw-line sw-foot sw-playback">
        <button class="sw-primary" disabled={!!pending} aria-label={playing?'Pause animation':'Play animation'}
          title={playing?'Pause animation':'Play animation'} onclick={animate}>
          {#if playing}<Pause fill="currentColor"/>{:else}<Play fill="currentColor"/>{/if}
        </button>
        <button class="sw-icon" disabled={!!pending} title="First frame" onclick={()=>scrub(timeline!.start)}><SkipBack/></button>
        <button class="sw-icon" disabled={!!pending||previewFrame<=timeline.start} title="Previous frame" onclick={()=>scrub(previewFrame-1)}><ChevronLeft/></button>
        <button class="sw-icon" disabled={!!pending||previewFrame>=timeline.end} title="Next frame" onclick={()=>scrub(previewFrame+1)}><ChevronRight/></button>
        <input class="sw-track" aria-label="Animation frame" type="range" min={timeline.start} max={timeline.end}
          value={previewFrame} disabled={!!pending} oninput={e=>scrub(e.currentTarget.valueAsNumber)}/>
        <code>{previewFrame} / {timeline.end}</code>
        <select aria-label="Playback speed" title="Playback speed" bind:value={speed}>
          {#each [0.25,0.5,1,2] as rate}<option value={rate}>{rate}×</option>{/each}
        </select>
      </div>
    {/if}
    <div class="sw-line sw-foot">
      {#if live}
        <button class="sw-icon" aria-pressed={curves} title="Frame range and curves" onclick={()=>{pause();curves=!curves}}><ChartSpline/></button>
      {/if}
      {#if live?.guest}
        <Users/>Shared view · {live.collab?.live?'Live edits':'Review first'}
        <span class="z-fill"></span>
        <code>Frame {live.frame}</code>
      {:else if live}
        <form class="sw-line" onsubmit={e=>{e.preventDefault();void run('frame',{frame})}}>
          <label for="studio-frame">Frame</label><input id="studio-frame" type="number" min={live.start} max={live.end} required bind:value={frame} onfocus={pause}/>
          <button class="sw-btn" title="Go to frame in Blender" disabled={!!pending||frame===live.frame}>Go</button>
        </form>
        <span class="z-fill"></span>
        {#if previous}<button class="sw-btn" aria-pressed={compare} title="Compare with previous sync" onclick={()=>{preview=false;compare=!compare}}><Columns2/><span>Compare</span></button>{/if}
        <button class="sw-btn" disabled={!!pending} title="Sync visible meshes from Blender" onclick={()=>run('sync')}><RefreshCw/><span>Refresh</span></button>
      {:else}
        {#if sample}
          <button class="sw-icon" title={playing?'Pause':'Play idle animation'} onclick={animate}>{#if playing}<Pause/>{:else}<Play fill="currentColor"/>{/if}</button>
          Idle
          <input class="sw-track" aria-label="Idle animation frame" type="range" min="0" max="119" bind:value={idleFrame}
            oninput={e=>{if(playing)animate();pose?.(e.currentTarget.valueAsNumber)}}/>
          <code>{idleFrame+1} / 120</code>
        {:else}<span class="sw-hint"><Mouse/>Drag to orbit · Scroll to zoom</span><span class="z-fill"></span>{/if}
        <span class="sw-hint"><Triangle/>{triangles.toLocaleString()} tris · {materialCount} materials</span>
      {/if}
    </div>
  </section>
</div>

{#if modal==='connect'}
  <Modal title="Connect Blender" close={()=>modal=undefined}>
    <p>Link a scene to this task. The agent can inspect objects and propose changes for you to review.</p>
    <div class="sw-options">
      <button class="z-btn" disabled={!!pending} onclick={()=>run('open')}><FolderOpen size={16}/>Open .blend, GLB or VRM headlessly</button>
      <button class="z-btn" disabled={!!pending} onclick={()=>run('background')}>New headless scene</button>
      <button class="z-btn" disabled={!!pending} onclick={()=>run('launch')}>Launch Blender window</button>
      <button class="z-btn" disabled={!!pending} onclick={()=>run('attach')}>Link an open Blender window</button>
    </div>
    <p class="z-mute">Open trusted files only. Headless edits stay in memory until you save a copy. VRM previews use standard glTF materials.</p>
  </Modal>
{:else if modal==='pair'&&connection.phase==='starting'&&connection.console}
  <Modal title="Link your Blender window" close={()=>modal=undefined}>
    <p>In Blender, press Shift + F4. Paste this session’s command and press Enter. Return to the viewport with Shift + F5.</p>
    <code style="overflow-wrap:anywhere">{connection.console}</code>
    <p class="z-mute">This runs Zero’s bundled bridge in the open Blender process.</p>
    <div class="z-flex">
      <button class="z-btn" onclick={()=>run('disconnect')}>Cancel link</button>
      <button class="z-primary" onclick={async()=>{if(connection.phase==='starting'&&connection.console){await navigator.clipboard.writeText(connection.console);notify('Command copied')}}}><Copy size={15}/>Copy command</button>
    </div>
  </Modal>
{:else if modal==='disconnect'}
  <Modal title="Blender session" close={()=>modal=undefined}>
    <p>{live?.headless?'Disconnecting discards unsaved edits in this headless session. Save a new copy first.':'Disconnecting stops the link. Desktop Blender windows stay open.'}</p>
    <div class="z-flex">
      <button class="z-btn z-danger" disabled={!!pending} onclick={()=>run('disconnect')}><Unplug size={15}/>Disconnect</button>
      {#if live?.headless}<button class="z-primary" disabled={!!pending} onclick={()=>run('copy')}>Save copy</button>{/if}
    </div>
  </Modal>
{/if}
