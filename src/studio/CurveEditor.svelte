<script lang="ts">
  import { MessageSquarePlus, X, RotateCcw } from 'lucide-svelte'
  import type { Channel, CurvePoint, Details, Edit, Vector } from './scene'

  let {start,end,frame,channel=$bindable(),bone,name,readError,details,readOnly,pending,edit,close,seek,compose}:{
    start:number;end:number;frame:number;channel:Channel;bone:string;name:string;readError:string
    details?:Details;readOnly:boolean;pending:boolean;edit:(edit:Edit)=>void
    close:()=>void;seek:(frame:number)=>void;compose:(note:string)=>void
  }=$props()
  const axes=['X','Y','Z']
  const colors=['#ff9ca4','#87dabb','#93bcff']
  const interpolation=['BEZIER','LINEAR','CONSTANT'] as const
  let axis=$state(0), selected=$state<number>()
  let from=$derived(start), to=$derived(end)
  const inRange=(n:number)=>Number.isInteger(n)&&n>=start&&n<=end
  const valid=$derived(inRange(from)&&inRange(to)&&from<=to)
  const keys=$derived(details?.curve?.filter(p=>inRange(p.frame))??[])
  const samples=$derived(details?.curveSamples??keys)
  const selectedKey=$derived(keys.find(p=>p.frame===selected))
  const values=$derived(samples.map(p=>p.value[axis]))
  const low=$derived(values.length?Math.min(...values):0)
  const high=$derived(values.length?Math.max(...values):0)
  const span=$derived(high-low||1)
  const duration=$derived(Math.max(1,end-start))
  const line=$derived(samples.map(p=>x(p.frame)*10+','+y(p.value[axis])).join(' '))
  const label=$derived(bone?'Bone '+JSON.stringify(bone):name)
  let target=$derived(selectedKey?.frame??0)
  let value=$derived(selectedKey?.value[axis]??0)
  const moved=$derived(!!selectedKey&&target!==selectedKey.frame)
  const changed=$derived(!!selectedKey&&value!==selectedKey.value[axis])
  const occupied=$derived(moved&&keys.some(p=>p.frame===target))
  const address=$derived(bone?{channel,bone}:{channel})
  let graph:HTMLDivElement
  let drag:{id:number;key?:CurvePoint;x:number;y:number;anchor:number;mode?:'move'|'value'}|undefined

  function x(n:number){return (n-start)/duration*100}
  function y(n:number){return 50-(n-(high+low)/2)/span*74}
  function at(e:PointerEvent){
    const box=graph.getBoundingClientRect()
    return Math.min(end,Math.max(start,Math.round(start+(e.clientX-box.left)/box.width*duration)))
  }
  function select(p:CurvePoint){selected=p.frame;seek(p.frame)}
  function down(e:PointerEvent){
    if(pending||e.button!==0||drag)return
    const index=(e.target as HTMLElement).closest('button')?.dataset.key
    const key=index!==undefined?keys[Number(index)]:undefined
    const anchor=at(e)
    if(key)select(key)
    else{selected=undefined;from=to=anchor;seek(anchor)}
    graph.setPointerCapture(e.pointerId)
    drag={id:e.pointerId,key,x:e.clientX,y:e.clientY,anchor}
  }
  function move(e:PointerEvent){
    if(!drag||drag.id!==e.pointerId||pending)return
    const n=at(e), {anchor,key}=drag
    if(!key){
      from=Math.min(anchor,n);to=Math.max(anchor,n)
      seek(n)
      return
    }
    if(selectedKey!==key)return
    const dx=e.clientX-drag.x,dy=e.clientY-drag.y
    if(!drag.mode){
      if(Math.hypot(dx,dy)<4)return
      drag.mode=Math.abs(dx)>Math.abs(dy)?'move':'value'
    }
    if(drag.mode==='move'){
      value=key.value[axis]
      target=Math.max(start,Math.min(end,key.frame+n-anchor))
    }else{
      target=key.frame
      value=Number((key.value[axis]-dy*span/(.74*graph.clientHeight)).toPrecision(8))
    }
  }
  function reset(){
    if(!selectedKey)return
    target=selectedKey.frame
    value=selectedKey.value[axis]
  }
  function apply(){
    if(!selectedKey||pending||readOnly)return
    const frame=selectedKey.frame
    if(moved&&inRange(target)&&!occupied){
      edit({...address,kind:'moveKey',frame,to:target})
      selected=target
    }else if(!moved&&changed&&Number.isFinite(value)){
      const vector:Vector=[...selectedKey.value]
      vector[axis]=value
      edit({...address,kind:'key',frame,value:vector})
    }
  }
  function prompt(){
    if(!valid)return
    const scope=readOnly?'':(bone?' · '+label:'')+' · '+channel
    compose('Frame range '+from+'–'+to+' (inclusive)'+scope)
  }
</script>

<section class="curves" aria-label="Animation curves and frame range" style:--axis={colors[axis]}>
  <div class="sw-line controls">
    {#if !readOnly}
      <select aria-label="Curve channel" bind:value={channel} disabled={pending}>
        <option value="location">Location</option>
        <option value="rotation">Rotation °</option>
        <option value="scale">Scale</option>
      </select>
      {#each axes as letter,i}
        <button class="axis" style:color={colors[i]} aria-pressed={axis===i} aria-label={letter+' curve'} onclick={()=>axis=i}>{letter}</button>
      {/each}
    {/if}
    <span class="z-clip z-fill">{label}</span>
    <button class="sw-icon" title="Close frame range and curves" onclick={close}><X/></button>
  </div>
  <div class="chart">
  {#if line}
    <div class="scale"><span>{Number(high.toPrecision(4))}</span><span>{Number(low.toPrecision(4))}</span></div>
  {/if}
  <div class="plot" bind:this={graph} role="group" aria-label="Drag to select frames, drag a key horizontally to retime or vertically to edit its value"
    onpointerdown={down} onpointermove={move} onlostpointercapture={()=>drag=undefined}>
    {#if valid}<div class="range" style:left={x(from)+'%'} style:width={x(to)-x(from)+'%'}></div>{/if}
    <div class="head" style:left={x(frame)+'%'}></div>
    {#if line}
      <svg viewBox="0 0 1000 100" preserveAspectRatio="none" aria-hidden="true">
        <polyline points={line} fill="none" stroke="var(--axis)" stroke-width="1.5" vector-effect="non-scaling-stroke"/>
      </svg>
      {#each keys as key,i}
        {const active=$derived(key===selectedKey)}
        <button class="point" data-key={i} aria-pressed={active} disabled={pending}
          title={'Frame '+key.frame+' · '+axes[axis]+' '+key.value[axis]}
          style:left={x(active&&inRange(target)?target:key.frame)+'%'}
          style:top={Math.max(6,Math.min(94,y(active&&Number.isFinite(value)?value:key.value[axis])))+'%'}
          onclick={()=>select(key)}></button>
      {/each}
    {:else}
      <span>{readOnly?'Drag to select a frame range':readError||(!details?'Reading keys…':'No keys · Drag to select frames')}</span>
    {/if}
  </div>
  </div>
  <div class="edits">
  <div class="sw-line controls row">
    <label>From<input type="number" aria-label="Range start" min={start} max={end} bind:value={from}/></label>
    <label>To<input type="number" aria-label="Range end" min={start} max={end} bind:value={to}/></label>
    <button class="sw-btn" title="Add frame range to draft" disabled={!valid||pending} onclick={prompt}><MessageSquarePlus/>Range</button>
    {#if !readOnly&&keys.length}
      <select aria-label="Select keyframe" value={selectedKey?.frame??''} disabled={pending}
        onchange={e=>{const p=keys.find(p=>p.frame===Number(e.currentTarget.value));if(p)select(p)}}>
        <option value="" disabled>Pick key</option>
        {#each keys as p}<option value={p.frame}>Key {p.frame}</option>{/each}
      </select>
      {#if details&&'curveTruncated' in details&&details.curveTruncated}<small>First 256 keys</small>{/if}
    {/if}
  </div>
  {#if selectedKey&&!readOnly}
    <div class="sw-line controls row">
      <label>Frame<input type="number" aria-label="Move key to frame" min={start} max={end} disabled={pending||changed} bind:value={target}/></label>
      <label>{axes[axis]}<input type="number" aria-label="Key value" step="any" disabled={pending||moved} bind:value={value}/></label>
      {#if moved||changed}
        <button class="sw-primary" disabled={pending||occupied||!inRange(target)||!Number.isFinite(value)}
          onclick={apply}>{occupied?'Occupied':moved?'Move key':'Set key'}</button>
        <button class="sw-icon" title="Discard key edit" onclick={reset}><RotateCcw/></button>
      {:else}
        <select aria-label="Key interpolation" value={selectedKey.interpolation} disabled={pending}
          onchange={e=>{const v=interpolation.find(k=>k===e.currentTarget.value)
            if(v&&selectedKey)edit({...address,kind:'interpolation',frame:selectedKey.frame,value:v})}}>
          {#if !interpolation.some(k=>k===selectedKey?.interpolation)}
            <option disabled value={selectedKey.interpolation}>{selectedKey.interpolation}</option>
          {/if}
          {#each interpolation as mode,i}<option value={mode}>{['Bézier','Linear','Constant'][i]}</option>{/each}
        </select>
      {/if}
    </div>
  {:else if keys.length}
    <small>Drag a key to retime or change its value</small>
  {/if}
  </div>
</section>

<style>
  .curves{background:#181b22;border-top:1px solid var(--sw-line);padding:4px 12px 8px;
    font-size:12px;color:var(--sw-muted);max-height:40%;flex:none;overflow:auto;overscroll-behavior:contain}
  .curves .controls{gap:4px}
  .curves .row{flex-wrap:wrap;margin-top:5px;gap:6px}
  .chart{display:flex;align-items:stretch;gap:6px}
  .scale{display:flex;flex-direction:column;justify-content:space-between;padding:7px 0 10px;align-items:end;font:10px var(--mono)}
  .edits{display:flex;align-items:center;gap:0 12px;flex-wrap:wrap}
  .edits small{margin-top:5px;line-height:26px}
  .controls .axis{padding:2px 7px;min-height:24px}
  .axis[aria-pressed=true]{background:var(--sw-accent)}
  .controls :is(button.sw-btn,button.sw-primary){min-height:26px;padding-block:3px}
  .controls :is(input,select){min-width:0;padding:4px;color:#e2e9f4;border-radius:5px;border:1px solid var(--sw-line);background:#242833;font-size:12px}
  .controls label{display:flex;align-items:center;gap:5px}
  .controls input{width:61px;font:12px var(--mono)}
  .controls input::-webkit-inner-spin-button{display:none}
  .plot{flex:1;position:relative;margin:4px 4px 7px;height:clamp(62px,10vh,124px);touch-action:none;cursor:crosshair;
    background:linear-gradient(#ffffff0c 1px,transparent 1px),linear-gradient(90deg,#ffffff0c 1px,transparent 1px),#101318;
    background-size:10% 25%;box-shadow:0 0 0 1px var(--sw-line);border-radius:5px}
  .plot :is(svg,span,.head,.range){position:absolute;inset:0;pointer-events:none}
  .plot svg{height:100%;width:100%}
  .plot span{display:grid;place-content:center;overflow:auto;text-align:center}
  .plot .range{background:#70a4ff15;border-inline:1px solid #98bdf273}
  .plot .head{border-left:1px solid var(--sw-blue)}
  .plot .point{position:absolute;transform:translate(-50%,-50%);cursor:move;width:14px;height:14px;min-height:0;padding:0}
  .plot .point:before{content:'';width:8px;height:8px;border:1px solid #101318;background:var(--axis);transform:rotate(45deg)}
  .plot .point[aria-pressed=true]{z-index:1}
  .plot .point[aria-pressed=true]:before{outline:1px solid white;outline-offset:1px;background:#fff}
</style>
