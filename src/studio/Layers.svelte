<script lang="ts">
  import { Copy, Layers, RefreshCw, Trash2, Eye, EyeOff } from 'lucide-svelte'
  import { reason } from '../session'
  import type { Item, Scene, Vector } from './scene'
  import type { viewport as createViewport } from './viewport.mjs'
  type Track = {index:number;name:string;mute:boolean;editable:boolean;duplicate:boolean;
    action:string;blend:string;influence:number;start:number;end:number}
  type Stack = {token:string;active?:string;canPush:boolean;reason:string;tracks:Track[]}
  let {scene,object,viewport,frame,busy,inspect,apply}:{
    scene:Scene;object:Item;viewport:ReturnType<typeof createViewport>;frame:number;busy:boolean
    inspect:(params:Record<string,unknown>)=>Promise<Stack>;apply:(params:Record<string,unknown>)=>Promise<void>
  }=$props()
  let data=$state.raw<Stack>(), reading=$state(false), reload=$state(0), index=$state(-1)
  let error=$state(''), notice=$state(''), confirm=$state(false)
  let onion=$state(false), trail=$state(false), step=$state(3)
  let bone=$state(''), name=$state(''), value=$state<Vector>([0,0,0])
  const source=$derived(JSON.stringify([scene.ticket,object.uid,scene.snapshot]))
  const locked=$derived(busy||reading||!!data?.reason)
  const current=$derived(data?.tracks[index])
  let blend=$derived(current?.blend)
  let amount=$derived(Math.round((current?.influence??1)*100))
  const canPlay=$derived(!!scene.playback&&viewport.canPlay())
  const targetName=$derived(object.name)
  const firstFrame=$derived(scene.playback?.start), lastFrame=$derived(scene.playback?.end)
  const available=$derived(scene.end-scene.start>=2)
  let start=$derived(scene.start), end=$derived(scene.end), peak=$derived(Math.floor((start+end)/2))
  const valid=$derived(start<peak&&peak<end&&value.every(Number.isFinite)&&value.some(n=>n!==0))

  let queue=Promise.resolve()
  $effect(()=>{
    source
    reload
    let stale=false
    reading=true
    confirm=false
    error=''
    queue=queue.then(async()=>{
      if(stale)return
      const stack=await inspect({})
      if(stale)return
      data=stack
      if(!stack.tracks[index])index=stack.tracks.length-1
    }).catch(e=>{if(!stale){error=reason(e);data=undefined}})
      .finally(()=>{if(!stale)reading=false})
    return ()=>{stale=true}
  })
  $effect(()=>{
    const view=viewport
    const options=canPlay&&(onion||trail)?{
      name:targetName,start:firstFrame,end:lastFrame,
      onion,trail,step,message:(s:string)=>notice=s
    }:null
    notice=''
    view.motion(options)
    return ()=>view.motion(null)
  })
  async function run(action:string,params:Record<string,unknown>={}){
    if(!data||locked)return
    error=''
    try{
      const count=data.tracks.length
      await apply({action,token:data.token,index,...params})
      if(['duplicate','push','offset'].includes(action))index=count
      if(action==='offset'){name='';value=[0,0,0]}
      confirm=false
    }catch(e){error=reason(e)}
  }
</script>

<div class="layers">
  {#if canPlay}
    <div class="row">
      <button class="sw-btn z-fill" aria-pressed={onion} onclick={()=>onion=!onion}>Onion skins</button>
      <button class="sw-btn z-fill" aria-pressed={trail} onclick={()=>trail=!trail}>Motion trail</button>
    </div>
    {#if onion}
      <label class="row">Spacing <input type="range" min="1" max="24" bind:value={step}/>{step}f</label>
      <small><span class="past">Earlier</span> and <span class="future">later</span> poses</small>
    {/if}
    {#if trail}<small>Gold dots sample the visible surface center over the clip.</small>{/if}
    {#if notice}<small>{notice}</small>{/if}
  {/if}
  <div class="row"><strong class="z-fill">Animation layers</strong>
    <button class="sw-icon" title="Refresh layers" disabled={busy||reading} onclick={()=>reload++}><RefreshCw/></button>
  </div>
  {#if error}<div role="alert">{error}</div>{/if}
  {#if data}
    {#if data.reason}<small>{data.reason}</small>{/if}
    {#if data.active}
      <div class="row">
        <span class="z-fill z-clip" title={data.active}>{data.active}</span>
        <button class="sw-btn" disabled={locked||!data.canPush} onclick={()=>run('push')}><Layers/>Push to stack</button>
      </div>
      <small>{data.canPush?'Move the active action to the top of the Blender NLA stack before layering.':'Key at least two frames with a whole first frame.'}</small>
    {:else if !data.tracks.length}
      <small>Set location keys on two frames in Transform &amp; keys, then push the action here.</small>
    {/if}
    {#each data.tracks.slice().reverse() as t (t.index)}
      <div class="row">
        <button class="sw-btn z-fill layer" aria-pressed={index===t.index} onclick={()=>{index=t.index;confirm=false}}>
          <span class="z-fill z-clip">{t.name}</span>
          <small>{t.editable?Math.round(t.influence*100)+'%':'Locked'}</small>
        </button>
        <button class="sw-icon" title={t.mute?'Enable layer':'Mute layer'} disabled={locked||!t.editable}
          onclick={()=>run('mix',{index:t.index,mute:!t.mute})}>
          {#if t.mute}<EyeOff/>{:else}<Eye/>{/if}
        </button>
      </div>
    {/each}
    {#if current?.editable}
      <small>{current.action} · Frames {current.start}–{current.end}</small>
      <div class="row">
        <select class="z-fill" aria-label="Layer blending" bind:value={blend}>
          <option value="REPLACE">Replace</option><option value="ADD">Add</option><option value="COMBINE">Combine</option>
        </select>
        <button class="sw-icon" title="Duplicate as muted layer" disabled={locked||!current.duplicate} onclick={()=>run('duplicate')}><Copy/></button>
        <button class="sw-icon" aria-pressed={confirm} title="Remove layer" disabled={locked} onclick={()=>confirm=!confirm}><Trash2/></button>
      </div>
      {#if confirm}
        <button class="sw-btn danger" disabled={locked} onclick={()=>run('remove')}>Remove selected layer</button>
      {:else}
        <label class="row">Influence <input type="range" min="0" max="100" bind:value={amount}/>{amount}%</label>
        <button class="sw-primary" disabled={locked||(blend===current.blend&&amount===Math.round(current.influence*100))}
          onclick={()=>run('mix',{blend,influence:amount/100})}>Apply blend</button>
      {/if}
    {:else if current}<small>Edit locked tracks or complex strips in Blender.</small>{/if}
    {#if !data.active&&data.tracks.length&&available}
      <details>
        <summary>Add location correction</summary>
        <small>Offset keyed axes on a Replace layer. The offset fades from zero to a peak and back.</small>
        <input aria-label="Layer name" placeholder="Correction" maxlength="63" bind:value={name}/>
        {#if object.bones}
          <input aria-label="Correction bone" placeholder="Bone name or blank for rig" bind:value={bone}/>
        {/if}
        <div class="row">
          <label>Start<input type="number" min={scene.start} max={peak-1} bind:value={start}/></label>
          <label>Peak<input type="number" min={start+1} max={end-1} bind:value={peak}/></label>
          <label>End<input type="number" min={peak+1} max={scene.end} bind:value={end}/></label>
        </div>
        <button class="sw-btn" disabled={frame<=start||frame>=end} onclick={()=>peak=frame}>Peak at frame {frame}</button>
        <div class="row">
          {#each ['X','Y','Z'] as axis,i}
            <label>{axis}<input type="number" step="any" bind:value={value[i]}/></label>
          {/each}
        </div>
        <button class="sw-primary" disabled={locked||!valid}
          onclick={()=>run('offset',{start,peak,end,value,name,bone:object.bones?bone:''})}>Add correction</button>
      </details>
    {/if}
  {:else if reading}<small>Reading actions…</small>{/if}
</div>

<style>
  .layers,details[open]{display:grid;gap:8px;font-size:12px;min-width:0;grid-template-columns:minmax(0,1fr)}
  .row{display:flex;align-items:center;gap:6px;min-width:0}
  label{min-width:0;color:var(--sw-muted)}
  label input{width:100%}
  input,select{min-width:0;padding:5px;border-radius:5px;background:#13161c;border:1px solid var(--sw-line)}
  input[type=range]{padding:0;flex:1;accent-color:var(--sw-blue)}
  button[aria-pressed=true]{color:var(--sw-blue);background:var(--sw-accent)}
  .layer{text-align:left}
  small{overflow-wrap:anywhere;line-height:1.4}
  .past{color:#61ccff}.future{color:#ff9667}
  details{border-top:1px solid var(--sw-line);padding-top:10px}
  summary{cursor:pointer}
  details[open]>:is(input,button,small,.row){display:flex;margin-top:8px;width:100%}
  [role=alert],button.danger{color:#ffb19a;overflow-wrap:anywhere}
</style>
