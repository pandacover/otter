<script lang="ts">
  import { Route } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import Picker from '../Picker.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene, Vector } from './scene'

  type Trail = {object:string;bone:string|null;color:string;points:Vector[]}
  type Issue = {
    kind:'footSlide'|'balance'|'clipping';severity:string;object:string;bone:string|null;other:string|null
    start:number;end:number;peak:number;value:number;unit:string
  }
  type Report = {
    name:string;image:string;frames:number[];trajectories:Trail[];issues:Issue[];issueCount:number;warnings:string[]
    projection:{center:Vector;scale:number}
  }
  let {scene,threadId,pending,compose}:{scene:Scene;threadId:string;pending:string;compose:(text:string)=>void}=$props()
  let target=$state.raw<Scene>(), result=$state.raw<Report>()
  let start=$state(0), end=$state(0), name=$state(''), other=$state(''), bones=$state('')
  let busy=$state(false), error=$state(''), sample=$state(0)
  const options=$derived(target?.objects.filter(o=>['ARMATURE','MESH','EMPTY'].includes(o.type))??[])
  const subject=$derived(options.find(o=>o.name===name))
  const objects=$derived(options.map(o=>({value:o.name,label:o.name,detail:o.type})))
  const meshes=$derived(options.filter(o=>o.type==='MESH'&&o.name!==name).map(o=>({value:o.name,label:o.name})))
  const labels={footSlide:'Foot slide',balance:'Balance',clipping:'Clipping'}
  const valid=$derived(target&&Number.isInteger(start)&&Number.isInteger(end)&&start>=target.start&&start<=end&&end<=target.end)
  const xyz=(pt:Vector)=>pt.map(v=>v.toFixed(3)).join('  ')
  const describe=(i:Issue)=>[labels[i.kind],i.bone||i.object,i.other&&i.other!==i.object?i.other:''].filter(Boolean).join(' · ')
  const range=(i:Issue)=>i.start===i.end?String(i.start):i.start+'–'+i.end

  function open(){
    target=scene
    start=scene.start
    end=scene.end
    name=options.find(o=>o.uid===scene.uid)?.name??options.find(o=>o.type==='ARMATURE')?.name??options[0]?.name??''
    other=bones=error=''
    result=undefined
  }
  async function analyze(){
    if(busy||!target||!valid)return
    const {session,ticket,file,scene:sceneName}=target
    busy=true
    error=''
    result=undefined
    try{
      const report=await call<Report>('studio','motion',{session,ticket,file,scene:sceneName,threadId,
        ...(subject?{uid:subject.uid,name:subject.name}:{}),
        params:{start,end,bones:bones.split(',').map(b=>b.trim()).filter(Boolean),other:other||undefined}})
      if(scene.ticket!==ticket||scene.file!==file||scene.scene!==sceneName)throw Error('The scene changed. Open motion again.')
      sample=0
      result=report
    }catch(e){error=reason(e)}
    finally{busy=false}
  }
  function share(r:Report){
    compose(['Studio motion check · '+JSON.stringify(r.name)+' · frames '+r.frames.join(', '),
      r.issueCount+' possible issues',...r.issues.map(i=>JSON.stringify(i)),...r.warnings].join('\n'))
    target=undefined
  }
</script>

<button class="sw-icon" title="Joint trails and motion checks" aria-label="Joint trails and motion checks"
  disabled={!!pending} onclick={open}><Route/></button>
{#if target}
  <Modal title="Joint trails and motion checks" width={680} close={()=>{if(!busy)target=undefined}}>
    <div class="motion">
      <div class="row">
        <div class="grow"><Picker label="Track object" searchable options={objects} value={name} disabled={busy}
          onchange={v=>{name=v;other=bones='';result=undefined}}/></div>
        <label>Start<input type="number" min={target.start} max={target.end} bind:value={start} disabled={busy} oninput={()=>result=undefined}/></label>
        <label>End<input type="number" min={start} max={target.end} bind:value={end} disabled={busy} oninput={()=>result=undefined}/></label>
      </div>
      <div class="row">
        <div class="grow"><Picker label="Clipping comparison" searchable disabled={busy} value={other}
          options={[{value:'',label:'Automatic clipping check'},...meshes]} onchange={v=>{other=v;result=undefined}}/></div>
        <button class="sw-primary" disabled={!valid||busy} onclick={analyze}>{busy?'Sampling…':'Analyze'}</button>
      </div>
      {#if subject?.type!=='EMPTY'}
        <label>Bones<input placeholder="Automatic, or up to 12 names separated by commas" bind:value={bones}
          disabled={busy} oninput={()=>result=undefined}/></label>
      {/if}
      {#if error}<div class="z-danger" role="alert">{error}</div>{/if}
      {#if result}
        {const r=$derived(result)}
        <div class="sheet">
          <img src={'data:image/png;base64,'+r.image} alt="Joint paths from the front and above"/>
          <svg aria-hidden="true" viewBox="0 0 960 480">
            {#each r.trajectories as trail}
              {const pos=$derived(trail.points[sample].map((v,i)=>(v-r.projection.center[i])*r.projection.scale))}
              <circle cx={240+pos[0]} cy={240-pos[2]} r="7" fill={trail.color} stroke="white" stroke-width="2"/>
              <circle cx={720+pos[0]} cy={240-pos[1]} r="7" fill={trail.color} stroke="white" stroke-width="2"/>
            {/each}
          </svg>
        </div>
        <p>Front (XZ) and top (XY) · Paths run from ring to dot. Red crosses mark issue peaks.</p>
        <label class="row">Frame {r.frames[sample]}
          <input class="grow" type="range" aria-label="Preview sampled frame" min="0" max={r.frames.length-1}
            disabled={r.frames.length===1} bind:value={sample}/>
        </label>
        <div class="tracks">
          {#each r.trajectories as t}
            <div title={t.bone||t.object}><i style:background={t.color}></i>
              <span class="z-clip">{t.bone||t.object}</span><span>{xyz(t.points[sample])}</span>
            </div>
          {/each}
        </div>
        <div class="row">
          <strong class="grow">{r.issueCount} possible {r.issueCount===1?'issue':'issues'} · {r.frames.length} samples</strong>
          <button class="sw-btn" onclick={()=>share(r)}>Add results to draft</button>
        </div>
        {#if r.issueCount>r.issues.length}<p>Showing the {r.issues.length} highest priority issues.</p>{/if}
        <div class="findings">
          {#each r.issues as issue}
            <button class="row" title={'Show peak at frame '+issue.peak} onclick={()=>sample=r.frames.indexOf(issue.peak)}>
              <span class={{high:issue.severity==='high'}}>{issue.severity}</span>
              <span class="grow z-clip">{describe(issue)}</span>
              <span>{Number(issue.value.toFixed(4))} {issue.unit}</span><b>F {range(issue)}</b>
            </button>
          {/each}
        </div>
        {#each r.warnings as warning}<p>{warning}</p>{/each}
      {:else}
        <p>Checks up to 48 frames for mesh crossings, foot sliding and balance. The scene playhead stays in place.</p>
      {/if}
    </div>
  </Modal>
{/if}

<style>
  .motion{display:grid;grid-template-columns:minmax(0,1fr);gap:9px;--sw-muted:var(--muted);font-size:13px;font-variant-numeric:tabular-nums}
  .row,.tracks div{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  .grow{flex:1;min-width:0}
  p,label{color:var(--muted);font-size:12px;line-height:1.4;margin:0}
  .row label{display:flex;align-items:center;gap:5px}
  input:not([type=range]){background:var(--hover);color:var(--text);border:1px solid var(--line);border-radius:6px;padding:6px}
  input[type=number]{width:74px}
  input:not([type]){display:block;width:100%;margin-top:4px}
  .sheet{position:relative;width:min(100%,65vh);margin:auto}
  img,svg{width:100%;display:block;border-radius:6px}
  svg{position:absolute;inset:0;pointer-events:none}
  .tracks{display:grid;gap:5px 14px;grid-template-columns:repeat(auto-fit,minmax(min(100%,250px),1fr));font-size:12px}
  .tracks div{min-width:0;flex-wrap:nowrap}
  .tracks span:last-child{margin-left:auto;white-space:pre;color:var(--muted)}
  i{width:9px;height:9px;flex:none;border-radius:50%}
  .findings{max-height:22vh;overflow:auto}
  .findings button{width:100%;padding:7px;text-align:left;border-bottom:1px solid var(--line);font-size:12px}
  .findings button:hover,.sw-btn{background:var(--hover)}
  .findings span:first-child{width:48px;text-transform:capitalize;color:var(--muted)}
  .findings span.high:first-child{color:var(--danger)}
</style>
