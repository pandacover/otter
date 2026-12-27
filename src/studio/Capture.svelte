<script lang="ts">
  import { Video } from 'lucide-svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Item, Scene } from './scene'

  type Clip={count:number;sampled:number;frames:number;preview:[number,number,boolean][][]}
  type Report={clip:Clip|null;mapping:Record<string,string>;bones:string[];roles:string[];reason:string;token:string}
  let {scene,object,threadId,busy,inspect,apply}:{
    scene:Scene;object:Item;threadId:string;busy:boolean
    inspect:(params:Record<string,unknown>)=>Promise<Report>
    apply:(params:Record<string,unknown>)=>Promise<void>
  }=$props()
  const edges=[[0,1],[0,6],[1,7],[6,7],[0,2],[2,4],[1,3],[3,5],[6,8],[8,10],[10,12],[7,9],[9,11],[11,13]]
  let report=$state.raw<Report>(), error=$state(''), working=$state(false), reading=$state(false)
  let reload=$state(0), offset=$state(0), duration=$state(4), sample=$state(0)
  let start=$derived(scene.start), heading=$state(0), smoothing=$state(.35)
  let mapping=$state<Record<string,string>>({})
  const selected=$derived(Object.values(mapping).filter(Boolean))
  const points=$derived(report?.clip?.preview[sample])
  const duplicate=$derived(new Set(selected).size!==selected.length)
  const fits=$derived(Number.isInteger(start)&&start>=scene.start&&start+(report?.clip?.frames??1)-1<=scene.end)
  const locked=$derived(busy||reading||working)
  const source=$derived(JSON.stringify([scene.session,scene.ticket,scene.snapshot,object.uid]))
  let rig=''
  $effect(()=>{
    source
    reload
    if(object.type!=='ARMATURE')return
    const id=JSON.stringify([scene.session,scene.ticket,object.uid])
    let stale=false
    reading=true
    error=''
    Promise.resolve().then(async()=>{
      if(stale)return
      const next=await inspect({preview:true})
      if(stale)return
      if(id!==rig||!report||report.bones.join('\n')!==next.bones.join('\n')){
        mapping={...next.mapping}
        rig=id
      }
      report=next
      sample=0
    }).catch(e=>{if(!stale){error=reason(e);report=undefined}})
      .finally(()=>{if(!stale)reading=false})
    return ()=>{stale=true}
  })

  async function capture(){
    working=true
    error=''
    try{
      const {session,ticket,file,scene:name}=scene
      const result=await call<{canceled:boolean}>('studio','captureVideo',{
        threadId,session,ticket,file,scene:name,offset,duration
      })
      if(!result.canceled)reload++
    }catch(e){error=reason(e)}
    finally{working=false}
  }

  async function retarget(){
    if(!report||locked)return
    error=''
    try{
      await apply({action:'retarget',token:report.token,start,heading,smoothing,
        mapping:Object.fromEntries(Object.entries(mapping).filter(([,name])=>name))})
    }catch(e){error=reason(e)}
  }
</script>

{#if object.type!=='ARMATURE'}
  <p>Select a character armature to capture motion from video.</p>
{:else}
  <div class="capture">
    <strong>Reference video</strong>
    <small>Choose a full-body view of one person. Video stays on this device. The pose track lasts for this session.</small>
    <div class="pair">
      <label>Offset (s)<input type="number" min="0" max="86400" step=".1" bind:value={offset}/></label>
      <label>Length (s)<input type="number" min=".4" max="10" step=".1" bind:value={duration}/></label>
    </div>
    <button class="sw-btn" onclick={capture}
      disabled={locked||!(offset>=0&&offset<=86400&&duration>=.4&&duration<=10)}>
      <Video/>{working?'Extracting poses…':report?.clip?'Replace video':'Choose video'}
    </button>
    {#if report?.clip}
      <small>{report.clip.count} of {report.clip.sampled} poses detected · {report.clip.frames} frames</small>
      {#if points}
        <svg viewBox="-125 -115 250 230" role="img" aria-label="Captured pose">
          {#each edges as [a,b]}
            <line x1={points[a][0]} y1={points[a][1]} x2={points[b][0]} y2={points[b][1]}
              opacity={points[a][2]&&points[b][2]?1:.2}/>
          {/each}
          {#each points as [x,y,visible]}
            {#if visible}<circle cx={x} cy={y} r="4"/>{/if}
          {/each}
        </svg>
        <input type="range" min="0" max={report.clip.preview.length-1} bind:value={sample} aria-label="Scrub pose track"/>
      {/if}
      <strong>Retarget limbs</strong>
      <small>In-place rotations for unlocked FK bones. Start with unmapped parents in their rest pose.</small>
      <div class="pair">
        <label>Start frame<input type="number" min={scene.start} max={scene.end} bind:value={start}/></label>
        <label>Heading (°)<input type="number" min="-180" max="180" bind:value={heading}/></label>
      </div>
      <label>Smoothing · {Math.round(smoothing*100)}%
        <input type="range" min="0" max=".9" step=".05" bind:value={smoothing}/>
      </label>
      <details open={!selected.length}>
        <summary>{selected.length} of {report.roles.length} segments mapped</summary>
        {#each report.roles as role}
          <label class="bone">{role}
            <select bind:value={mapping[role]}>
              <option value="">Skip</option>
              {#each report.bones as name}<option value={name}>{name}</option>{/each}
            </select>
          </label>
        {/each}
      </details>
      {#if report.reason}<small>{report.reason}</small>
      {:else if duplicate}<small>Choose a different bone for each segment.</small>
      {:else if !fits}<small>Fit all {report.clip.frames} frames within {scene.start}–{scene.end}.</small>{/if}
      <button class="sw-primary" onclick={retarget}
        disabled={locked||!!report.reason||!selected.length||duplicate||!fits||!(Math.abs(heading)<=180)}>
        Add motion layer
      </button>
    {:else if reading}<small>Reading armature…</small>{/if}
    {#if error}<small role="alert">{error}</small>
      <button class="sw-btn" disabled={locked} onclick={()=>reload++}>Refresh capture</button>
    {/if}
  </div>
{/if}

<style>
  .capture,label{display:grid;gap:9px;font-size:12px;min-width:0}
  label{gap:4px}
  small{line-height:1.5;color:var(--sw-muted);font-size:11px}
  .pair,.bone{display:grid;grid-template-columns:1fr 1fr;gap:8px;align-items:center}
  .bone{grid-template-columns:80px minmax(0,1fr);margin-top:6px}
  input,select{width:100%;min-width:0;box-sizing:border-box;accent-color:var(--sw-blue)}
  summary{cursor:pointer}
  svg{width:100%;height:138px;background:var(--sw-accent);border-radius:8px}
  line{stroke:var(--sw-blue);stroke-width:4}
  circle{fill:currentColor}
  [role=alert]{color:#ea967c;overflow-wrap:anywhere}
</style>
