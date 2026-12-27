<script lang="ts">
  import { RefreshCw, Paintbrush } from 'lucide-svelte'
  import Picker from '../Picker.svelte'
  import { reason } from '../session'
  import type { Item,Scene,Vector } from './scene'

  const kinds=['vertex','edge','face'] as const
  type Kind=typeof kinds[number]
  type MeshInfo={
    fingerprint:string;index:number;element:Kind;center:Vector;cage:Vector[];members:number[];memberCount:number
    vertices:number;edges:number;faces:number;boundary:number;nonmanifold:number;loose:number
    topology:boolean;customNormals:boolean;groups:string[];weights:Record<string,number>
  }
  let {scene,object,inspect,apply,busy,hit,viewport}:{
    viewport:ReturnType<typeof import('./viewport.mjs').viewport>
    scene:Scene;object:Item;inspect:(params:Record<string,unknown>)=>Promise<MeshInfo>
    apply:(params:Record<string,unknown>)=>Promise<void>;busy:boolean;hit?:{point:number[],name:string}
  }=$props()
  let element=$state<Kind>('vertex'), index=$state(0), reload=$state(0)
  let manual=$state(false), data=$state.raw<MeshInfo>(), error=$state(''), reading=$state(false)
  let delta=$state<Vector>([0,0,0]), amount=$state(0.1), distance=$state(0.0001)
  let group=$state(''), weight=$state(.5), radius=$state(0), normalize=$state(true)
  const source=$derived([scene.ticket,object.uid,scene.snapshot].join('/'))
  const name=$derived(object.name)
  const mesh=$derived(object.type==='MESH')
  const inactive=$derived(busy||reading)
  const count=$derived(data&&({vertex:data.vertices,edge:data.edges,face:data.faces})[element])
  const current=$derived(data?.index===index&&data?.element===element)
  const valid=(n:number,min:number,max:number)=>Number.isFinite(n)&&n>=min&&n<=max
  const format=(n:number)=>String(Number(n.toFixed(5)))

  $effect(()=>{
    const view=viewport
    if(!current||!data||reading||busy)return
    view.cage(name,data.cage)
    return ()=>view.cage(name,[])
  })

  // Read the latest click only. Blender has one request slot, so stale
  // inspections finish before a new selection is sent over the bridge.
  let queue=Promise.resolve()
  let lastHit:typeof hit
  $effect(()=>{
    source
    reload
    const picked=hit
    const target=element
    if(picked!==lastHit){manual=false;lastHit=picked}
    if(!mesh)return
    const point=!manual&&name===picked?.name?picked.point:undefined
    let stale=false
    reading=true
    error=''
    queue=queue.then(async()=>{
      if(stale)return
      const next=await inspect({element:target,index,point})
      if(stale)return
      data=next
      index=next.index
      if(!next.groups.includes(group))group=next.groups.find(g=>Object.hasOwn(next.weights,g))??next.groups[0]??''
    }).catch(e=>{
      if(!stale){error=reason(e);data=undefined}
    }).finally(()=>{if(!stale)reading=false})
    return ()=>{stale=true}
  })
  function readIndex(){
    if(Number.isInteger(index)&&index>=0){manual=true;reload++}
  }
  async function change(action:string,options:Record<string,unknown>={}){
    if(!current||!data||inactive)return
    error=''
    try{
      await apply({action,element,index,fingerprint:data.fingerprint,...options})
      if(action==='move')delta=[0,0,0]
      // Connectivity changes can invalidate an index, even on the same object.
      if(['repair','subdivide','extrude'].includes(action)){manual=true;index=0}
      reload++
    }catch(e){error=reason(e)}
  }
</script>

{#if !mesh}
  <p>Choose an editable mesh.</p>
{:else}
  <div class="model">
    <div class="row">
      {#each kinds as kind}
        <button class="sw-btn" disabled={busy} aria-pressed={element===kind}
          onclick={()=>{index=0;element=kind}}>{kind}</button>
      {/each}
    </div>
    <p>Click the mesh to pick the nearest {element} on the original geometry, or enter its index.</p>
    <form class="row" onsubmit={e=>{e.preventDefault();readIndex()}}>
      <input aria-label="Element index" min="0" type="number" step="1" bind:value={index}
        disabled={inactive} required/>
      <span>{count?'/ '+(count-1):''}</span>
      <button class="sw-btn" aria-label="Inspect index" title="Inspect index" disabled={inactive}><RefreshCw/>Inspect</button>
    </form>
    {#if error}<p class="issue" role="alert">{error}</p>{/if}
    {#if reading}<p role="status">Reading mesh…</p>
    {:else if data&&current}
      <div class="values">
        <strong>{data.center.map(format).join(' · ')}</strong> local XYZ
        {#if element!=='vertex'}
          <div>Vertices {data.members.join(', ')}{data.memberCount>data.members.length?'…':''}</div>
        {/if}
      </div>
      {#if data.topology}
        {#if data.customNormals}<p>Custom normals detected. Check surface shading after editing.</p>{/if}
        <div class="row">
          {#each ['X','Y','Z'] as axis,i}
            <label>Δ{axis}<input type="number" step="any" bind:value={delta[i]}/></label>
          {/each}
        </div>
        <button class="sw-primary" disabled={inactive||!delta.some(Boolean)||!delta.every(v=>valid(v,-100000,100000))}
          onclick={()=>change('move',{delta})}>Move {element}</button>
        {#if element==='edge'}
          <button class="sw-btn" disabled={inactive} onclick={()=>change('subdivide')}>Split at midpoint</button>
        {:else if element==='face'}
          <div class="row">
            <label>Distance<input type="number" step="any" bind:value={amount}/></label>
            <button class="sw-btn" disabled={inactive||!amount||!valid(amount,-10000,10000)}
              onclick={()=>change('extrude',{amount})}>Extrude face</button>
          </div>
        {/if}
      {:else}
        <p>Use Blender for geometry edits on meshes with shape keys.</p>
      {/if}
      {#if element==='vertex'}
        <details>
          <summary>Weight paint</summary>
          {#if data.groups.length}
            <Picker label="Vertex group" searchable value={group} onchange={v=>group=v}
              options={data.groups.map(name=>({value:name,label:name}))}/>
            <p>Current weight {format(Object.hasOwn(data.weights,group)?data.weights[group]:0)}</p>
            <div class="row">
              <label>Weight<input type="number" min="0" max="1" step="any" bind:value={weight}/></label>
              <label>Radius<input type="number" min="0" step="any" bind:value={radius}/></label>
            </div>
            <label class="check"><input type="checkbox" bind:checked={normalize}/>Normalize unlocked weights</label>
            <p>Zero radius paints one vertex. A larger brush fades through the mesh in local units.</p>
            <button class="sw-primary" disabled={inactive||!group||!valid(weight,0,1)||!valid(radius,0,10000)}
              onclick={()=>change('weight',{group,weight,radius,normalize})}><Paintbrush/>Apply brush</button>
          {:else}
            <p>Choose a mesh with unlocked vertex groups. Rigged meshes use deform bones only.</p>
          {/if}
        </details>
      {/if}
      <details>
        <summary>Topology</summary>
        <p>{data.vertices} vertices · {data.edges} edges · {data.faces} faces</p>
        <p>{data.boundary} boundary edges · {data.nonmanifold} other non-manifold edges · {data.loose} isolated vertices</p>
        {#if data.topology}
          <button class="sw-btn" disabled={inactive} onclick={()=>change('normals')}>Recalculate normals</button>
          <label>Merge distance<input type="number" step="any" min="0.00000001" max="1" bind:value={distance}/></label>
          <p>Weld nearby vertices, dissolve degeneracies, remove isolated vertices and recalculate normals across the mesh.</p>
          <button class="sw-btn" disabled={inactive||!valid(distance,1e-8,1)}
            onclick={()=>change('repair',{distance})}>Repair mesh</button>
        {/if}
      </details>
    {/if}
  </div>
{/if}

<style>
  .model{display:grid;gap:9px;grid-template-columns:minmax(0,1fr);font-size:12px}
  .row{display:flex;align-items:end;gap:6px}
  form.row{align-items:center}
  .row>*{flex:1;min-width:0}
  .row button{padding-inline:6px;white-space:nowrap;text-transform:capitalize}
  .row button[aria-pressed=true]{color:var(--sw-blue);background:var(--sw-accent)}
  p,label,.values,span{font-size:11px;line-height:1.5;color:var(--sw-muted);margin:0;overflow-wrap:anywhere}
  .values{background:#151922;border-radius:6px;padding:7px}
  strong{font:12px var(--mono);color:#e4edfc}
  input[type=number]{background:#12151b;color:#eaf1ff;font:12px var(--mono);padding:6px 4px;width:100%;border-radius:5px;border:1px solid var(--sw-line)}
  label input[type=number]{margin-top:3px}
  .check{display:flex;gap:6px;align-items:center}
  .issue{color:#ffb7aa}
  details{border-top:1px solid var(--sw-line);padding-top:8px}
  summary{cursor:pointer;color:#e4edfc}
  details>*:not(summary),details :global(button.field){margin-top:8px}
  details>button,details>label{width:100%;display:block}
  details :global(button.field){background:#242933;color:#e1eafb;border-color:var(--sw-line);box-shadow:none;justify-content:flex-start}
</style>
