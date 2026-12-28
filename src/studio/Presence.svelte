<script lang="ts">
  import { onDestroy } from 'svelte'
  import { Crosshair, MapPin, MessageSquarePlus, MousePointer2, Trash2, X } from 'lucide-svelte'
  import { call } from '../bridge'
  import type { Pin, Scene, Trace } from './scene'
  import type { viewport as createViewport } from './viewport.mjs'

  let { scene, viewport, pins, onpins, threadId, actor, frame, seek, compose, notify, writable, prepare, ready=true }:{
    scene:Scene; viewport:ReturnType<typeof createViewport>; pins:Pin[]
    onpins:(pins:Pin[])=>Promise<void>; threadId:string; actor:(id:string)=>string
    frame:number; seek:(n:number)=>void; compose:(s:string)=>void; notify:(s:string)=>void
    writable:boolean; prepare:()=>void; ready?:boolean
  } = $props()

  let open=$state(false), placing=$state(false), saving=$state(false)
  let follow=$state(''), text=$state(''), active=$state(''), draft=$state.raw<Pin>()
  const palette=['#9ce5c3','#ffbf96','#c9b7ff','#fb9fbf','#a3dfff','#f8d883','#f2a9ff','#aff3f2','#edff9e']
  const scoped=$derived(pins.filter(p=>p.scene===scene.scene&&p.file===scene.file))
  // The parent publishes the saved pin before the save promise resolves.
  const markers=$derived(draft&&!scoped.some(pin=>pin.id===draft?.id)?[...scoped,draft]:scoped)
  const members=$derived([scene.owner??threadId,...(scene.collab?.guests??[])])
  type Feed={revision:string;events:Trace[];code?:string}
  let feed=$state.raw<Feed>(), trails=$state(true), connecting=$state(false)
  let now=$state(Date.now())
  const identity=$derived({threadId,session:scene.session,ticket:scene.ticket,file:scene.file,scene:scene.scene})
  const color=(id:string)=>id==='Script'?'#a3dfff':id==='Blender'?'#ffbf96':id==='You'?'#f8d883':
    palette[Math.max(0,members.indexOf(id))%palette.length]
  const events=$derived((feed?.events??[]).map(e=>({...e,color:color(e.actor)})))
  const history=$derived(events.filter(e=>e.phase==='applied'||e.phase==='external').slice(-6).reverse())
  function caption(e:Trace){
    const phase={inspect:'Inspecting',working:'Working',applied:'Applied',failed:'Failed',external:'Reported'}[e.phase]
    return (e.phase==='inspect'?e.detail:phase+' · '+e.detail)+' · '+e.name
  }
  // Keyed by the scene ticket. Keep a single request in flight and sleep
  // while hidden. A late poll cannot undo a more recent script toggle.
  $effect(()=>{
    const key=scene.ticket
    let stopped=false, timer:number
    async function poll(){
      if(stopped||key!==scene.ticket)return
      if(!document.hidden&&!connecting){
        const previous=feed
        try{
          const next=await call<Feed|null>('studio','canvasActivity',{...identity,revision:previous?.revision})
          if(!stopped&&next&&previous===feed)feed=next
        }catch{/* The Studio status monitor handles disconnects. */}
      }
      if(!stopped)timer=window.setTimeout(poll,document.hidden?1000:agents.length||feed?.code?180:420)
    }
    timer=window.setTimeout(poll,0)
    return ()=>{stopped=true;clearTimeout(timer)}
  })
  async function script(enabled:boolean){
    connecting=true
    try {
      feed=await call<Feed>('studio','scriptTrace',{...identity,enabled})
    } catch(e){notify(String(e))}
    finally{connecting=false}
  }
  const agents=$derived.by(()=>{
    const since=Math.max(now,Date.now())-30000
    const list=new Map<string,{actor:string;name:string;angle?:string;at:number;color:string;recorded:boolean;label:string}>()
    for(const a of scene.collab?.presence??[]){
      if(a.at<=since)continue
      const label=[a.proposed?'Proposed':'',a.detail||a.op,a.name,a.angle].filter(Boolean).join(' · ')
      list.set(a.actor,{...a,color:color(a.actor),recorded:false,label})
    }
    for(const e of events){
      const prior=list.get(e.actor)
      if(e.at<=since||prior&&prior.at>e.at)continue
      const angle=prior?.name===e.name?prior.angle:undefined
      list.set(e.actor,{...e,angle,label:caption(e),recorded:true})
    }
    return [...list.values()]
  })
  $effect(()=>{
    const list=agents
    if (!list.length) return
    const expiry=Math.min(...list.map(a=>a.at))+30000
    const timer=window.setTimeout(()=>now=Date.now(),Math.max(0,expiry-Date.now()))
    return ()=>clearTimeout(timer)
  })
  $effect(()=>{
    if (follow&&!agents.some(a=>a.actor===follow)) follow=''
  })

  // Project into the existing DOM nodes. Camera motion and playback never
  // invalidate the component tree or trigger a second animation loop.
  const labels=new Map<string,HTMLElement>()
  function label(key:string) {
    return (node:HTMLElement)=>{
      labels.set(key,node)
      return ()=>{labels.delete(key)}
    }
  }
  function position(key:string, visible:boolean, x:number, y:number) {
    const node=labels.get(key)
    if (!node) return
    node.style.visibility=visible?'visible':'hidden'
    if (visible) node.style.transform='translate3d('+x.toFixed(1)+'px,'+y.toFixed(1)+'px,0)'
  }
  function describe(key:string,event:Trace){
    const node=labels.get(key)?.querySelector('small')
    if(node&&node.dataset.event!==event.id){
      node.dataset.event=event.id
      node.textContent=caption(event)
    }
  }
  function navigate(){follow=''}
  $effect(()=>{
    viewport?.presence?.(ready?{agents,events,trails,describe,pins:markers,follow,position,navigate,place:placing?place:undefined}:null)
  })
  onDestroy(()=>viewport?.presence?.(null))

  function close(){
    placing=open=false
    draft=undefined
    active=text=''
  }
  function start(){
    prepare()
    close()
    navigate()
    placing=true
  }
  function place(hit?:Pick<Pin,'name'|'part'|'face'|'weights'|'vertices'|'triangle'>){
    const item=hit&&scene.objects.find(o=>o.name===hit.name)
    if (!hit||!item){notify('Choose a visible mesh surface.');return}
    draft={...hit,uid:item.uid,id:crypto.randomUUID(),author:threadId,scene:scene.scene,file:scene.file,frame,text:''}
    placing=false
    open=true
  }
  async function save(next:Pin[]){
    if (saving) return
    saving=true
    try {
      await onpins(next)
      close()
    } catch (e) {notify(String(e))}
    finally {saving=false}
  }
  function locate(pin:Pin){
    if (!viewport.focusPin(pin)){notify('The surface changed or is hidden. Check the mesh before using this pin.');return}
    if (scene.playback&&pin.frame>=scene.playback.start&&pin.frame<=scene.playback.end) seek(pin.frame)
    close()
  }
  function share(pin:Pin){
    compose('Studio pin on '+JSON.stringify(pin.name)+' · frame '+pin.frame+' · '+JSON.stringify(pin.file)+'\n'+pin.text)
    close()
  }
  function track(id:string){
    follow=follow===id?'':id
    close()
  }
</script>

<svelte:window onblur={navigate} onkeydown={e=>{if(e.key==='Escape'&&!saving&&(open||placing))close()}}/>

{#if ready}
  <div class={['markers',{placing}]}>
    {#each agents as a,i (a.actor)}
      <div class={['cursor',{following:follow===a.actor}]} {@attach label(a.actor)} style:--tint={a.color}
        style:--offset={agents.slice(0,i).filter(b=>b.name===a.name).length*42+'px'}>
        <svg width="24" height="24" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M1 1 22.25 6.69 6.69 22.25Z" stroke-width="1.5" stroke-linejoin="round"/>
        </svg>
        <span class="z-clip">{actor(a.actor)}<small class="z-clip">{a.label}</small></span>
      </div>
    {/each}
    {#each markers as pin,i (pin.id)}
      <button class="pin" {@attach label('pin-'+pin.id)} title={pin.text||'New surface pin'}
        disabled={saving||!!draft} aria-pressed={active===pin.id||draft===pin}
        onclick={()=>{active=pin.id;open=true}}>{i+1}</button>
    {/each}
  </div>
{/if}

<div class={['dock',{open}]}>
  {#if placing}
    <div class="sw-line"><span>Click a mesh to pin a note</span><button title="Cancel pin" onclick={close}><X/></button></div>
  {:else if !open}
    <div class="sw-line">
      <button title="Surface pins and agent activity" aria-expanded={open} onclick={()=>open=true}>
        <MapPin/>{scoped.length||'Pins'}
      </button>
      {#if follow}
        <button class="watch" title="Stop following" onclick={navigate}><Crosshair/><span class="z-clip">{actor(follow)}</span><X/></button>
      {:else if agents.length}
        <button title="Follow agent activity" onclick={()=>open=true}><MousePointer2/>{agents.length}</button>
      {/if}
    </div>
  {:else}
    <div class="sw-line">
      <strong class="z-fill">{draft?'New surface pin':active?'Surface pin':'Pins and activity'}</strong>
      <button disabled={saving} title="Close pins" onclick={close}><X/></button>
    </div>
    {#if draft}
      <form onsubmit={e=>{e.preventDefault();if(draft&&text.trim())void save([...pins,{...draft,text:text.trim()}])}}>
        <small>{draft.name} · Frame {draft.frame}</small>
        <textarea aria-label="Surface note" bind:value={text} maxlength="500" placeholder="Describe the change here…" rows="3"></textarea>
        <button class="sw-primary" disabled={saving||!ready||!writable||!text.trim()}>Save pin</button>
      </form>
    {:else}
      {#if !active}
        {#each agents as a (a.actor)}
          <button class="row" title={'Follow '+actor(a.actor)} aria-pressed={follow===a.actor}
            onclick={()=>track(a.actor)}>
            <i style:color={a.color}><Crosshair/></i>
            <span class="z-clip">{actor(a.actor)} · {a.label}</span>
          </button>
        {/each}
        <label class="sw-line row"><input type="checkbox" bind:checked={trails}/> Show edit trails</label>
        {#if history.length}
          <details class="entry">
            <summary>Recent edits</summary>
            {#each history as item}
              <div class="record"><small style:color={item.color}>{actor(item.actor)} · Frame {item.frame}</small>
                <div>{caption(item)}</div>
              </div>
            {/each}
          </details>
        {/if}
        {#if !scene.guest}
          {#if feed?.code}
            <div class="entry">
              <small>The task agent can now find this setup via inspect. For your own script, start with this same saved scene open and call trace.close() when done.</small>
              <textarea readonly rows="4" aria-label="Python setup" value={feed.code} onfocus={e=>e.currentTarget.select()}></textarea>
              <button class="sw-btn" disabled={connecting} onclick={()=>script(false)}>Disconnect script</button>
            </div>
          {:else}
            <button class="sw-btn row" disabled={connecting} onclick={()=>script(true)}>Link Python script</button>
          {/if}
        {/if}
        <button class="sw-btn row" disabled={!writable||!ready||saving} onclick={start}><MapPin/>Place surface pin</button>
      {/if}
      {#each scoped as pin,i (pin.id)}
        {#if !active||active===pin.id}
          <div class="entry">
            <small>{i+1} · {pin.name} · Frame {pin.frame}</small>
            <div>{pin.text}</div>
            <div class="sw-line">
              <button title="Locate pin" disabled={!ready} onclick={()=>locate(pin)}><Crosshair/>Locate</button>
              <button title="Add pin to draft" disabled={!writable} onclick={()=>share(pin)}><MessageSquarePlus/>Draft</button>
              {#if writable&&(!scene.guest||pin.author===threadId)}
                <button title="Delete pin" disabled={saving} onclick={()=>save(pins.filter(p=>p.id!==pin.id))}><Trash2/></button>
              {/if}
            </div>
          </div>
        {/if}
      {/each}
    {/if}
  {/if}
</div>

<style>
  .markers{position:absolute;inset:0;overflow:hidden;pointer-events:none}
  .markers button,.cursor{position:absolute;top:0;left:0;visibility:hidden}
  .markers button{pointer-events:auto}
  .markers.placing button,.markers button:disabled{pointer-events:none}
  .markers .pin{background:#ffda9a;color:#301e09;border:2px solid #fff7ed;border-radius:50%;font-size:11px;font-weight:700;
    width:23px;min-height:23px;padding:0;margin:-11px;box-shadow:0 2px 5px #14100877}
  .markers .pin:enabled:hover,.markers .pin[aria-pressed=true]{background:#fff;color:#261d0f;border-color:#e8a332}
  /* Only the caption stacks. Keep each arrow tip on its projected target
     and let pointer input reach the canvas. Follow is explicit in the dock. */
  .cursor{display:flex;align-items:start;max-width:220px;margin:-1px;pointer-events:none;user-select:none}
  .cursor svg{flex:none;fill:var(--tint);stroke:#21252f;filter:drop-shadow(0 1px 2px #0006)}
  .cursor span{margin:calc(16px + var(--offset)) 0 0 -6px;padding:3px 6px;border-radius:0 6px 6px;background:var(--tint);color:#171a20;font-size:11px;font-weight:500}
  .cursor small{display:block;color:inherit;font-size:10px;opacity:.86}
  .record{margin:6px 0}
  summary{cursor:pointer}
  .cursor.following span{outline:2px solid white}
  .dock{position:absolute;bottom:12px;left:12px;max-width:calc(100% - 24px);padding:3px 5px;
    background:#15191fea;border:1px solid var(--sw-line);border-radius:10px;font-size:12px}
  .dock.open{width:min(290px,calc(100% - 24px));max-height:70%;overflow:auto;padding:8px 10px}
  .dock .sw-line{gap:3px}
  .dock .watch{color:var(--sw-blue);max-width:180px}
  .row{width:100%;margin-top:5px}
  .row i{display:flex}
  .row[aria-pressed=true]{background:var(--sw-accent)}
  form,.entry{display:grid;gap:6px;overflow-wrap:anywhere;margin-top:9px}
  .entry{border-top:1px solid var(--sw-line);padding-top:9px}
  textarea{font:inherit;resize:vertical;background:#12151b;border-radius:6px;border:1px solid var(--sw-line);padding:8px;color:white}
</style>
