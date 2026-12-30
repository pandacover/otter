<script lang="ts">
  import { untrack } from 'svelte'
  import { RefreshCw } from 'lucide-svelte'
  import { reason } from '../session'
  import type { Item,Scene } from './scene'

  type Value=number|string|boolean
  type Sections=Record<string,Record<string,Value>>
  type Cache={baked:boolean;baking:boolean;external:boolean}
  type System=Cache&{kind:string;modifier:string|null;settingsUsers?:number;settings:Sections[string]
    dynamics?:Sections[string];cloth?:Sections[string];collision?:Sections[string];cache?:Sections[string]}
  type Report={token:string;systems:System[];controls:Record<string,Record<string,string[]>>;groups:string[];rigidCache:Cache}
  let {scene,object,busy,inspect,apply}:{
    scene:Scene;object:Item;busy:boolean
    inspect:(params:Record<string,unknown>)=>Promise<Report>
    apply:(params:Record<string,unknown>)=>Promise<void>
  }=$props()

  type Field=[section:'settings'|'dynamics'|'cloth'|'collision'|'cache',key:string,label:string,initial:Value,options?:string[]]
  const names:Record<string,string>={cloth:'Cloth',hair:'Particle hair',collision:'Collider',soft_body:'Soft body',
    rigid:'Rigid body',particles:'Particles'}
  const fields:Record<string,Field[]>={
    cloth:[
      ['settings','quality','Quality steps',5],['settings','mass','Vertex mass',.3],
      ['settings','vertex_group_mass','Pin group',''],['settings','bending_stiffness','Bending',.5],
      ['settings','air_damping','Air damping',1],['collision','use_collision','Object collisions',true],
      ['collision','use_self_collision','Self collisions',false],
    ],
    hair:[
      ['settings','count','Strands',500],['settings','hair_length','Length',.2],
      ['settings','hair_step','Segments',5],['dynamics','vertex_group_density','Density group',''],
      ['dynamics','use_hair_dynamics','Hair dynamics',true],['cloth','quality','Quality steps',5],
      ['cloth','bending_stiffness','Bending',.5],['cloth','air_damping','Air damping',1],
    ],
    collision:[
      ['settings','thickness_outer','Outer thickness',.02],['settings','thickness_inner','Inner thickness',.2],
      ['settings','cloth_friction','Cloth friction',5],['settings','damping','Damping',.1],
    ],
    soft_body:[
      ['settings','mass','Mass',1],['settings','friction','Friction',.5],['settings','use_goal','Use goal',true],
      ['settings','vertex_group_goal','Goal group',''],['settings','use_self_collision','Self collisions',false],
    ],
    rigid:[
      ['settings','type','Body type','ACTIVE',['ACTIVE','PASSIVE']],
      ['settings','collision_shape','Collision shape','CONVEX_HULL',['BOX','SPHERE','CAPSULE','CYLINDER','CONE','CONVEX_HULL','MESH','COMPOUND']],
      ['settings','mass','Mass',1],['settings','friction','Friction',.5],['settings','restitution','Bounce',0],
      ['settings','kinematic','Animated',false],
    ],
    particles:[
      ['settings','count','Particles',500],['settings','frame_start','Emission start',1],
      ['settings','frame_end','Emission end',100],['settings','lifetime','Lifetime',50],
      ['settings','particle_size','Size',.05],['settings','normal_factor','Normal velocity',1],
    ],
  }
  const cacheFields:Field[]=[['cache','frame_start','Cache start',1],['cache','frame_end','Cache end',250]]
  let report=$state.raw<Report>(), issue=$state(''), reload=$state(0), kind=$state('cloth'), modifier=$state('')
  let changes=$state<Sections>({}), removing=$state(false)
  const source=$derived(JSON.stringify([scene.ticket,scene.snapshot,object.uid,object.stamp,reload]))
  const systems=$derived(report?.systems.filter(s=>s.kind===kind)??[])
  const current=$derived(systems.find(s=>s.modifier===modifier)??systems[0])
  const cache=$derived(kind==='rigid'?report?.rigidCache:current)
  const locked=$derived(cache?.baked||cache?.baking||cache?.external)
  const controls=$derived([...fields[kind],...cacheFields].filter(([section,key])=>report?.controls[kind]?.[section]?.includes(key)))
  function reset(){changes={};removing=false;issue=''}
  $effect(()=>{
    source
    let stale=false
    report=undefined
    reset()
    untrack(()=>inspect({})).then(data=>{
      if(stale)return
      report=data
      if(!data.controls[kind])kind=Object.keys(data.controls)[0]
    }).catch(e=>{if(!stale)issue=reason(e)})
    return ()=>{stale=true}
  })
  function value([section,key,,initial]:Field){
    return changes[section]?.[key]??current?.[section]?.[key]??initial
  }
  function update([section,key]:Field,v:Value){
    changes[section]??={}
    changes[section][key]=v
    if(key==='use_hair_dynamics'&&!v)delete changes.cloth
  }
  const dynamics=$derived(changes.dynamics?.use_hair_dynamics??current?.dynamics?.use_hair_dynamics??true)
  async function save(remove=false){
    if(!report||busy||locked)return
    issue=''
    const params:Record<string,unknown>={token:report.token,kind,action:remove?'remove':'configure',modifier:current?.modifier}
    if(!remove){
      const values:Sections={}
      for(const field of controls){
        const [section,key]=field
        if(section==='cloth'&&!dynamics)continue
        if(current&&changes[section]?.[key]===undefined)continue
        values[section]??={}
        values[section][key]=value(field)
      }
      Object.assign(params,values,{singleUser:true})
    }
    try{await apply(params);reload++}catch(e){issue=reason(e)}
  }
</script>

<div class="sw-line">
  <strong class="z-fill">Simulation</strong>
  <button class="sw-icon" title="Reload simulations" disabled={busy} onclick={()=>reload++}><RefreshCw/></button>
</div>
{#if issue}<p role="alert">{issue}</p>{/if}
{#if report}
  <select aria-label="Simulation type" disabled={busy} bind:value={kind} onchange={()=>{modifier='';reset()}}>
    {#each Object.keys(report.controls) as key}
      <option value={key}>{names[key]}{report.systems.some(s=>s.kind===key)?' · Active':''}</option>
    {/each}
  </select>
  {#if systems.length>1}
    <select aria-label="Simulation modifier" bind:value={modifier} disabled={busy} onchange={reset}>
      {#each systems as system}<option value={system.modifier}>{system.modifier}</option>{/each}
    </select>
  {/if}
  <p>{current?.modifier??(current?'Rigid body in scene world':'Create on '+object.name)}</p>
  {#if locked}<p>This cache is baked, external or busy. Its settings are locked.</p>{/if}
  {#if (current?.settingsUsers??0)>1}<p>Updating shared particle settings makes a copy for this object.</p>{/if}
  <form onsubmit={e=>{e.preventDefault();save()}}>
    <fieldset disabled={busy||locked}>
      {#each controls as field (field[0]+field[1])}
        {@const [,key,label,initial,options]=field}
        {@const currentValue=value(field)}
        {#if field[0]!=='cloth'||dynamics}
          <label>{label}
            {#if typeof initial==='boolean'}
              <input type="checkbox" checked={!!currentValue} onchange={e=>update(field,e.currentTarget.checked)}/>
            {:else if typeof initial==='number'}
              <input type="number" step="any" value={currentValue} required oninput={e=>update(field,e.currentTarget.valueAsNumber)}/>
            {:else}
              <select value={currentValue} onchange={e=>update(field,e.currentTarget.value)}>
                {#if !options}<option value="">None</option>{/if}
                {#each options??report.groups as option}<option value={option}>{option}</option>{/each}
              </select>
            {/if}
          </label>
        {/if}
      {/each}
      <button class="sw-primary" disabled={!!current&&!Object.keys(changes).length}>{current?'Update settings':'Add '+names[kind].toLowerCase()}</button>
      {#if current}
        {#if removing}
          <p>Remove {current.modifier??names[kind]} and its simulation data?</p>
          <div class="sw-line">
            <button class="sw-btn" type="button" onclick={()=>removing=false}>Cancel</button>
            <button class="sw-btn" type="button" onclick={()=>save(true)}>Confirm removal</button>
          </div>
        {:else}
          <button class="sw-btn" type="button" onclick={()=>removing=true}>Remove simulation</button>
        {/if}
      {/if}
    </fieldset>
  </form>
{:else if !issue}
  <p>Reading simulations…</p>
{/if}

<style>
  fieldset{display:grid;grid-template-columns:minmax(0,1fr);gap:9px;padding:0;margin:0;min-width:0;border:none}
  label{display:flex;align-items:center;justify-content:space-between;font-size:12px;gap:8px}
  select,input[type=number]{min-width:0;padding:5px;border:1px solid var(--sw-line);border-radius:6px;background:var(--sw-panel);color:inherit;font-size:12px}
  select{width:100%;margin-top:7px}
  label select,input[type=number]{width:47%;margin-top:0}
  input{accent-color:var(--sw-blue)}
  p{font-size:12px;line-height:1.5;color:var(--sw-muted);overflow-wrap:anywhere}
  [role=alert]{color:#ffb59c}
</style>
