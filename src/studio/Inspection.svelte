<script lang="ts">
  import { onDestroy } from 'svelte'
  import { ScanEye } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import Picker from '../Picker.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene } from './scene'

  type Sample={frame:number;speed?:number;degreesPerSecond?:number;surfaceHits?:number;nearest?:{distance:number}}
  type Report={name:string;bone?:string;other?:string;samples:Sample[];distance:number;peakSpeed:number;peakDegreesPerSecond:number}
  type Preview={image:string;frame:number;projection:string;width:number;height:number;angles?:string[];streamError?:string}
  let {scene,threadId,pending,compose}:{scene:Scene;threadId:string;pending:string;compose:(text:string)=>void}=$props()
  let target=$state.raw<Scene>(), busy=$state(false), error=$state('')
  let start=$state(0), end=$state(0), other=$state(''), bone=$state('')
  let report=$state.raw<Report>(), view=$state.raw<Preview>()
  const choices=$derived(target?.objects.filter(o=>o.type==='MESH'&&o.uid!==target?.uid)
    .map(o=>({value:o.name,label:o.name}))??[])
  let angle=$state('iso'), shading=$state('solid'), resolution=$state(768), frame=$state(0)
  let isolate=$state(false), denoise=$state(true), zoomed=$state(false)
  let monitoring=$state(false)
  onDestroy(()=>{monitoring=false})
  const activeType=$derived(target?.objects.find(o=>o.uid===target?.uid)?.type)
  const armature=$derived(activeType==='ARMATURE')
  const camera=$derived(angle==='camera')
  const angles=$derived([
    {value:'iso',label:'Isometric'},{value:'front',label:'Front'},{value:'right',label:'Right'},
    {value:'back',label:'Back'},{value:'left',label:'Left'},{value:'top',label:'Top'},
    {value:'angles',label:'Six angles'},{value:'camera',label:'Scene camera'}
  ])
  const modes=[{value:'solid',label:'Solid'},{value:'textured',label:'Textured'},{value:'lit',label:'Scene lighting'}]
  const sizes=[384,768,1024,1536,2048].map(value=>({value,label:value+' px'}))
  const format=(n?:number)=>n==null?'—':String(Number(n.toFixed(4)))
  function open(){
    target=scene
    frame=start=end=scene.frame
    isolate=zoomed=false
    other=bone=error=''
    report=view=undefined
  }
  function frames(first:number,last:number){
    const count=Math.min(last-first+1,24)
    return Array.from({length:count},(_,i)=>Math.round(first+(last-first)*i/Math.max(1,count-1)))
  }
  async function inspect(angle?:string){
    if(!target||busy)return
    const {session,ticket,file,scene:name,uid,active}=target
    const identity={session,ticket,file,scene:name,threadId}
    error=''
    busy=true
    try{
      if(angle){
        const sheet=angle==='angles'
        view=await call<Preview>('studio','view',{...identity,angle:sheet?'iso':angle,
          ...(isolate&&!camera?{uid,name:active}:{}),frame,
          params:{action:sheet?'angles':'view',resolution:sheet?Math.floor(resolution/3):resolution,
            shading:camera?'lit':shading,denoise}})
        zoomed=false
      }else{
        report=await call<Report>('studio','diagnose',{...identity,uid,name:active,
          frames:frames(start,end),bone:bone.trim()||undefined,other:other||undefined})
      }
    }catch(e){error=reason(e)}
    finally{busy=false}
  }
  async function monitor(){
    if(monitoring){monitoring=false;return}
    if(!target||busy)return
    const {session,ticket,file,scene:name,uid,active}=target
    const identity={session,ticket,file,scene:name,threadId}
    const stream=(action:string)=>call<Preview>('studio','stream',{...identity,params:{action}})
    monitoring=busy=true
    let started=false
    error=''
    try{
      const loop=start<end
      let current=await call<Preview>('studio','stream',{...identity,angle,
        ...(isolate&&!camera?{uid,name:active}:{}),frame:loop?start:frame,
        params:{action:'start',loop:loop?[start,end]:false,fps:6,resolution:Math.min(resolution,1024),
          shading:camera?'lit':shading,denoise}})
      started=true
      while(monitoring&&target&&scene.ticket===ticket){
        view=current
        if(view.streamError)throw Error(view.streamError)
        await new Promise(resolve=>setTimeout(resolve,150))
        if(!monitoring||document.hidden||scene.busy)continue
        try{current=await stream('read')}
        catch(e){if(!/Blender is busy/i.test(reason(e)))throw e}
      }
    }catch(e){error=reason(e)}
    finally{
      monitoring=false
      if(started)await stream('stop').catch(()=>{})
      busy=false
    }
  }
  function share(result:Report){
    const text=result.samples.map(s=>[s.frame,format(s.speed),format(s.degreesPerSecond),s.surfaceHits??'—',format(s.nearest?.distance)].join(' / '))
    compose(['Studio motion check · '+JSON.stringify(result.name)+(result.bone?' · '+JSON.stringify(result.bone):''),
      result.other?'Sampled against '+JSON.stringify(result.other)+'. Verify possible clipping visually.':'',
      'Frame / speed / degrees per second / sampled hits / nearest distance',...text].filter(Boolean).join('\n'))
    target=undefined
  }
</script>

<button class="sw-icon" title="Inspect motion and rendering" aria-label="Inspect motion and rendering" disabled={!!pending} onclick={open}><ScanEye/></button>
{#if target}
  <Modal title="Inspect scene" width={620} close={()=>{if(!busy||monitoring){monitoring=false;target=undefined}}}>
    <div class="inspection">
      <div class="row">
        <strong class="z-fill z-clip">{target.active||target.scene}</strong>
        {#if !camera&&activeType&&['MESH','ARMATURE','EMPTY'].includes(activeType)}
          <label class="check"><input type="checkbox" bind:checked={isolate} disabled={busy}/>Isolate active</label>
        {/if}
        {#if camera||shading!=='solid'}
          <label class="check"><input type="checkbox" bind:checked={denoise} disabled={busy}/>Denoise</label>
        {/if}
      </div>
      <div class="row controls">
        <div><Picker label="Preview angle" options={angles} value={angle} disabled={busy} onchange={v=>angle=v}/></div>
        {#if !camera}
          <div><Picker label="Shading" options={modes} value={shading} disabled={busy} onchange={v=>shading=v}/></div>
        {/if}
        <div><Picker label="Preview resolution" options={sizes} value={resolution} disabled={busy} onchange={v=>resolution=v}/></div>
        <label class="frame">Frame<input type="number" min={target.start} max={target.end} bind:value={frame} disabled={busy}/></label>
        <button class="sw-primary" disabled={busy||!Number.isInteger(frame)||frame<target.start||frame>target.end}
          onclick={()=>inspect(angle)}>{camera?'Render camera':'Preview'}</button>
      </div>
      {#if angle!=='angles'}
        <div class="row">
          <button class="sw-btn" aria-pressed={monitoring} disabled={busy&&!monitoring} onclick={monitor}>
            {monitoring?'Stop stream':'Stream viewport'}
          </button>
          <small>{start<end?'Loop frames '+start+'–'+end:'Hold frame '+frame+' or set a range to loop'} · up to 1,024 px</small>
        </div>
      {/if}
      {#if view}
        <div class="preview">
          <button class={{zoomed}} aria-label="Actual size" aria-pressed={zoomed} title={zoomed?'Fit preview':'Actual size'}
            onclick={()=>zoomed=!zoomed}>
            <img src={'data:image/png;base64,'+view.image} alt="Scene inspection"/>
          </button>
        </div>
        <p>Frame {view.frame} · {view.width} × {view.height} · {view.projection}
          {#if view.angles}<br/>Views in order · {view.angles.join(' · ')}{/if}
        </p>
      {/if}
      {#if target.uid}
        <div class="row">
          <label>Start<input type="number" min={target.start} max={target.end} bind:value={start} disabled={busy}/></label>
          <label>End<input type="number" min={start} max={target.end} bind:value={end} disabled={busy}/></label>
          {#if armature}<label>Bone<input placeholder="Optional bone name" bind:value={bone}/></label>{/if}
        </div>
        <div class="row">
          <div class="z-fill">
            <Picker label="Check for contact with" searchable disabled={busy} value={other}
              options={[{value:'',label:'Motion only'},...choices]} onchange={v=>other=v}/>
          </div>
          <button class="sw-primary" disabled={busy||!Number.isInteger(start)||!Number.isInteger(end)||start>end||start<target.start||end>target.end}
            onclick={()=>inspect()}>Analyze</button>
        </div>
        <p>Samples up to 24 frames. Choose another mesh to check for possible contact. Sampling can miss intersections.</p>
      {/if}
      {#if busy&&!monitoring}<p role="status">Inspecting Blender…</p>{/if}
      {#if error}<div class="z-danger" role="alert">{error}</div>{/if}
      {#if report}
        {const result=$derived(report)}
        <div class="row">
          <strong class="z-fill z-clip">{result.bone??result.name}{result.other?' / '+result.other:''}</strong>
          <button class="sw-btn" onclick={()=>share(result)}>Add results to draft</button>
        </div>
        <p>Distance {format(result.distance)} · Peak speed {format(result.peakSpeed)} units/s · {format(result.peakDegreesPerSecond)}°/s</p>
        <div class="results">
          <table>
            <thead><tr><th>Frame</th><th>Units/s</th><th>°/s</th>{#if result.other}<th>Hits</th><th>Nearest</th>{/if}</tr></thead>
            <tbody>{#each result.samples as s}
              <tr class={{hit:!!s.surfaceHits}}><td>{s.frame}</td><td>{format(s.speed)}</td><td>{format(s.degreesPerSecond)}</td>
                {#if result.other}<td>{s.surfaceHits}</td><td>{format(s.nearest?.distance)}</td>{/if}
              </tr>
            {/each}</tbody>
          </table>
        </div>
      {/if}
    </div>
  </Modal>
{/if}

<style>
  .inspection{display:grid;grid-template-columns:minmax(0,1fr);gap:10px;--sw-muted:var(--muted);font-size:13px}
  .row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  label{flex:1;color:var(--muted);font-size:12px;min-width:85px}
  input:not([type=checkbox]){display:block;margin-top:4px;background:var(--hover);color:var(--text);border:1px solid var(--line);width:100%;border-radius:6px;padding:7px}
  .controls>div{flex:1 1 100px;min-width:0}
  .check,.frame{display:flex;align-items:center;gap:5px;flex:0 0 auto}
  .frame input[type=number]{width:65px;padding:5px;margin:0}
  .preview{max-height:36vh;overflow:auto;border-radius:6px;background:var(--hover)}
  .preview button{display:block;margin:auto;max-width:100%;padding:0;cursor:zoom-in}
  img{display:block;max-height:36vh;max-width:100%}
  .preview .zoomed,.zoomed img{max-width:none;max-height:none;cursor:zoom-out}
  p{margin:0;font-size:12px;line-height:1.5}
  .inspection .sw-btn{background:var(--hover);border-color:var(--line)}
  .inspection .sw-btn:enabled:hover{color:var(--accent)}
  .results{max-height:28vh;overflow:auto}
  table{width:100%;text-align:right;font-variant-numeric:tabular-nums;border-collapse:collapse}
  td,th{border-bottom:1px solid var(--line);padding:6px}
  th{position:sticky;top:0;background:var(--raised);font-size:12px}
  .hit{background:#dd993522}
</style>
