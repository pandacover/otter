<script lang="ts">
  import { ScanEye } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import Picker from '../Picker.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene } from './scene'

  type Sample={frame:number;speed?:number;degreesPerSecond?:number;surfaceHits?:number;nearest?:{distance:number}}
  type Report={name:string;bone?:string;other?:string;samples:Sample[];distance:number;peakSpeed:number;peakDegreesPerSecond:number}
  type Preview={image:string;frame:number;projection:string}
  let {scene,threadId,pending,compose}:{scene:Scene;threadId:string;pending:string;compose:(text:string)=>void}=$props()
  let target=$state.raw<Scene>(), busy=$state(false), error=$state('')
  let start=$state(0), end=$state(0), other=$state(''), bone=$state('')
  let report=$state.raw<Report>(), view=$state.raw<Preview>()
  const choices=$derived(target?.objects.filter(o=>o.type==='MESH'&&o.uid!==target?.uid)
    .map(o=>({value:o.name,label:o.name}))??[])
  const armature=$derived(target?.objects.find(o=>o.uid===target?.uid)?.type==='ARMATURE')
  const format=(n?:number)=>n==null?'—':String(Number(n.toFixed(4)))
  function open(){
    target=scene
    start=end=scene.frame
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
        view=await call<Preview>('studio','view',{...identity,angle})
      }else{
        report=await call<Report>('studio','diagnose',{...identity,uid,name:active,
          frames:target.headless?frames(start,end):undefined,bone:bone.trim()||undefined,other:other||undefined})
      }
    }catch(e){error=reason(e)}
    finally{busy=false}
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
  <Modal title="Inspect scene" width={560} close={()=>{if(!busy)target=undefined}}>
    <div class="inspection">
      <div class="row">
        <strong class="z-fill z-clip">{target.active||target.scene}</strong>
        <button class="sw-btn" disabled={busy} onclick={()=>inspect('iso')}>Geometry</button>
        {#if target.headless}<button class="sw-btn" disabled={busy} onclick={()=>inspect('camera')}>Render camera</button>{/if}
      </div>
      {#if view}
        <img src={'data:image/png;base64,'+view.image} alt="Scene inspection"/>
        <p>Frame {view.frame} · {view.projection}</p>
      {/if}
      {#if target.uid}
        <div class="row">
          {#if target.headless}
            <label>Start<input type="number" min={target.start} max={target.end} bind:value={start}/></label>
            <label>End<input type="number" min={start} max={target.end} bind:value={end}/></label>
          {:else}<p>Desktop inspection uses the current frame.</p>{/if}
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
      {#if busy}<p role="status">Inspecting Blender…</p>{/if}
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
  input{display:block;margin-top:4px;background:var(--hover);color:var(--text);border:1px solid var(--line);width:100%;border-radius:6px;padding:7px}
  img{max-height:36vh;max-width:100%;justify-self:center;border-radius:6px}
  p{margin:0;font-size:12px;line-height:1.5}
  .inspection .sw-btn{background:var(--hover);border-color:var(--line)}
  .inspection .sw-btn:enabled:hover{color:var(--accent)}
  .results{max-height:28vh;overflow:auto}
  table{width:100%;text-align:right;font-variant-numeric:tabular-nums;border-collapse:collapse}
  td,th{border-bottom:1px solid var(--line);padding:6px}
  th{position:sticky;top:0;background:var(--raised);font-size:12px}
  .hit{background:#dd993522}
</style>
