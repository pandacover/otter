<script lang="ts">
  import { onDestroy } from 'svelte'
  import { ArrowUp, Crosshair, MessageSquarePlus, Trash2, X } from 'lucide-svelte'
  import { call } from '../bridge'
  import type { Pin, Scene, SurfaceAnchor, Trace } from './scene'
  import type { viewport as createViewport } from './viewport.mjs'

  let {scene,viewport,pins,onpins,threadId,actor,frame,seek,feedback,notify,writable,prepare,
    ready=true,following,onfollow}:{
    scene:Scene; viewport:ReturnType<typeof createViewport>; pins:Pin[]
    onpins:(pins:Pin[])=>Promise<void>; threadId:string; actor:(id:string)=>string
    frame:number; seek:(n:number)=>void; compose:(s:string)=>void; notify:(s:string)=>void
    feedback:(text:string,image?:string,id?:string)=>Promise<void>
    following:boolean; onfollow:(value:boolean)=>void
    writable:boolean; prepare:()=>void; ready?:boolean
  } = $props()

  let placing=$state(false), browsing=$state(false), saving=$state(false)
  let pending=$state.raw<Pin>(), active=$state(''), text=$state('')
  let card:HTMLDivElement, resume=false, destroyed=false
  const scoped=$derived(pins.filter(p=>p.scene===scene.scene&&p.file===scene.file))
  const markers=$derived(pending&&!scoped.some(p=>p.id===pending?.id)?[...scoped,pending]:scoped)
  const focused=$derived(pending??scoped.find(p=>p.id===active))
  const scope=$derived(JSON.stringify([threadId,scene.session,scene.ticket,scene.file,scene.scene]))

  type Feed={revision:string;events:Trace[]}
  type Agent={actor:string;name:string;angle?:string;at:number;color:string;recorded:boolean;label:string}
  const palette=['#9ce5c3','#ffbf96','#c9b7ff','#fb9fbf','#a3dfff','#f8d883','#f2a9ff','#aff3f2','#edff9e']
  const members=$derived([scene.owner??threadId,...(scene.collab?.guests??[])])
  const color=(id:string)=>id==='Script'?'#a3dfff':id==='Blender'?'#ffbf96':
    palette[Math.max(0,members.indexOf(id))%palette.length]
  let feed=$state.raw<Feed>(), now=$state(Date.now())
  const events=$derived((feed?.events??[]).filter(e=>e.actor!=='You').map(e=>({...e,color:color(e.actor)})))
  function caption(e:Trace){
    const phase={inspect:'',working:'Working',applied:'Applied',failed:'Failed',external:''}[e.phase]
    return [phase,e.detail,e.name].filter(Boolean).join(' · ')
  }

  // Activity is independent of GLB revisions. Keep the last cursor in motion
  // throughout a decode, but never carry it into a different session.
  $effect(()=>{
    const key=scope
    feed=undefined
    resume=saving=false
    close()
    let stopped=false, timer:number
    async function poll(){
      if(stopped||key!==scope)return
      if(!document.hidden){
        try{
          const {session,ticket,file,scene:name}=scene
          const next=await call<Feed|null>('studio','canvasActivity',
            {threadId,session,ticket,file,scene:name,revision:feed?.revision})
          if(!stopped&&next&&key===scope)feed=next
        }catch{/* Studio handles connection recovery. */}
      }
      if(!stopped)timer=window.setTimeout(poll,document.hidden?1000:agents.length?140:360)
    }
    timer=window.setTimeout(poll,0)
    return ()=>{stopped=true;clearTimeout(timer)}
  })

  const agents=$derived.by(()=>{
    const since=Math.max(now,Date.now())-30000
    const list=new Map<string,Agent>()
    for(const a of scene.collab?.presence??[]){
      if(a.at<=since||a.actor==='You')continue
      const label=[a.detail||a.op,a.name,a.angle].filter(Boolean).join(' · ')
      list.set(a.actor,{...a,color:color(a.actor),recorded:false,label})
    }
    for(const e of events){
      const prior=list.get(e.actor)
      if(e.at<=since||prior&&prior.at>e.at)continue
      const angle=prior?.name===e.name?prior.angle:undefined
      list.set(e.actor,{...e,angle,label:caption(e),recorded:true})
    }
    const work=scene.collab?.active
    if(work&&work.actor!=='You'&&!list.has(work.actor)){
      list.set(work.actor,{...work,color:color(work.actor),at:Infinity,recorded:false,label:'Working · '+work.name})
    }
    return [...list.values()].sort((a,b)=>b.at-a.at)
  })
  const follow=$derived(following?(scene.collab?.active?.actor??agents[0]?.actor):undefined)
  $effect(()=>{
    const expiry=Math.min(...agents.map(a=>a.at))+30000
    if(!Number.isFinite(expiry))return
    const timer=window.setTimeout(()=>now=Date.now(),Math.max(0,expiry-Date.now()))
    return ()=>clearTimeout(timer)
  })

  // Move mounted labels and the open comment in the viewport's render pass.
  // Panning, playback and new activity should never replace a focused input.
  const labels=new Map<string,HTMLElement>()
  function label(key:string) {
    return (node:HTMLElement)=>{
      labels.set(key,node)
      return ()=>{labels.delete(key)}
    }
  }
  function position(key:string, visible:boolean, x:number, y:number, width:number, height:number) {
    const node=labels.get(key)
    if(!node)return
    node.classList.toggle('visible',!!visible)
    if(visible){
      node.style.transform='translate3d('+x.toFixed(1)+'px,'+y.toFixed(1)+'px,0)'
      node.classList.toggle('left',x>width-212)
      node.classList.toggle('above',y>height-60)
    }else node.style.removeProperty('transform')
    if(card&&focused&&key==='pin-'+focused.id){
      card.classList.toggle('left',visible&&x>width/2)
      card.style.setProperty('--x',visible?x+'px':'0px')
      card.style.setProperty('--y',visible?y+'px':'100cqh')
    }
  }
  function describe(key:string,event:Trace){
    const node=labels.get(key)?.querySelector('small')
    if(node&&node.dataset.event!==event.id){
      node.dataset.event=event.id
      node.textContent=caption(event)
    }
  }
  function navigate(){
    resume=false
    if(following)onfollow(false)
  }
  $effect(()=>{
    viewport?.presence?.({agents,events,trails:false,describe,pins:markers,follow,position,navigate,
      focused:focused?.id,place:placing&&ready?place:undefined})
  })
  onDestroy(()=>{
    destroyed=true
    viewport?.presence?.(null)
  })

  function close(){
    placing=browsing=false
    pending=undefined
    active=text=''
    if(resume)onfollow(true)
    resume=false
  }
  function start(){
    browsing=false
    const live=following
    prepare()
    resume=live
    if(following)onfollow(false)
    placing=true
  }
  function place(hit?:SurfaceAnchor){
    const item=hit&&scene.objects.find(o=>o.name===hit.name)
    if(!hit||!item){notify('Choose a visible mesh surface.');return}
    pending={...hit,uid:item.uid,id:crypto.randomUUID(),author:threadId,scene:scene.scene,file:scene.file,frame,text:''}
    placing=false
  }
  function select(pin:Pin){
    if(!active&&following){resume=true;onfollow(false)}
    browsing=false
    active=pin.id
  }
  function locate(pin:Pin){
    prepare()
    if(scene.playback&&pin.frame>=scene.playback.start&&pin.frame<=scene.playback.end)seek(pin.frame)
    if(!viewport.focusPin(pin))notify('This surface changed or is hidden.')
  }
  function message(pin:Pin){
    const lines=['Studio comment on '+JSON.stringify(pin.name)+' · frame '+pin.frame+' · '+
      JSON.stringify(pin.scene)+' · '+JSON.stringify(pin.file)]
    if(pin.worldAtCapture)lines.push('Blender world XYZ at capture '+JSON.stringify(pin.worldAtCapture))
    if(pin.normalAtCapture)lines.push('Surface normal XYZ at capture '+JSON.stringify(pin.normalAtCapture))
    return [...lines,pin.text].join('\n')
  }
  async function submit(pin:Pin, remove=false){
    if(saving||!writable||!pin.text&&(!ready||!text.trim()))return
    const key=scope
    saving=true
    try{
      if(remove)await onpins(pins.filter(p=>p.id!==pin.id))
      else{
        if(!pin.text){
          pin={...pin,text:text.trim()}
          await onpins([...pins,pin])
          if(destroyed||scope!==key)return
          // The pin is already saved if delivery fails. Retry only the message.
          pending=pin
        }
        await feedback(message(pin),undefined,pending?pin.id:undefined)
      }
      if(!destroyed&&scope===key)close()
    }catch(e){if(!destroyed&&scope===key)notify(String(e))}
    finally{if(scope===key)saving=false}
  }
</script>

<svelte:window onkeydown={e=>{
  if(e.key==='Escape'&&!saving&&(focused||placing||browsing)){
    e.preventDefault()
    e.stopPropagation()
    close()
  }
}}/>

<div class="presence">
  {#each agents as a,i (a.actor)}
    <div class="cursor" {@attach label(a.actor)} style:--tint={a.color} style:--row={i}
      style:--offset={agents.slice(0,i).filter(b=>b.name===a.name).length*44+'px'}>
      <svg width="19" height="21" viewBox="0 0 19 21" aria-hidden="true">
        <path d="M1 1 17.7 11.4 10 12.6 6.5 19.6Z" stroke-width="1.5" stroke-linejoin="round"/>
      </svg>
      <span><strong class="z-clip">{actor(a.actor)}</strong><small class="z-clip">{a.label}</small></span>
    </div>
  {/each}

  {#each markers as pin,i (pin.id)}
    <button class="pin" {@attach label('pin-'+pin.id)} title={pin.text||'New comment'}
      aria-label={'Comment '+(i+1)+' on '+pin.name} aria-pressed={pin.id===focused?.id}
      disabled={saving||placing||!!pending} onclick={()=>select(pin)}>{i+1}</button>
  {/each}

  {#if focused}
    {@const pin=focused}
    <div class="note" bind:this={card}>
      <div class="line">
        <strong class="z-clip">{pin.name}</strong>
        <span class="frame">Frame {pin.frame}</span>
        <button title="Close comment" disabled={saving} onclick={close}><X/></button>
      </div>
      {#if pending}
        <form onsubmit={e=>{e.preventDefault();if(text.trim())void submit(pin)}}>
          <textarea aria-label="Surface comment" bind:value={text} maxlength="1000" rows="2"
            readonly={saving||!!pin.text} placeholder="What should change here?"
            {@attach node=>node.focus({preventScroll:true})}
            onkeydown={e=>{
              if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing){
                e.preventDefault()
                e.currentTarget.form?.requestSubmit()
              }
            }}></textarea>
          <div class="line actions">
            {#if pin.text&&!saving}<small>Saved here. Delivery failed.</small>{/if}
            <button class="send" disabled={saving||!ready||!writable||!text.trim()}>
              {saving?'Sending…':pin.text?'Retry send':'Send comment'}<ArrowUp/>
            </button>
          </div>
        </form>
      {:else}
        <p>{pin.text}</p>
        <div class="line">
          <button title="Locate pin" disabled={!ready||saving} onclick={()=>locate(pin)}><Crosshair/>Locate</button>
          {#if writable&&(!scene.guest||pin.author===threadId)}
            <button title="Delete comment" disabled={saving} onclick={()=>submit(pin,true)}><Trash2/></button>
          {/if}
          {#if writable}
            <button class="share" disabled={saving} onclick={()=>submit(pin)}>Send to agent<ArrowUp/></button>
          {/if}
        </div>
      {/if}
    </div>
  {:else if browsing}
    <div class="comments">
      <div class="line">
        <strong>Comments</strong>
        <button title="Close comments" onclick={close}><X/></button>
      </div>
      {#each scoped as pin,i (pin.id)}
        <button class="entry" onclick={()=>select(pin)}>
          <span>{i+1}</span><span class="z-clip">{pin.text}</span>
          <span class="frame">{pin.frame}</span>
        </button>
      {/each}
    </div>
  {:else if placing}
    <div class="dock line">
      <span>Click a surface to comment</span>
      <button title="Cancel comment" onclick={close}><X/></button>
    </div>
  {:else if scoped.length||writable}
    <div class="dock line">
      {#if writable}
        <button title="Place a surface comment" disabled={!ready} onclick={start}><MessageSquarePlus/>Comment</button>
      {/if}
      {#if scoped.length}
        <button class="count" title="View comments" onclick={()=>browsing=true}>{scoped.length}</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .presence{
    position:absolute;inset:0;container-type:size;overflow:hidden;pointer-events:none;
    --ink:#f2f5fa;--paper:#181c24f5;--amber:#ffda9a;--edge:#ffffff20;
    font-size:12px;color:var(--ink)
  }
  .presence button{display:flex;align-items:center;justify-content:center;gap:6px;min-height:28px;padding:5px 7px;
    border-radius:7px;font-size:12px;font-weight:520;white-space:nowrap}
  .presence button:enabled:hover{background:#ffffff12;color:white}
  .presence button:focus-visible,.presence textarea:focus-visible{outline:2px solid var(--sw-blue,#acccff);outline-offset:1px}
  .presence :global(svg.lucide){width:15px;height:15px;flex:none}
  .presence .pin{
    position:absolute;top:0;left:0;visibility:hidden;margin:-23px 0 0 -3px;min-width:24px;min-height:24px;
    padding:0 5px;border-radius:12px 12px 12px 3px;border:1.5px solid #fff7ed;
    background:var(--amber);color:#301e09;font-size:11px;font-weight:670;
    box-shadow:0 2px 7px #18100766;pointer-events:auto;font-variant-numeric:tabular-nums
  }
  .pin:global(.visible){visibility:visible}
  .presence .pin:disabled{pointer-events:none;opacity:1}
  .presence .pin:enabled:hover,.presence .pin[aria-pressed=true]{
    color:#301e09;background:white;box-shadow:0 0 0 3px #ffda9a66,0 3px 8px #18100755
  }
  .cursor{position:absolute;top:calc(12px + var(--row)*44px);left:12px;user-select:none;max-width:calc(100% - 24px)}
  .cursor:global(.visible){top:0;left:0}
  .cursor svg{display:none;position:absolute;left:-1px;top:-1px;fill:var(--tint);stroke:#181c24;filter:drop-shadow(0 1px 2px #0005)}
  .cursor:global(.visible) svg{display:block}
  .cursor span{
    display:grid;max-width:min(192px,70cqw);padding:4px 8px;line-height:1.35;border-radius:8px;
    color:var(--ink);background:var(--paper);border:1px solid var(--edge);box-shadow:0 2px 8px #0002
  }
  .cursor:global(.visible) span{transform:translate(14px,calc(15px + var(--offset)));border-top-left-radius:2px}
  .cursor:global(.visible):global(.left) span{translate:calc(-100% - 22px) 0}
  .cursor:global(.visible):global(.above) span{margin-top:calc(-60px - var(--offset)*2)}
  .cursor strong{color:var(--tint);font-weight:600;font-size:11px}
  .cursor small{font-size:10.5px;color:#d0d7e2}
  .dock,.comments,.note{
    position:absolute;left:14px;bottom:14px;max-width:calc(100% - 28px);padding:4px;pointer-events:auto;
    border-radius:12px;border:1px solid var(--edge);box-shadow:0 5px 20px #080e1b30;background:var(--paper)
  }
  .line{display:flex;gap:4px;align-items:center}
  .line strong{flex:1;min-width:0;font-weight:600}
  .dock>span{padding-left:8px}
  .presence .count{min-width:26px;background:#ffda9a18;color:var(--amber);font-variant-numeric:tabular-nums}
  .comments,.note{width:268px;max-height:calc(100% - 28px);overflow:auto;padding:8px 10px}
  .note{
    inset:0 auto auto 0;--side:calc(var(--x,0px) + 18px);
    transform:translate3d(clamp(14px,var(--side),100cqw - 100% - 14px),
      clamp(14px,var(--y,100cqh) - 28px,100cqh - 100% - 14px),0)
  }
  .note:global(.left){--side:calc(var(--x) - 100% - 18px)}
  .note p{color:inherit;overflow-wrap:anywhere;white-space:pre-wrap;line-height:1.5;margin:7px 0 12px}
  .frame{font:11px var(--mono,monospace);color:var(--sw-muted,#a7adba);white-space:nowrap}
  .presence .entry{display:grid;grid-template-columns:20px minmax(0,1fr) auto;width:100%;text-align:left;padding:8px 4px}
  .entry span:first-child{color:var(--amber)}
  textarea{
    display:block;width:100%;box-sizing:border-box;margin:7px 0 9px;resize:vertical;max-height:40cqh;
    background:#0002;border:1px solid var(--edge);border-radius:7px;padding:8px;color:inherit;font:inherit;line-height:1.5
  }
  .actions small{font-size:11px;color:var(--amber)}
  .presence .send,.presence .share{margin-left:auto}
  .presence .send{background:var(--sw-blue,#acccff);color:#102038;padding-inline:10px}
  .presence .send:enabled:hover{background:#c1daff;color:#102038}
</style>
