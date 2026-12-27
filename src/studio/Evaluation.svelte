<script lang="ts">
  import type { Item, Scene } from './scene'

  type Params = Record<string, unknown>
  type Angle = { angle:string; before:number|null; after:number|null; original:string; candidate:string }
  type Report = {
    token:string; frame:number; trials:number; maxMove:number; reason:string
    before:number; after:number; views:Angle[]; delta:number[]; factor:number
  }
  let {scene, object, busy, inspect, apply}:{
    scene:Scene; object:Item; busy:boolean
    inspect:(params:Params)=>Promise<Report>; apply:(params:Params)=>Promise<void>
  }=$props()

  const targets=$derived(scene.objects.filter(o=>o.type==='MESH'&&o.uid!==object.uid))
  let target=$state(''), goal=$state<'match'|'reveal'>('match')
  let limit=$state<number>(), scale=$state(false)
  let pending=$state(''), error=$state(''), verified=$state('')
  let result=$state.raw<{key:string; report:Report}>()
  const other=$derived(targets.find(o=>o.name===target))
  const settings=$derived({goal,target,maxMove:limit,scale:goal==='match'&&scale})
  const key=$derived(JSON.stringify([scene.ticket,scene.snapshot,scene.frame,object.uid,object.stamp,other?.uid,other?.stamp,settings]))
  const report=$derived(result?.key===key?result.report:undefined)
  const locked=$derived(busy||!!pending)
  const valid=$derived(other&&(limit==null||limit>0&&limit<=10000))
  const percent=(value:number|null)=>value===null?'—':(100*value).toFixed(1)+'%'
  const units=(value:number)=>String(+value.toPrecision(4))

  async function run(write:boolean){
    if(locked||!valid||write&&!report)return
    const start=key
    pending=write?'Verifying…':'Comparing…'
    error=verified=''
    try {
      if(write&&report){
        await apply({...settings,action:'correct',token:report.token})
        verified='Verified in Blender for '+object.name
        result=undefined
      }else{
        result=undefined
        const data=await inspect({...settings,images:true})
        if(key===start)result={key:start,report:data}
      }
    }catch(e){error=String(e)}
    finally{pending=''}
  }
</script>

<div class="evaluation">
  {#if object.type!=='MESH'||!targets.length}
    <p>Select a mesh with another visible mesh in the scene.</p>
  {:else}
    <div class="pair">
      <button aria-pressed={goal==='match'} disabled={locked} onclick={()=>goal='match'}>Match silhouette</button>
      <button aria-pressed={goal==='reveal'} disabled={locked} onclick={()=>goal='reveal'}>Reduce occlusion</button>
    </div>
    <label>{goal==='match'?'Reference mesh':'Blocking mesh'}
      <select bind:value={target} disabled={locked}>
        <option value="">Choose a mesh</option>
        {#each targets as item (item.uid)}<option value={item.name}>{item.name}</option>{/each}
      </select>
    </label>
    <label>Maximum move in scene units
      <input type="number" placeholder="Auto" min="0" max="10000" step="any" bind:value={limit} disabled={locked}/>
    </label>
    {#if limit!=null&&(limit<=0||limit>10000)}<p role="alert">Use a positive limit up to 10,000, or clear it for auto.</p>{/if}
    {#if goal==='match'}
      <label class="check"><input type="checkbox" bind:checked={scale} disabled={locked}/>Allow uniform scaling up to ±25%</label>
    {/if}
    <p>Compare these two meshes from three angles at frame {scene.frame}. Trials leave the scene unchanged.</p>
    <button disabled={locked||!valid} onclick={()=>run(false)}>{pending||'Evaluate and optimize'}</button>
    {#if report}
      <div class="summary">
        <strong>{goal==='match'?'Silhouette overlap':'Visible area'}</strong>
        <span>{percent(report.before)} → {percent(report.after)}</span>
      </div>
      <p><span class="good">{goal==='match'?'Shared':'Visible'}</span> ·
        <span class="miss">{goal==='match'?'Outside reference':'Blocked'}</span> ·
        <span class="ref">{goal==='match'?'Reference':'Blocker'}</span>
      </p>
      <div class="views">
        <span></span><span>Before</span><span>Proposed</span>
        {#each report.views as row (row.angle)}
          <span>{row.angle}</span>
          <div><img src={'data:image/png;base64,'+row.original} alt={row.angle+' current'}/>{percent(row.before)}</div>
          <div><img src={'data:image/png;base64,'+row.candidate} alt={row.angle+' proposal'}/>{percent(row.after)}</div>
        {/each}
      </div>
      <p>{report.trials} trials · Move limit {units(report.maxMove)}</p>
      {#if report.reason}
        <p>{report.reason}</p>
      {:else}
        <div>Move XYZ by {report.delta.map(units).join(', ')}
          {#if report.factor!==1} · Scale ×{units(report.factor)}{/if}
        </div>
        <button class="sw-primary" disabled={locked} onclick={()=>run(true)}>Apply and verify</button>
      {/if}
    {/if}
    {#if verified}<p class="good" role="status">{verified}</p>{/if}
    {#if error}<p role="alert">{error}</p>{/if}
  {/if}
</div>

<style>
  .evaluation{display:grid;gap:9px;grid-template-columns:minmax(0,1fr);font-size:12px;font-variant-numeric:tabular-nums}
  .pair{display:grid;gap:5px;grid-template-columns:repeat(2,minmax(0,1fr))}
  .pair button{font-size:11px;padding:5px}
  button[aria-pressed=true]{background:var(--sw-accent);color:var(--sw-blue)}
  label{display:grid;gap:4px;min-width:0}
  .check,.summary{display:flex;align-items:center}
  .summary{justify-content:space-between;padding-top:10px;border-top:1px solid var(--sw-line)}
  .views{display:grid;grid-template-columns:auto repeat(2,minmax(0,1fr));align-items:center;text-align:center;font-size:11px;gap:6px}
  img{display:block;width:100%;margin-bottom:2px;border-radius:5px}
  input[type=number],select{width:100%;min-width:0;box-sizing:border-box;color:inherit;background:#242730;
    border:1px solid var(--sw-line);border-radius:6px;padding:5px;font:inherit}
  p{margin:0;line-height:1.45;color:#b2b7c6;overflow-wrap:anywhere}
  .good{color:#6fdab1}.miss{color:#f59a5b}.ref{color:#60a7e7}
  p[role=alert]{color:#ffae93}
</style>
