<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { invoke } from '@tauri-apps/api/core'
  import { BookOpen, Camera, ChevronLeft, ChevronRight, Ellipsis, FolderOpen, Pause, Pencil,
    Play, Plus, Radio, SkipBack, Square, X } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import { call, on } from '../bridge'
  import { reason } from '../session'
  import type { Identity, Notes, Pin, Reply, Result, Scene, SurfaceAnchor } from './scene'
  import type { viewport } from './viewport.mjs'
  import Checkpoints from './Checkpoints.svelte'
  import Markup from './Markup.svelte'
  import Presence from './Presence.svelte'
  import './studio.css'

  let {threadId,archived,owner,close,choose,notify,compose,attach,follow,feedback,busy,project}:{
    threadId:string; archived:boolean; project?:string; cwd:string; busy:boolean
    owner:(id:string)=>void; close:()=>void; choose:()=>void; notify:(text:string)=>void
    compose:(text:string)=>void; attach:(path:string)=>Promise<void>; follow:(id:string)=>Promise<void>
    feedback:(text:string,image?:string,id?:string,points?:Pin[])=>Promise<void>
  }=$props()

  let canvas:HTMLCanvasElement
  let renderer=$state.raw<ReturnType<typeof viewport>>()
  let connection=$state.raw<Result>({phase:'offline'})
  const live=$derived(connection.phase==='online'?connection:null)
  // Status can be several revisions ahead of the GLB on the canvas. Only the
  // visible scene owns the transport, captured frame and surface coordinates.
  let visible=$state.raw<Scene>()
  let following=$state(true), animated=$state(false), frame=$state(1)
  let playing=$state(false), speed=$state(1), animation=0
  const timeline=$derived(animated?visible?.playback:null)
  const writable=$derived(!!threadId&&!archived)
  const current=$derived(!!live&&samePreview(visible,live))
  let pending=$state(''), checked=$state(false), problem=$state(''), previewError=$state('')
  let disposed=false

  function identity({session,ticket,file,scene}:Scene):Identity {
    return {session,ticket,file,scene}
  }
  function samePreview(a:Scene|undefined,b:Scene|null) {
    return !!a&&!!b&&a.session===b.session&&a.ticket===b.ticket&&a.snapshot===b.snapshot
  }
  function keepView(next:Scene) {
    if(!visible)return false
    return visible.session===next.session && visible.ticket===next.ticket ||
      !!next.source && next.source===visible.source && next.scene===visible.scene && next.file===visible.file
  }
  function actor(id:string) {
    if(id==='You'||id==='Blender'||id==='Script')return id
    return id===threadId?'Agent':'Agent '+id.slice(0,6)
  }

  function pause() {
    playing=false
    cancelAnimationFrame(animation)
  }
  function seek(value:number) {
    if(!timeline)return
    frame=Math.min(timeline.end,Math.max(timeline.start,Math.round(value)))
    renderer?.seek(frame)
  }
  function setFollowing(value:boolean) {
    following=value
    renderer?.director(value?visible?.directorView??null:null)
    if(value&&visible&&timeline) {
      pause()
      seek(visible.directorView?.frame??visible.frame)
    }
  }
  function scrub(value:number) {
    if(!timeline)return
    pause()
    if(following)setFollowing(false)
    seek(value)
  }
  function animate() {
    if(playing){pause();return}
    if(!timeline)return
    playing=true
    let last=performance.now(), fraction=0
    const tick=(now:number)=>{
      if(!playing||disposed||!timeline)return
      const {start,end,fps}=timeline
      fraction+=Math.max(0,now-last)*fps*speed/1000
      last=now
      const steps=Math.floor(fraction)
      fraction-=steps
      if(steps)seek(start+(frame-start+steps)%(end-start+1))
      animation=requestAnimationFrame(tick)
    }
    animation=requestAnimationFrame(tick)
  }
  function viewportKey(event:KeyboardEvent) {
    if(!timeline||markup||event.altKey||event.ctrlKey||event.metaKey)return
    if(event.code==='Space') {
      event.preventDefault()
      if(!event.repeat)animate()
    }else if(event.key==='ArrowLeft'||event.key==='ArrowRight') {
      event.preventDefault()
      scrub(frame+(event.key==='ArrowLeft'?-1:1))
    }
  }

  function present(scene:Scene, swapped=false) {
    const view=renderer!
    const previous=visible
    const continuous=keepView(scene)
    const target=scene.directorView?.frame??scene.frame
    const moved=target!==(previous?.directorView?.frame??previous?.frame)
    const keepFrame=continuous&&timeline&&(playing||!following||!moved)
    if(!continuous){pause();following=true}
    visible=scene
    if(swapped)animated=!!scene.playback&&view.canPlay()
    if(timeline) {
      // Read the cursor at commit. A scrub, pause or animation tick may have
      // happened since decoding started, even if no new status arrived.
      if(swapped||!keepFrame&&moved)seek(keepFrame?frame:target)
    }else {
      pause()
      frame=scene.frame
    }
    if(scene.deltas?.length&&(swapped||scene.deltas!==previous?.deltas))view.deltas(scene.deltas)
    if(swapped||scene.objects!==previous?.objects) {
      scene.objects.forEach((item,index)=>{
        if(!swapped&&item===previous?.objects[index])return
        for(const slot of item.shader??[])view.shader(item.name,slot.material,slot.graph,true)
      })
    }
    if(swapped||scene.directorView!==previous?.directorView)
      view.director(following?scene.directorView??null:null)
  }

  let decoding=false, retryAt=0
  async function preview() {
    const scene=live, view=renderer
    if(!scene?.snapshot||!view||disposed||decoding||current||Date.now()<retryAt)return
    decoding=true
    const valid=()=>!disposed&&samePreview(scene,live)
    try {
      const data=await invoke<ArrayBuffer>('studio_preview',{threadId,session:scene.session,snapshot:scene.snapshot})
      if(!valid())return
      await view.load(data,keepView(scene),scene.playback,keepView(scene)&&timeline?frame:scene.frame,valid)
      if(valid())present(live!,true)
    }catch(e) {
      if(!valid())return
      const message=reason(e)
      if(!/busy|preview changed/i.test(message)) {
        previewError=message
        retryAt=Date.now()+3000
      }
    }finally {
      decoding=false
      // A burst of exports needs at most one follow-up decode, for the latest.
      if(!valid())void preview()
    }
  }

  let polling=false, again=false, full=false, epoch=0, timer:number|undefined
  let synced=''
  function accept(result:Reply) {
    if(disposed||!('phase' in result))return
    if(result.phase==='unchanged') {
      void preview()
      return
    }
    if(result.phase==='patch') {
      if(!live||live.revision!==result.base) {
        full=again=true
        return
      }
      const {fields,rows,revision,busy,collab}=result
      const objects=rows?.length?live.objects.slice():live.objects
      for(const [index,item] of rows??[])objects[index]=item
      result={...live,...fields,objects,revision,busy,collab}
    }
    if(result.phase!=='online'||!samePreview(live??undefined,result)) {
      previewError=''
      retryAt=0
    }
    connection=result
    owner(result.phase==='occupied'?result.threadId:live?.owner??('session' in result?threadId:''))
    if(result.phase==='offline'||result.phase==='occupied') {
      pause()
      visible=undefined
      animated=false
      synced=''
      return
    }
    // Keep the last clean view through worker restarts. Only the host owns recovery.
    if(result.phase!=='online')return
    if(result.snapshot) {
      if(current)present(result)
      else void preview()
    }else if(writable&&!result.guest&&!result.busy&&result.mode==='OBJECT'&&!pending) {
      // A newly opened model may have metadata before its first export.
      const key=result.session+':'+result.ticket
      if(synced!==key&&result.objects.length) {
        synced=key
        void run('sync')
      }
    }
  }
  function schedule() {
    clearTimeout(timer)
    if(disposed||!threadId||document.hidden||pending||polling)return
    const delay=live?(busy||live.busy||!current?85:180):connection.phase==='offline'||connection.phase==='occupied'?1000:300
    timer=window.setTimeout(poll,again?0:delay)
  }
  async function poll() {
    if(disposed||document.hidden||!threadId||!renderer)return
    if(pending||polling){again=true;return}
    clearTimeout(timer)
    polling=true
    again=false
    const id=epoch
    const revision=full?undefined:live?.revision
    full=false
    try {
      const result=await call<Reply>('studio','status',{threadId,revision})
      if(disposed||id!==epoch)return
      checked=true
      problem=''
      accept(result)
    }catch(e) {
      if(!disposed&&id===epoch)problem=reason(e)
    }finally {
      polling=false
      schedule()
    }
  }
  async function run(op:'open'|'background'|'sync'|'disconnect') {
    if(!threadId){choose();return}
    if(pending||live?.guest||archived)return
    pending=op
    epoch++
    try {
      const args=live?identity(live):'session' in connection?{session:connection.session}:{}
      const result=await call<Reply>('studio',op,{threadId,...args})
      if(disposed)return
      pending=''
      accept(result)
    }catch(e) {
      if(!disposed)notify(reason(e))
    }finally {
      if(pending===op)pending=''
      again=true
      schedule()
    }
  }
  function visibility() {
    if(document.hidden)clearTimeout(timer)
    else void poll()
  }
  onMount(()=>{
    document.addEventListener('visibilitychange',visibility)
    const listening=on<{threadId:string}>('studio-changed',event=>{
      const id=event.threadId
      if(id===threadId||id===live?.owner||live?.collab?.guests.includes(id)||
        connection.phase==='occupied'&&id===connection.threadId)void poll()
    }).catch(()=>undefined)
    void import('./viewport.mjs').then(({viewport})=>{
      if(disposed)return
      renderer=viewport(canvas,()=>{},()=>{})
      renderer.update({selected:-1,hidden:[],grid:false,wire:false,compare:false})
      void poll()
    }).catch(e=>{if(!disposed)problem=reason(e)})
    return ()=>{
      disposed=true
      clearTimeout(timer)
      document.removeEventListener('visibilitychange',visibility)
      void listening.then(off=>off?.())
      cancelAnimationFrame(animation)
      renderer?.destroy()
    }
  })

  let notes=$state.raw<Notes>(), editingMemory=$state(false), direction=$state(''), saving=$state(false)
  const notesKey=$derived(live?.source?JSON.stringify([threadId,live.session,live.ticket,live.source,live.file,live.scene]):'')
  const pins=$derived(notes?.pins??[])
  $effect(()=>{
    const key=notesKey
    notes=undefined
    editingMemory=false
    if(!key||archived)return
    const payload=untrack(()=>({threadId,...identity(live!)}))
    let stale=false
    call<Notes>('studio','memory',payload).then(doc=>{if(!stale)notes=doc})
      .catch(e=>{if(!stale)notify(reason(e))})
    return ()=>{stale=true}
  })
  async function saveMemory() {
    if(!notes||!live||saving)return
    const key=notesKey
    saving=true
    try {
      const doc=await call<Notes>('studio','saveMemory',{threadId,...identity(live),revision:notes.revision,memory:direction})
      if(key===notesKey&&notes) {
        notes={...notes,revision:doc.revision,memory:doc.memory}
        editingMemory=false
      }
    }catch(e){notify(reason(e))}finally{saving=false}
  }
  async function onpins(next:Pin[]) {
    if(!notes||!visible)throw Error('Wait for scene notes to load.')
    const key=notesKey
    const doc=await call<Notes>('studio','savePins',{
      threadId,...identity(visible),snapshot:visible.snapshot,revision:notes.pinRevision,pins:next
    })
    if(key===notesKey&&notes)notes={...notes,pins:doc.pins,pinRevision:doc.pinRevision}
  }

  function sendComment(text:string,image?:string,id?:string,points?:Pin[]) {
    const pin=points?.[0]??pins.find(p=>p.id===id)
    if(!pin)return feedback(text,image,id)
    return feedback('Studio · '+pin.name+' · frame '+pin.frame+'\n'+pin.text,image,id,[pin])
  }

  type Mark={marker:number;x:number;y:number}
  type Capture={
    id:string; image:string; text:string; frame:number; scene:Scene
    pick:ReturnType<ReturnType<typeof viewport>['annotationPicker']>
  }
  let markup=$state.raw<Capture>()
  function context(scene:Scene) {
    return 'Studio · '+scene.file+' · frame '+frame
  }
  function annotate() {
    if(!renderer||!visible||markup)return
    pause()
    try {
      // Keep the image and its description together, independent of the live model.
      const image=renderer.capture()
      markup={id:crypto.randomUUID(),image,text:context(visible),frame,scene:visible,pick:renderer.annotationPicker()}
    }catch(e){notify(reason(e))}
  }
  function surfacePins(shot:Capture,marks:Mark[],note:string):Pin[] {
    if(!marks.length||!notes||!current||!samePreview(visible,shot.scene)||frame!==shot.frame)return []
    if(visible?.deltas!==shot.scene.deltas&&(visible?.deltas?.length||shot.scene.deltas?.length))return []
    let hits:(SurfaceAnchor|undefined)[]
    try{hits=shot.pick(marks)}catch{return []}
    return marks.flatMap(({marker},i)=>{
      const hit=hits[i], object=hit&&shot.scene.objects.find(item=>item.name===hit.name)
      if(!hit||!object)return []
      return [{...hit,id:shot.id+':'+marker,marker,author:threadId,uid:object.uid,scene:shot.scene.scene,
        file:shot.scene.file,frame:shot.frame,text:note||'Pin '+marker}]
    })
  }
  async function saveMarkup(image:string,description:string,marks:Mark[],note:string) {
    const shot=markup
    if(!shot)return
    const anchors=surfacePins(shot,marks,note)
    // Keep the original scene and frame with the drawing. A surface picked
    // on an obsolete model can still be sent as an image without linking it.
    if(anchors.length) {
      const targets=[...new Set(anchors.map(pin=>pin.name))].join(', ')
      await feedback(shot.text+' · '+targets+'\n'+(note||'See the marked areas.'),image,shot.id,anchors)
    }else await feedback(shot.text+'\n'+(note||description),image,shot.id)
    if(disposed||markup!==shot)return
    markup=undefined
    if(anchors.length&&current&&samePreview(visible,shot.scene)) {
      void onpins([...pins,...anchors]).catch(()=>notify('Feedback sent with the image. Surface pins could not be saved.'))
    }
  }
  async function capture() {
    if(!renderer||!visible)return
    try {
      const text=context(visible)
      await attach(renderer.capture())
      if(!disposed)compose(text)
    }catch(e){if(!disposed)notify(reason(e))}
  }

  let more=$state(false), options=$state<HTMLDivElement>(), trigger=$state<HTMLButtonElement>()
  function dismiss(event:Event) {
    if(more&&!options?.contains(event.target as Node))more=false
  }
  const occupied=$derived(connection.phase==='occupied'?connection.threadId:'')
  const filename=$derived(visible?.file??live?.file??project??'Studio')
  const emptyAction=$derived(!!renderer&&(!threadId||checked&&connection.phase==='offline')&&!pending)
</script>

<svelte:window onpointerdown={dismiss} onfocusin={dismiss}
  onkeydown={event=>{if(more&&event.key==='Escape'){more=false;trigger?.focus()}}}/>

<section class="studio-work" aria-label="Studio workspace">
  <header class="sw-header sw-line">
    {#if visible&&live}
      <button class={['sw-live',{following}]} aria-label={following?'Pause live follow':'Rejoin live'}
        title={following?'Pause live camera and frame follow':'Rejoin the agent’s view'}
        onclick={()=>setFollowing(!following)}>
        {#if following}<i></i><span>Live</span>{:else}<Radio/><span>Rejoin live</span>{/if}
      </button>
    {:else if visible}
      <span class="sw-status" role="status">Recovering…</span>
    {/if}
    <strong class="sw-file z-clip" title={filename}>{filename}</strong>
    {#if visible&&(problem||previewError)}
      <span class="sw-status" role="status" title={problem||previewError}>Retrying…</span>
    {/if}
    <span class="z-fill"></span>
    {#if visible&&writable}
      <button class="sw-draw" title="Annotate viewport" aria-label="Annotate viewport"
        disabled={!!markup} onclick={annotate}><Pencil/><span>Draw</span></button>
    {/if}
    {#if notes&&live&&!live.guest}
      <button class="sw-icon" title="Project direction" aria-label="Project direction"
        onclick={()=>{direction=notes!.memory;editingMemory=true}}><BookOpen/></button>
    {/if}
    {#if threadId&&!occupied&&!live?.guest}
      <Checkpoints {threadId} scene={live} {archived} {notify} {pending} refresh={poll}
        capture={current&&renderer?()=>renderer!.capture():undefined} frame={visible?frame:live?.frame??1}/>
    {/if}
    {#if writable&&(visible||live||connection.phase==='lost')}
      <div class="sw-more" bind:this={options}>
        <button class="sw-icon" title="Scene options" aria-label="Scene options" aria-expanded={more}
          bind:this={trigger} onclick={()=>more=!more}><Ellipsis/></button>
        {#if more}
          <div class="sw-menu">
            {#if visible}
              <button onclick={()=>{more=false;void capture()}}><Camera/>Add view to draft</button>
            {/if}
            {#if live?.guest&&live.owner}
              <button onclick={()=>{more=false;void follow(live!.owner!)}}>Go to owner’s task</button>
            {:else if !live?.guest}
              <button disabled={!!pending} title="Close this session so another task can use Studio"
                onclick={()=>{more=false;void run('disconnect')}}><Square/>End scene session</button>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
    <button class="sw-icon" title="Close Studio" aria-label="Close Studio" onclick={close}><X/></button>
  </header>

  <div class="sw-viewport">
    <canvas bind:this={canvas} class={{ready:!!visible}} tabindex={timeline&&!markup?0:undefined}
      onkeydown={viewportKey} aria-label={timeline?'Animation viewport. Space to play or pause, arrow keys to step.':'Scene viewport. Drag to orbit, Shift-drag to pan and scroll to zoom.'}></canvas>
    {#if visible&&renderer}
      {#key visible.session+':'+visible.ticket}
        <div class="sw-presence" inert={!!markup}>
          <Presence scene={visible} viewport={renderer} {pins} {onpins} {threadId} {actor} {frame}
            seek={scrub} {compose} feedback={sendComment} {notify} {following} onfollow={setFollowing}
            ready={true} writable={writable&&!!notes} prepare={pause}/>
        </div>
      {/key}
    {:else}
      <div class="sw-empty">
        {#if problem||previewError}
          <p role="alert">{problem||previewError}</p>
        {:else if occupied}
          <h2>Studio is open in another task</h2>
          <button class="sw-btn" onclick={()=>follow(occupied)}>Go to that task</button>
        {:else if emptyAction}
          <h2>Ready for your direction</h2>
          {#if archived}
            <p>Open an active task to work on a scene.</p>
          {:else if threadId}
            <p>Describe a scene in the conversation or start here.</p>
            <div class="sw-line">
              <button class="sw-primary" onclick={()=>run('open')}><FolderOpen/>Open model</button>
              <button class="sw-btn" onclick={()=>run('background')}><Plus/>New scene</button>
            </div>
          {:else}
            <button class="sw-primary" onclick={choose}>Choose project</button>
          {/if}
        {:else if live&&!live.snapshot&&!pending}
          <h2>{live.scene}</h2>
          <p>The scene will appear here as the agent works.</p>
        {:else}
          <p role="status">{connection.phase==='lost'?'Recovering scene…':pending==='open'?'Opening model…':
            pending==='background'?'Starting scene…':live?'Preparing first view…':'Preparing Studio…'}</p>
        {/if}
      </div>
    {/if}
    {#if markup}
      <Markup image={markup.image} save={saveMarkup} close={()=>markup=undefined}/>
    {/if}
  </div>

  {#if timeline}
    <div class="sw-playback sw-line" inert={!!markup}>
      <button class="sw-icon sw-play" aria-label={playing?'Pause animation':'Play animation'}
        title={playing?'Pause animation':'Play animation'} onclick={animate}>
        {#if playing}<Pause fill="currentColor"/>{:else}<Play fill="currentColor"/>{/if}
      </button>
      <button class="sw-icon sw-step" title="First frame" aria-label="First frame"
        onclick={()=>scrub(timeline!.start)}><SkipBack/></button>
      <button class="sw-icon sw-step" title="Previous frame" aria-label="Previous frame"
        disabled={frame<=timeline.start} onclick={()=>scrub(frame-1)}><ChevronLeft/></button>
      <button class="sw-icon sw-step" title="Next frame" aria-label="Next frame"
        disabled={frame>=timeline.end} onclick={()=>scrub(frame+1)}><ChevronRight/></button>
      <input class="sw-track" aria-label="Animation frame" type="range" min={timeline.start} max={timeline.end}
        value={frame} oninput={event=>scrub(event.currentTarget.valueAsNumber)}/>
      <output aria-live="off">{frame} <span>/ {timeline.end}</span></output>
      <select aria-label="Playback speed" title="Playback speed" bind:value={speed}>
        {#each [0.25,0.5,1,2] as rate}<option value={rate}>{rate}×</option>{/each}
      </select>
    </div>
  {/if}
</section>

{#if editingMemory&&notes}
  <Modal title="Project direction" close={()=>editingMemory=false}>
    <div class="sw-direction">
      <p class="z-mute">Agents use these preferences across scenes in this project.</p>
      <textarea data-focus class="z-field" aria-label="Project direction" rows="9" maxlength="4000"
        placeholder="Style, character details and decisions to keep…" bind:value={direction}></textarea>
      <div class="z-flex">
        <span class="z-fill z-mute">{direction.length} / 4000</span>
        <button class="z-btn" disabled={saving} onclick={()=>editingMemory=false}>Cancel</button>
        <button class="z-primary" disabled={saving||direction===notes.memory} onclick={saveMemory}>Save</button>
      </div>
    </div>
  </Modal>
{/if}
