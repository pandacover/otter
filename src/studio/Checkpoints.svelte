<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { Camera, Check, GitBranch, History, ImageOff, ImagePlus, Plus, RotateCcw, Search, Star, Trash2, X } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Design, DesignStatus, Scene } from './scene'

  let {threadId,scene,archived,pending,notify,refresh,capture,frame}:{
    threadId:string; scene:Scene|null; archived:boolean; pending:string
    notify:(message:string)=>void; refresh:()=>Promise<void>
    capture?:()=>string; frame?:number
  }=$props()

  type Version={
    id:string; name:string; file:string; scene:string; frame:number; created:number
    parent?:string|null; automatic:boolean; preview?:string; change?:string
    label?:string; status?:DesignStatus; note?:string
  }
  type Decision=Design & {checkpoint?:string;checkpointOwner?:string}
  type Catalog={items:Decision[]}
  type Entry={
    key:string; title:string; created:number; frame:number; status?:DesignStatus; note?:string
    version?:Version; design?:Decision
  }
  type Draft={
    id?:string; png?:string; checkpoint?:string|false; frame:number; snapshot?:string
    label:string; note:string; status:DesignStatus
  }
  type Action='branch'|'restore'|'deleteVersion'|'deleteDesign'
  const filters=['All','Named','Automatic','Decisions'] as const
  const decisions=[
    {value:'candidate',label:'Preference',icon:Star},
    {value:'approved',label:'Approved',icon:Check},
    {value:'rejected',label:'Rejected',icon:X}
  ] as const
  const day=new Intl.DateTimeFormat(undefined,{dateStyle:'medium'})
  const time=new Intl.DateTimeFormat(undefined,{timeStyle:'short'})
  const imageURL=(png:string)=>'data:image/png;base64,'+png
  const identity=$derived(scene?{threadId,session:scene.session,ticket:scene.ticket,file:scene.file,scene:scene.scene}:{threadId})
  const scope=$derived(JSON.stringify(identity))
  const owner=$derived(!scene?.guest&&(!scene?.owner||scene.owner===threadId))
  const base=$derived(scene?.parentVersion)
  const access=$derived(scene?.collab)

  let opened=$state(''), busy=$state(''), error=$state('')
  let versions=$state.raw<Version[]>([]), designs=$state.raw<Decision[]>([])
  let query=$state(''), filter=$state<typeof filters[number]>('All'), selected=$state('')
  const blank=():Draft=>({label:'',note:'',status:'candidate',frame:0})
  let naming=$state(false), name=$state(''), draft=$state(blank())
  let confirm=$state<{action:Action;key:string;epoch?:string}>()
  let upload=$state<HTMLInputElement>()!, timeline=$state<HTMLDivElement>()!
  const blocked=$derived(!!busy||!!pending||archived)
  const deciding=$derived(!!draft.id||!!draft.png)
  const editing=$derived(deciding||naming)
  const changed=$derived(draft.snapshot!==undefined&&draft.snapshot!==scene?.snapshot)

  // Project decisions can outlive a task's automatic copies. Only an exact
  // match in this task's history is an editable scene, even with a shared label.
  const byId=$derived(new Map(versions.map(v=>[v.id,v])))
  const entries=$derived.by(()=>{
    const linked=new Set<string>()
    const rows:Entry[]=designs.map(design=>{
      const version=design.checkpoint&&(!design.checkpointOwner||design.checkpointOwner===threadId)
        ?byId.get(design.checkpoint):undefined
      if(version)linked.add(version.id)
      return {key:'d'+design.id,design,version,title:design.label,created:design.created,
        frame:design.frame,note:design.note,status:design.status}
    })
    for(const version of versions){
      if(!linked.has(version.id))rows.push({
        key:'v'+version.id,version,title:version.label||version.name,created:version.created,
        frame:version.frame,note:version.note,status:version.status
      })
    }
    return rows.sort((a,b)=>b.created-a.created)
  })
  function kind(row:Entry){
    return decisions.find(d=>d.value===row.status)?.label??(row.version?.automatic?'Automatic':'Named')
  }
  const matches=$derived.by(()=>{
    const terms=query.trim().toLowerCase().split(/\s+/)
    return entries.filter(row=>{
      const v=row.version
      if(filter==='Named'&&(!v||v.automatic)||filter==='Automatic'&&!v?.automatic||filter==='Decisions'&&!row.status)return false
      if(!query.trim())return true
      const text=[row.title,kind(row),row.note,v?.change,v?.name,v?.automatic?'automatic':v?'named':'reference',
        row.design?.scene,v?.scene,row.design?.file,v?.file,'frame '+row.frame,day.format(row.created),
        row.design?.recordedBy,row.status].join(' ').toLowerCase()
      return terms.every(term=>text.includes(term))
    })
  })
  const entry=$derived(matches.find(row=>row.key===selected)??matches[0])
  const version=$derived(entry?.version)
  const parent=$derived(version?.parent?byId.get(version.parent):undefined)
  const inPlace=$derived(!!scene?.headless&&!!version&&(version.id===base||(version.parent??null)===(base??null)))
  const restorePaused=$derived(inPlace&&!access?.live)

  function focus(input:HTMLInputElement){input.focus();input.select()}
  function reset(){
    opened=''
    confirm=undefined
    draft=blank()
    versions=[]
    designs=[]
    naming=false
    name=query=selected=error=''
    filter='All'
  }
  function close(){if(!busy)reset()}
  $effect(()=>{if(opened&&opened!==scope&&!busy)reset()})

  async function run(message:string,action:()=>Promise<void>){
    if(blocked)return
    busy=message
    error=''
    try{await action()}
    catch(e){error=reason(e)}
    finally{busy='';confirm=undefined}
  }
  async function load(){
    // A missing reference catalog must not hide recoverable scenes.
    const [history,catalog]=await Promise.allSettled([
      call<Version[]>('studio','versions',{threadId}),
      scene?call<Catalog>('studio','designs',identity):Promise.resolve({items:[]})
    ])
    if(history.status==='fulfilled')versions=history.value
    if(catalog.status==='fulfilled')designs=catalog.value.items
    error=[history,catalog].flatMap(r=>r.status==='rejected'?[reason(r.reason)]:[]).join(' ')
  }
  function select(key:string){
    confirm=undefined
    error=''
    selected=key
  }
  async function reveal(key:string){
    filter='All'
    query=''
    selected=key
    await tick()
    timeline?.querySelector('[aria-pressed=true]')?.scrollIntoView?.({block:'nearest',inline:'nearest'})
  }

  // The catalog carries no images. Share in-flight reads between the timeline
  // and the detail view, keeping only small canvases for scrolled references.
  const images=new Map<string,Promise<string>>()
  function imageFor(row:Entry){
    const {design,version}=row
    if(!design&&(!version||version.preview||versions.indexOf(version)<15))return Promise.resolve(version?.preview??'')
    const key=scope+row.key
    const pendingImage=images.get(key)
    if(pendingImage)return pendingImage
    const request=design
      ?call<{png:string}>('studio','design',{...identity,id:design.id})
      :call<{png?:string}>('studio','openVersion',{threadId,params:{action:'show',version:version!.id}})
    const result=request.then(data=>data.png??'').finally(()=>images.delete(key))
    images.set(key,result)
    return result
  }
  function thumbnail(canvas:HTMLCanvasElement,row:Entry){
    if(!window.IntersectionObserver)return
    let active=true
    const observer=new IntersectionObserver(([item])=>{
      if(!item.isIntersecting)return
      observer.disconnect()
      void draw().catch(()=>{}) // Keep the placeholder. The detail view reports read errors.
    })
    async function draw(){
      const png=await imageFor(row)
      if(!active||!png)return
      const image=new Image()
      image.src=imageURL(png)
      await image.decode()
      if(!active)return
      const scale=Math.min(1,160/Math.max(image.width,image.height))
      canvas.width=Math.max(1,Math.round(image.width*scale))
      canvas.height=Math.max(1,Math.round(image.height*scale))
      canvas.getContext('2d')!.drawImage(image,0,0,canvas.width,canvas.height)
      canvas.hidden=false
    }
    observer.observe(canvas.parentElement!)
    return ()=>{active=false;observer.disconnect()}
  }

  let preview=$state(''), previewError=$state(''), loading=$state(false)
  $effect(()=>{
    const row=entry
    preview=row?.version?.preview??''
    previewError=''
    loading=false
    if(!row||!opened)return
    let active=true
    loading=true
    // A live poll can replace scene without changing the selected image.
    untrack(()=>imageFor(row)).then(png=>{if(active&&png)preview=png})
      .catch(e=>{if(active)previewError=reason(e)})
      .finally(()=>{if(active)loading=false})
    return ()=>{active=false}
  })
  const image=$derived(draft.png??preview)

  async function saveVersion(){
    if(!scene||!owner||!name.trim())return
    const saved=await call<Version>('studio','checkpoint',{...identity,name:name.trim()})
    name=''
    naming=false
    versions=[saved,...versions]
    await load()
    await reveal('v'+saved.id)
    notify('Version saved')
  }
  function startDraft(png:string,label:string,at:number,checkpoint?:Draft['checkpoint']){
    draft={png:png.replace(/^data:image\/png;base64,/,''),label:label.slice(0,128),
      frame:at,checkpoint,snapshot:checkpoint===undefined?scene?.snapshot:undefined,note:'',status:'candidate'}
    confirm=undefined
    error=''
  }
  function captureView(){
    if(!capture||!scene)return
    try{startDraft(capture(),scene.active||scene.scene,frame??scene.frame)}
    catch(e){error=reason(e)}
  }
  async function importImage(file:File){
    const at=frame??scene!.frame
    const bitmap=await createImageBitmap(file)
    try{
      const canvas=document.createElement('canvas')
      const scale=Math.min(1,2048/Math.max(bitmap.width,bitmap.height))
      canvas.width=Math.max(1,Math.round(bitmap.width*scale))
      canvas.height=Math.max(1,Math.round(bitmap.height*scale))
      canvas.getContext('2d')!.drawImage(bitmap,0,0,canvas.width,canvas.height)
      startDraft(canvas.toDataURL('image/png'),file.name,at,false)
    }finally{bitmap.close()}
  }
  function editDecision(row:Entry){
    const design=row.design
    if(design){
      const {id,label,note,status,frame}=design
      draft={id,label,note,status,frame}
    }else if(preview&&row.version){
      startDraft(preview,row.title,row.frame,row.version.id)
    }
    error=''
  }
  async function saveDecision(){
    if(!deciding||!owner||!scene||!draft.label.trim())return
    const {id,frame,png,snapshot,status,note,label}=draft
    let key=id
    if(id){
      const catalog=await call<Catalog>('studio','setDesign',{...identity,id,status,note})
      designs=catalog.items
    }else{
      // Capture creates a named save. An import is image-only, and a decision
      // on history links to that exact version instead of saving today's scene.
      const checkpoint=changed?false:draft.checkpoint
      const saved=await call<Decision>('studio','saveDesign',{...identity,frame,png,label:label.trim(),status,note,checkpoint,snapshot})
      designs=[saved,...designs]
      key=saved.id
      // A vote on an automatic copy promotes it to a named save.
      if(saved.checkpoint)await load()
    }
    draft=blank()
    await reveal('d'+key)
    notify('Decision saved')
  }

  function ask(action:Action){
    confirm={action,key:entry.key,epoch:access?.epoch}
    error=''
  }
  async function apply(){
    if(!confirm||!entry||confirm.key!==entry.key||!owner)return
    const {action,epoch}=confirm
    if(action==='deleteDesign'){
      if(!entry.design)return
      const linked=!!version
      const catalog=await call<Catalog>('studio',action,{...identity,id:entry.design.id})
      designs=catalog.items
      if(linked)await load()
      return
    }
    if(!version)return
    const id=version.id
    if(action==='deleteVersion'){
      await call('studio',action,{threadId,version:id})
      versions=versions.filter(v=>v.id!==id)
      await load()
      return
    }
    if(action==='restore'&&(epoch!==access?.epoch||!inPlace||restorePaused))
      throw Error('The scene changed. Review this version again.')
    const desktop=scene&&!scene.headless
    const request=action==='restore'?{epoch,params:{action:'restore',version:id}}:{version:id}
    type Opened={desktopPreserved?:boolean;restored?:boolean;live?:boolean;syncError?:string}
    const openedScene=await call<Opened>('studio','openVersion',{...identity,...request})
    reset()
    if(desktop||openedScene.desktopPreserved)notify('Opening a branch. Your Blender window stays unchanged.')
    else if(openedScene.restored){
      notify('Scene restored. A recovery copy was saved.'+(openedScene.live?'':' Live edits are paused.')+
        (openedScene.syncError?' Refresh the preview.':''))
    }else notify('Opening a new branch')
    await refresh()
  }
</script>

<button class="sw-btn" aria-label="History" title="Studio history" aria-haspopup="dialog"
  disabled={blocked} onclick={()=>{opened=scope;void run('Loading history…',load)}}><History/><span>History</span></button>
{#if opened===scope}
  <Modal title="History" {close} width={820} plain>
    <div class="panel">
      <header>
        <h2>History</h2>
        {#if scene&&owner}
          {#if naming}
            <form class="name" onsubmit={e=>{e.preventDefault();void run('Saving version…',saveVersion)}}>
              <input aria-label="Version name" placeholder="Name this version" maxlength="100" bind:value={name}
                {@attach focus} disabled={!!busy}/>
              <button type="button" disabled={!!busy} onclick={()=>{naming=false;error=''}}>Cancel</button>
              <button class="primary" disabled={blocked||!name.trim()}>Save</button>
            </form>
          {:else}
            <div class="tools">
              <input hidden type="file" accept="image/*" bind:this={upload} onchange={()=>{
                const file=upload.files?.[0]
                upload.value=''
                if(file)void run('Opening image…',()=>importImage(file))
              }}/>
              <button disabled={blocked||editing} onclick={()=>upload.click()}><ImagePlus/>Import reference</button>
              {#if capture}
                <button disabled={blocked||editing} onclick={captureView}><Camera/>Capture view</button>
              {/if}
              <button class="primary" disabled={blocked||editing}
                onclick={()=>{confirm=undefined;error='';naming=true}}><Plus/>Save version</button>
            </div>
          {/if}
        {/if}
        <button class="icon" aria-label="Close" disabled={!!busy} onclick={close}><X/></button>
      </header>
      <div class="panes">
        <section aria-label="Timeline" class="history">
          <label class="search">
            <Search/>
            <input data-focus type="search" aria-label="Search history" placeholder="Search history" bind:value={query}
              disabled={editing||!!busy} oninput={()=>select('')}/>
          </label>
          <div class="filters" role="group" aria-label="Filter history">
            {#each filters as option}
              <button aria-pressed={filter===option} disabled={editing||!!busy}
                onclick={()=>{filter=option;select('')}}>{option}</button>
            {/each}
          </div>
          <div class="timeline" bind:this={timeline}>
            {#each matches as row,i (row.key)}
              {#if !i||day.format(row.created)!==day.format(matches[i-1].created)}
                <h3>{day.format(row.created)}</h3>
              {/if}
              <button class="row" aria-pressed={!draft.png&&entry?.key===row.key} disabled={editing||!!busy}
                onclick={()=>select(row.key)} data-status={row.status}>
                <span class="thumb">
                  {#if row.version?.preview&&!row.design}
                    <img loading="lazy" alt="" src={imageURL(row.version.preview)}/>
                  {:else}
                    <ImageOff/>
                    <canvas hidden aria-hidden="true" {@attach canvas=>thumbnail(canvas,row)}></canvas>
                  {/if}
                </span>
                <span class="caption">
                  <strong class="z-clip" title={row.title}>{row.title}</strong>
                  <span class="stamp">{kind(row)}{#if row.version&&base===row.version.id} · Current base{/if}</span>
                  <small class="z-clip">{time.format(row.created)} · Frame {row.frame}</small>
                </span>
              </button>
            {:else}
              {#if !busy&&entries.length}
                <button class="link" onclick={()=>reveal('')}>Clear filters</button>
              {/if}
            {/each}
          </div>
        </section>

        <section class="detail" aria-label="Preview">
          {#if entry||deciding}
            <div class="preview">
              {#if image}
                <img alt={draft.label||entry?.title||'Reference'} src={imageURL(image)}/>
              {:else if loading}
                <p role="status">Loading preview…</p>
              {:else}
                <ImageOff/><p>No saved preview</p>
              {/if}
            </div>
            {#if !draft.png&&previewError}<p class="danger" role="alert">{previewError}</p>{/if}
            {#if deciding}
              <form class="decision" onsubmit={e=>{e.preventDefault();void run('Saving decision…',saveDecision)}}>
                {#if draft.id}
                  <h3>{draft.label}</h3>
                {:else}
                  <input aria-label="Reference name" placeholder="Name this reference" maxlength="128"
                    bind:value={draft.label} disabled={!!busy} {@attach focus}/>
                {/if}
                <div class="choices" role="group" aria-label="Design decision">
                  {#each decisions as choice}
                    <button type="button" aria-pressed={draft.status===choice.value} data-status={choice.value}
                      disabled={!!busy} onclick={()=>draft.status=choice.value}>
                      <choice.icon/>{choice.label}
                    </button>
                  {/each}
                </div>
                <textarea aria-label="Decision note" placeholder="What should the agent keep or change?"
                  rows="2" bind:value={draft.note} maxlength="8000" disabled={!!busy}></textarea>
                <div class="actions">
                  <small class="z-fill">{draft.id?'':changed?'The scene has changed since capture.':draft.checkpoint===false?'Reference image only':
                    draft.checkpoint?'Linked to this version':'Includes a new scene version'}</small>
                  <button type="button" disabled={!!busy} onclick={()=>{draft=blank();error=''}}>Cancel</button>
                  <button class="primary" disabled={blocked||!draft.label.trim()}>
                    {draft.id?'Save changes':changed?'Save as reference':draft.status==='candidate'?'Save preference':'Save decision'}
                  </button>
                </div>
              </form>
            {:else if entry}
              <div class="info" data-status={entry.status}>
                <small><span class="stamp">{kind(entry)}</span> · {day.format(entry.created)} · {time.format(entry.created)} · Frame {entry.frame}</small>
                <h3>{entry.title}</h3>
                {#if version?.change&&version.change!==entry.title}<p>{version.change}</p>{/if}
                {#if entry.note}<p class="note">{entry.note}</p>{/if}
                {#if entry.design}
                  <small>{entry.design.recordedBy==='agent'?'Recorded by agent':'Recorded by owner'}
                    {#if version} · {version.automatic?'Automatic save':'Named save'}{version.name!==entry.title?' · '+version.name:''}
                    {:else if entry.design.checkpoint} · Version unavailable in this task
                    {:else} · Reference image{/if}
                  </small>
                {/if}
                {#if parent}<small>Branched from {parent.label||parent.name}</small>{/if}
              </div>
              {#if owner&&confirm&&confirm.key===entry.key}
                {const action=$derived(confirm.action)}
                <div class="confirm">
                  <p>{action==='deleteDesign'
                    ?'Delete this decision and its reference image?'+(version?' The scene version will stay in history.':'')
                    :action==='deleteVersion'?'Permanently delete this saved version?'
                    :action==='restore'?'Replace the current scene with this version? Studio saves a recovery copy first and resets sharing.'
                    :!scene?'Start a new scene from this version?'
                    :scene.headless?'Save a recovery copy and start a new branch? Sharing will end.'
                    :'Open a branch in Studio and end sharing? Your Blender window will stay unchanged.'}</p>
                  <div class="actions">
                    <button disabled={!!busy} onclick={()=>confirm=undefined}>Cancel</button>
                    <button class={['primary',{destructive:action.startsWith('delete')}]} disabled={blocked}
                      onclick={()=>run(action.startsWith('delete')?'Deleting…':action==='restore'?'Restoring scene…':'Opening branch…',apply)}>
                      {action==='deleteDesign'?'Delete decision':action==='deleteVersion'?'Delete version':
                        action==='restore'?'Restore scene':'Open branch'}
                    </button>
                  </div>
                </div>
              {:else if owner}
                <div class="actions">
                  {#if version}
                    <button class="primary" disabled={editing||blocked}
                      onclick={()=>ask('branch')}><GitBranch/>Branch from here</button>
                    {#if inPlace}
                      <button class="outline" disabled={editing||blocked||restorePaused}
                        onclick={()=>ask('restore')}><RotateCcw/>Restore</button>
                    {/if}
                  {/if}
                  {#if scene&&(entry.design||preview)}
                    <button class="outline" disabled={editing||blocked} onclick={()=>editDecision(entry)}>
                      {entry.design?'Edit decision':'Add decision'}
                    </button>
                  {/if}
                  {#if entry.design||version&&version.id!==base}
                    <button class="icon trash" disabled={editing||blocked} onclick={()=>ask(entry.design?'deleteDesign':'deleteVersion')}
                      title={entry.design?'Delete decision':'Delete version'} aria-label={entry.design?'Delete decision':'Delete version'}><Trash2/></button>
                  {/if}
                </div>
                {#if restorePaused}<p>Restore is paused. You can still open a branch.</p>{/if}
              {/if}
            {/if}
          {:else}
            <div class="empty">
              {#if busy}
                <History/>
              {:else if entries.length}
                <Search/><h3>No matches</h3><p>Try a different name, frame or note.</p>
              {:else if !error}
                <History/><h3>No history yet</h3>
                <p>{scene?'Save a version or import a reference. Automatic saves will appear here too.':
                  'Open a scene to save versions and view project references.'}</p>
              {/if}
            </div>
          {/if}
        </section>
      </div>
      {#if busy}<p class="message" role="status">{busy}</p>{/if}
      {#if error}<p class="message danger" role="alert">{error}</p>{/if}
    </div>
  </Modal>
{/if}

<style>
  .sw-btn{flex:none;color:#e6ecf6}
  @container (width < 420px){
    button.sw-btn{width:30px;padding:0}
    .sw-btn span{display:none}
  }
  .panel{
    --ink:#f3f5fa;--sub:#b6becd;--rule:#d5e1ff1c;--wash:#ffffff0c;
    --blue:var(--sw-blue,#b0ceff);--mark:var(--blue);
    background:var(--sw-panel,#1b1d22);color:var(--ink);color-scheme:dark;
    font:13px/1.45 var(--display);letter-spacing:-.012em;font-variant-numeric:tabular-nums;
  }
  .panel [data-status=approved]{--mark:#93e1bd}
  .panel [data-status=rejected]{--mark:#ffafa0}
  .panel button{display:flex;justify-content:center;align-items:center;gap:7px;padding:6px 10px;
    min-height:32px;border-radius:7px;color:#e7ebf4;font-weight:520;font-size:12.5px;white-space:nowrap}
  .panel button:enabled:hover{background:#ffffff12;color:#fff}
  .panel button.primary{background:var(--blue);color:#102039;font-weight:600}
  .panel button.primary:enabled:hover{background:#d0e3ff;color:#102039}
  .panel button.destructive,.panel button.destructive:enabled:hover{background:#ffb4a7;color:#3a1513}
  .panel button.icon{width:32px;flex:none;padding:0;color:var(--sub)}
  .panel .trash{margin-left:auto}
  .panel .trash:enabled:hover{color:#ffb4a7;background:#ffb4a71a}
  .outline{border:1px solid #dbe6ff2b;background:var(--wash)}
  .panel :is(button,input,textarea):focus-visible{outline:2px solid var(--blue);outline-offset:1px}
  .panel :global(svg){width:16px;height:16px;flex:none}
  .panel :is(p,h2,h3,small){margin:0;overflow-wrap:anywhere}
  .panel p,.panel small{color:var(--sub);font-size:12px;line-height:1.5;text-wrap:pretty}
  .panel h2,.detail h3{font-size:18px;letter-spacing:-.025em;line-height:1.3;font-weight:600}
  header,.tools,.actions,.name,.filters,.choices,.search{display:flex;align-items:center;gap:7px;min-width:0}
  header{padding:14px 14px 14px 20px;border-bottom:1px solid var(--rule);gap:12px}
  .panel header h2{margin-right:auto}
  .tools{gap:4px;flex-wrap:wrap}
  .name{flex:1;margin-left:10px}
  .name input{flex:1}
  .panel input:not([hidden]),.panel textarea,.search{
    min-width:0;border:1px solid #dbe6ff26;background:#111419a6;color:var(--ink);padding:7px 10px;
    border-radius:7px;font:inherit;line-height:1.4
  }
  .panel :is(input,textarea)::placeholder{color:#a9b2c3}
  .panes{display:grid;grid-template-columns:minmax(275px,36%) minmax(0,1fr);height:clamp(375px,68dvh,550px)}
  .history,.detail{min-height:0;min-width:0;display:flex;flex-direction:column}
  .history{border-right:1px solid var(--rule);padding-top:15px;background:#0d10151f}
  .search{margin:0 14px;color:var(--sub);gap:8px}
  .panel .search input:not([hidden]){padding:0;border:0;outline:none;flex:1;color:var(--ink);background:none}
  .search:focus-within{border-color:var(--blue)}
  .filters{gap:2px;justify-content:space-between;margin:9px 12px}
  .panel .filters button{font-size:12px;min-height:28px;padding:4px 7px;color:var(--sub)}
  .panel .filters button[aria-pressed=true]{background:#ffffff12;color:var(--ink)}
  .timeline,.detail{overflow:auto;overscroll-behavior:contain}
  .timeline{padding:0 9px 12px 21px;position:relative;flex:1}
  .timeline h3{padding:11px 0 6px 6px;font-size:12px;font-weight:550;color:var(--sub)}
  .timeline h3:first-child{padding-top:4px}
  .panel button.row{
    width:100%;position:relative;text-align:left;justify-content:flex-start;gap:11px;
    padding:7px;border:1px solid transparent;margin-bottom:3px;color:var(--ink);border-radius:9px
  }
  .row::before,.row::after{content:"";position:absolute;left:-10px}
  .row::before{width:1px;top:-3px;bottom:-4px;background:#c6d5ef2b}
  .row::after{width:6px;height:6px;border-radius:50%;transform:translateX(-2.5px);background:#8d98aa}
  .row[data-status]::after,.row[aria-pressed=true]::after{background:var(--mark)}
  .row[aria-pressed=true]::after{box-shadow:0 0 0 3px color-mix(in srgb,var(--mark) 18%,transparent)}
  .panel button.row[aria-pressed=true]{border-color:#a8cbff4d;background:#85baff1b}
  .panel .row:disabled{opacity:.72}
  .caption,.info,.decision{display:grid;grid-template-columns:minmax(0,1fr);gap:2px;min-width:0}
  .caption strong{font-size:13.5px;font-weight:580}
  .stamp{font-size:12px;font-weight:540;color:var(--mark)}
  .row:not([data-status]) .stamp{color:#d4dbea}
  .caption small{font-size:11.5px;font-weight:430}
  .thumb,.preview,.empty{display:flex;align-items:center;justify-content:center;flex-direction:column;
    color:var(--sub);gap:7px;overflow:hidden;border-radius:7px;background:#111318}
  .thumb{width:74px;height:62px;position:relative;flex:none}
  img,canvas{display:block;width:100%;height:100%;object-fit:contain}
  canvas[hidden]{display:none}
  .thumb canvas{position:absolute;inset:0;background:#111318}
  .panel .link{color:var(--blue)}
  .detail{gap:14px;padding:17px 18px 18px}
  .detail>*{flex-shrink:0}
  .preview{position:relative;flex:1 0 155px;border-radius:10px;box-shadow:inset 0 0 0 1px #ffffff08}
  .preview img{position:absolute;inset:0}
  .panel .preview :global(svg),.panel .empty :global(svg){width:26px;height:26px}
  .empty{flex:1;background:none;text-align:center;padding:20px}
  .empty h3{margin-top:5px;color:var(--ink)}
  .info{gap:5px}
  .info .note{font-size:13px;color:#e5e9f2;white-space:pre-wrap;max-height:6em;overflow:auto}
  .actions{flex-wrap:wrap}
  .decision,.confirm{display:grid;gap:10px}
  .choices{flex-wrap:wrap;padding:3px;gap:2px;border-radius:9px;background:#111418}
  .choices button{flex:1;color:var(--sub);padding:5px 7px}
  .panel .choices [aria-pressed=true]{background:color-mix(in srgb,var(--mark) 15%,transparent);color:var(--mark)}
  .decision textarea{resize:vertical;min-height:60px}
  .confirm .actions{justify-content:flex-end}
  .confirm p{color:#e9edf7;font-size:13px}
  .message{border-top:1px solid var(--rule);padding:9px 18px}
  .panel .danger{color:#ffb1a4}
  @media(max-width:735px){
    .panes{grid-template-columns:265px minmax(0,1fr)}
    .detail{padding:13px;gap:11px}
    .panel .filters button{padding-inline:5px}
    .choices button{font-size:12px}
    .choices :global(svg){display:none}
    .panel button{padding-inline:8px}
  }
  @media(max-width:645px){
    header{flex-wrap:wrap;padding:10px 13px;gap:6px}
    .tools,.name{flex:1 0 100%;order:1;margin:0}
    .tools button{flex:auto}
    .panes{height:auto;grid-template-columns:minmax(0,1fr)}
    .history{padding-top:10px;border-right:none;border-bottom:1px solid var(--rule)}
    .filters{margin-block:5px;justify-content:flex-start;gap:6px;flex-wrap:wrap}
    .timeline{display:flex;gap:5px;padding:3px 12px 9px;flex:auto}
    .panel button.row{flex:0 0 min(225px,90%);margin:0;padding:5px}
    .timeline h3,.row::before,.row::after{display:none}
    .thumb{width:58px;height:52px}
    .preview{flex-basis:clamp(140px,30dvh,280px)}
    .detail{overflow:visible}
    .choices button{min-width:max-content}
  }
</style>
