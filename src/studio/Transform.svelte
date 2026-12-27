<script lang="ts">
  import { ChartSpline, ChevronLeft, ChevronRight, Diamond, RotateCcw } from 'lucide-svelte'
  import Picker from '../Picker.svelte'
  import { reason } from '../session'
  import type { Details, Edit, Channel, Vector, Item } from './scene'

  let { item, frame, pending, read, edit, go, compose, channel=$bindable(), bone=$bindable(),
    curves=$bindable(), details=$bindable(), readError=$bindable() }:{
    item:Item;frame:number;pending:boolean;read:(offset:number,track?:{channel:Channel;curveBone?:string})=>Promise<Details>
    edit:(change:Edit)=>void;go:(frame:number)=>void;compose:(note:string)=>void
    channel:Channel;bone:string;curves:boolean;details?:Details;readError:string
  }=$props()
  const channels:Channel[]=['location','rotation','scale']
  let expanded=$state(false), offset=$state(0), reload=$state(0)
  const stamp=$derived(item.stamp)
  const target=$derived(bone?details?.bones.find(b=>b.name===bone):details)
  const keys=$derived(target?.keys[channel]??[])
  const past=$derived(keys.filter(k=>k<frame).at(-1))
  const next=$derived(keys.find(k=>k>frame))
  let value=$derived<Vector>(target?[...target[channel]]:[0,0,0])
  const valid=$derived(value.every(n=>Number.isFinite(n)))
  const changed=$derived(!!target&&value.some((n,i)=>n!==target?.[channel][i]))

  // The transport has one request slot. Serialize details reads and skip
  // superseded channels rather than racing when the user switches quickly.
  let reading=Promise.resolve()
  $effect(()=>{
    const expected=stamp, page=offset, track=curves?{channel,curveBone:bone||undefined}:undefined
    reload
    details=undefined
    readError=''
    if(!(expanded||track)||!expected)return
    let ignore=false
    reading=reading.then(async()=>{
      if(ignore)return
      const data=await read(page,track)
      if(ignore)return
      if(data.stamp!==expected)readError='Object changed. Refresh the scene.'
      else details=data
    }).catch(e=>{if(!ignore)readError=reason(e)})
    return ()=>{ignore=true}
  })
  function apply(kind:'set'|'key'|'unkey'){
    if(!target||pending||!valid)return
    const pose=bone?{bone}:{}
    if(kind==='set')edit({kind:channel,value,...pose})
    else if(kind==='key')edit({kind,channel,frame,value,...pose})
    else edit({kind,channel,frame,...pose})
  }
</script>

<details bind:open={expanded}>
  <summary>Transform &amp; keys</summary>
  {#if readError}
    <small>{readError}</small>
    <button class="sw-btn" onclick={()=>reload++}>Retry</button>
  {:else if details}
    {#if item.bones}
      <Picker label="Bone" searchable options={[{value:'',label:'Entire rig'},...details.bones.map(b=>({value:b.name,label:b.name}))]}
        value={bone} onchange={name=>bone=name}/>
      {#if offset||details.nextOffset!==undefined}
        <div class="sw-line">
          <button class="sw-icon" title="Previous bones" disabled={!offset} onclick={()=>{offset=Math.max(0,offset-64);bone=''}}><ChevronLeft/></button>
          <small class="z-fill">{offset+1}–{offset+details.bones.length} / {item.bones}</small>
          <button class="sw-icon" title="Next bones" disabled={details.nextOffset===undefined} onclick={()=>{offset=details!.nextOffset!;bone=''}}><ChevronRight/></button>
        </div>
      {/if}
    {/if}
    {#if target}
      <div class="channels">
        {#each channels as kind,i}
          <button class="sw-btn" aria-pressed={channel===kind} onclick={()=>channel=kind}>{['Move','Rotate','Scale'][i]}</button>
        {/each}
      </div>
      <div class="channels">
        {#each ['X','Y','Z'] as axis,i}
          <label>{axis}{channel==='rotation'?' °':''}
            <input type="number" step="any" aria-label={axis+' '+channel} value={value[i]} required
              oninput={e=>{const copy:Vector=[...value];copy[i]=e.currentTarget.valueAsNumber;value=copy}}/>
          </label>
        {/each}
      </div>
      {#if changed}
        <div class="sw-line">
          <button class="sw-primary z-fill" disabled={pending||!valid} onclick={()=>apply('set')}>Apply pose</button>
          <button class="sw-icon" title="Reset values" onclick={()=>value=[...target![channel]]}><RotateCcw/></button>
        </div>
      {/if}
      <div class="sw-line keys">
        <button class="sw-icon" title="Previous key" disabled={pending||past===undefined} onclick={()=>go(past!)}><ChevronLeft/></button>
        <button class="sw-btn z-fill" title={'Set '+channel+' keyframe in Blender'} disabled={pending||!valid} onclick={()=>apply('key')}>
          <Diamond fill={keys.includes(frame)?'currentColor':'none'}/>Key {frame}
        </button>
        <button class="sw-icon" title="Next key" disabled={pending||next===undefined} onclick={()=>go(next!)}><ChevronRight/></button>
      </div>
      {#if keys.includes(frame)}
        <button class="sw-btn" disabled={pending} onclick={()=>apply('unkey')}>Remove key {frame}</button>
      {/if}
      <button class="sw-btn" aria-pressed={curves} onclick={()=>curves=!curves}><ChartSpline/>Edit curves</button>
      {#if bone}
        <button class="sw-btn" onclick={()=>compose('Bone '+JSON.stringify(bone)+' · '+channel+' '+target![channel].join(', '))}>Add bone to draft</button>
      {/if}
    {:else}<small>Choose a bone on this page.</small>{/if}
  {:else if expanded}<small>Reading pose…</small>{/if}
</details>

<style>
  details{font-size:12px;border-top:1px solid var(--sw-line);padding-top:10px}
  summary{cursor:pointer;color:#dbe6f9;font-weight:540}
  details :is(button.sw-btn,small,.channels,.sw-line),details :global(button.field){margin-top:7px}
  .channels{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:4px}
  .channels button.sw-btn,.sw-line button.sw-btn{margin:0;padding-inline:0;font-size:11px}
  .channels button[aria-pressed=true]{color:var(--sw-blue);background:var(--sw-accent)}
  .channels label{font-size:11px;color:var(--sw-muted)}
  .channels input{margin-top:3px;font:12px var(--mono);width:100%;border:1px solid var(--sw-line);border-radius:5px;background:#12151b;padding:6px 4px;color:#fff}
  .channels input::-webkit-inner-spin-button{display:none}
  details>button.sw-btn{width:100%}
  details small{display:block;overflow-wrap:anywhere}
  details .sw-line.keys{gap:2px}
  .keys button.sw-btn{color:#f7d297}
  details :global(button.field){background:#242933;color:#e1eafb;border-color:var(--sw-line);box-shadow:none;justify-content:flex-start}
</style>
