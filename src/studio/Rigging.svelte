<script lang="ts">
  import { untrack } from 'svelte'
  import type { Item, Scene } from './scene'

  type Params = Record<string, unknown>
  type Control = {name:string; target:string; strength:number; chain:number; muted:boolean}
  type Report = {
    token:string; bones:string[]; targetBones:string[]; tip?:number[]; controls?:Control[]
    preserved?:boolean; gripped?:boolean
    contact?:{boundsOverlap:boolean; distances:Record<string, number>; intersections:number|null}
  }
  let {scene, object, inspect, apply, busy}:{
    scene:Scene; object:Item; inspect:(params:Params)=>Promise<Report>
    apply:(params:Params)=>Promise<void>; busy:boolean
  }=$props()

  let bone=$state(''), target=$state(''), mode=$state<'grip'|'contact'>('grip')
  let start=$state(0), end=$state(0), strength=$state(1), chain=$state(2)
  let offset=$state([0,0,0]), rotation=$state([0,0,0]), axis=$state('auto'), gap=$state(.001)
  let report=$state.raw<Report>(), reading=$state(false), error=$state('')
  let generation=0
  const arm=$derived(object.type==='ARMATURE')
  const supported=$derived(arm||object.type==='MESH')
  const locked=$derived(busy||reading)
  const targets=$derived(scene.objects.filter(o=>o.uid!==object.uid&&(
    arm?['EMPTY','MESH','LIGHT','CAMERA'].includes(o.type):o.type===(mode==='grip'?'ARMATURE':'MESH'))))
  const scope=$derived(JSON.stringify([scene.ticket,object.uid]))
  const options=$derived(JSON.stringify([scope,scene.frame,scene.snapshot,mode,bone,target]))
  const names=$derived((arm?report?.bones:report?.targetBones)??[])
  const contact=$derived(report?.contact)
  const distance=$derived(contact?(axis==='auto'?Math.min(...Object.values(contact.distances)):contact.distances[axis]):0)
  let inspected=$state('')

  $effect(()=>{
    scope
    untrack(()=>{
      bone=target=error=inspected=''
      mode='grip'
      report=undefined
      chain=2
      offset=[0,0,0]; rotation=[0,0,0]
      start=Math.min(scene.frame,scene.end-1)
      end=Math.min(scene.end,scene.frame+12)
    })
  })

  async function read(key:string){
    const id=++generation
    reading=true
    error=''
    report=undefined
    try{
      const result=await inspect({bone,target})
      if(id!==generation||options!==key)return
      report=result
      if(arm&&result.bones.length===1)chain=1
    }catch(e){if(id===generation)error=String(e)}
    finally{if(id===generation)reading=false}
  }

  $effect(()=>{
    if(!supported||locked||inspected===options)return
    inspected=options
    untrack(()=>void read(inspected))
  })

  async function run(action:string, params:Params={}){
    if(!report||locked||options!==inspected)return
    reading=true
    error=''
    try{
      await apply({action,bone,target,token:report.token,...params})
      inspected=''
    }catch(e){error=String(e)}
    finally{reading=false}
  }
</script>

<div class="rig">
  {#if !supported}
    <p>Select a rig for IK and foot planting, or a mesh for grips and contacts.</p>
  {:else}
    <div class="line">
      <strong>{arm?'Pose controls':'Mesh contacts'}</strong>
      <button class="sw-btn" disabled={locked} onclick={()=>inspected=''}>Inspect again</button>
    </div>
    {#if !arm}
      {#if report?.preserved!==undefined}
        <label class="line">
          Preserve deformation volume
          <input type="checkbox" checked={report.preserved} disabled={locked}
            onchange={e=>run('volume',{preserved:e.currentTarget.checked})}/>
        </label>
      {/if}
      <div class="pair">
        <button class="sw-btn" aria-pressed={mode==='grip'} disabled={locked}
          onclick={()=>{mode='grip';target=bone=''}}>Weapon grip</button>
        <button class="sw-btn" aria-pressed={mode==='contact'} disabled={locked}
          onclick={()=>{mode='contact';target=bone=''}}>Collision</button>
      </div>
    {/if}

    <label>{arm?'IK target':mode==='grip'?'Hand rig':'Obstacle'}
      <select disabled={locked} value={target} onchange={e=>{target=e.currentTarget.value;if(!arm)bone=''}}>
        <option value="">{arm?'Use a plant anchor':'Select object'}</option>
        {#each targets as t}<option value={t.name}>{t.name}</option>{/each}
      </select>
    </label>
    {#if arm||mode==='grip'&&target}
      <label>{arm?'End bone':'Hand bone'}
        <select value={bone} disabled={locked} onchange={e=>bone=e.currentTarget.value}>
          <option value="">Choose bone</option>
          {#each names as name}<option value={name}>{name}</option>{/each}
        </select>
      </label>
    {/if}
    {#if arm&&bone&&report}
      {#each report.controls??[] as c}
        <small>{c.name} · {c.target} · {c.muted?'off':Math.round(c.strength*100)+'%'}</small>
      {/each}
      <div class="pair">
        <label>Chain length<input type="number" min="1" max="8" bind:value={chain}/></label>
        <label>IK strength<input type="number" min="0" max="1" step=".05" bind:value={strength}/></label>
      </div>
      <div class="pair">
        <button class="sw-primary" disabled={!target||locked} onclick={()=>run('ik',{chain,strength})}>Apply IK</button>
        <button class="sw-btn" disabled={locked||!report.controls?.some(c=>!c.muted&&['Zero IK','Zero Foot Plant'].includes(c.name))}
          onclick={()=>run('fk')}>Return to FK</button>
      </div>
      <strong>Foot planting</strong>
      <p>Anchor the tip at frame {scene.frame}. A new range replaces this bone’s last Studio plant.</p>
      <div class="pair">
        <label>Start<input type="number" min={scene.start} max={scene.frame} bind:value={start}/></label>
        <label>End<input type="number" min={scene.frame} max={scene.end} bind:value={end}/></label>
      </div>
      <button class="sw-primary" disabled={locked||start>=end||start>scene.frame||end<scene.frame}
        onclick={()=>run('plant',{chain,start,end})}>Plant bone tip</button>
    {:else if !arm&&mode==='grip'&&report}
      {#if target&&bone}
        <p>Follow the hand bone’s tail. Position and rotation use local bone axes.</p>
        {#each [offset,rotation] as xyz,i}
          <span>{i?'Rotation · degrees':'Offset · scene units'}</span>
          <div class="triple">
            {#each ['X','Y','Z'] as label,j}
              <label>{label}<input type="number" step={i?5:.01} bind:value={xyz[j]}/></label>
            {/each}
          </div>
        {/each}
        <button class="sw-primary" disabled={locked} onclick={()=>run('grip',{offset,rotation})}>Align and attach</button>
      {/if}
      {#if report.gripped}
        <button class="sw-btn" disabled={locked} onclick={()=>run('release')}>Release in place</button>
      {/if}
    {:else if contact}
      {#if contact.boundsOverlap}
        <strong>{contact.intersections===null?'Bounds overlap':contact.intersections+' intersecting triangle pairs'}</strong>
        <p>Separate world bounds at frame {scene.frame}. Bounds can overlap even when the surfaces are clear.</p>
        <div class="pair">
          <label>Direction
            <select bind:value={axis}>
              {#each ['auto','+X','-X','+Y','-Y','+Z','-Z'] as a}<option value={a}>{a}</option>{/each}
            </select>
          </label>
          <label>Gap<input type="number" min="0" max="1" step=".001" bind:value={gap}/></label>
        </div>
        <button class="sw-primary" disabled={locked||!Number.isFinite(gap)}
          onclick={()=>run('separate',{axis,gap})}>Separate by {(distance+Math.max(.00001,gap||0)).toFixed(4)}</button>
      {:else}<p>Bounds are clear at frame {scene.frame}.</p>{/if}
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
  {/if}
</div>

<style>
  .rig{display:grid;gap:9px;grid-template-columns:minmax(0,1fr);font-size:12px}
  .line{display:flex;align-items:center;justify-content:space-between;gap:5px}
  .pair,.triple{display:grid;gap:6px;grid-template-columns:repeat(2,minmax(0,1fr))}
  .triple{grid-template-columns:repeat(3,minmax(0,1fr))}
  label{display:grid;gap:4px;min-width:0}
  input[type=number],select{width:100%;min-width:0;box-sizing:border-box;color:inherit;background:#242730;
    border:1px solid var(--sw-line,#434653);border-radius:6px;padding:5px;font:inherit}
  p,small{margin:0;line-height:1.45;color:#b2b7c6;overflow-wrap:anywhere}
  p[role=alert]{color:#ffae93}
  button[aria-pressed=true]{background:#435663;color:white}
</style>
