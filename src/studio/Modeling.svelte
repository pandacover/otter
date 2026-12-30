<script lang="ts">
  import { RefreshCw, Paintbrush } from 'lucide-svelte'
  import Picker from '../Picker.svelte'
  import { reason } from '../session'
  import type { Item,Scene,Vector } from './scene'

  const kinds=['vertex','edge','face'] as const
  type Kind=typeof kinds[number]
  type SculptPreview={affected:number;points:Vector[]}
  type MeshInfo={
    fingerprint:string;index:number;element:Kind;center:Vector;cage:Vector[];members:number[];memberCount:number
    vertices:number;edges:number;faces:number;boundary:number;nonmanifold:number;loose:number
    topology:boolean;customNormals:boolean;groups:string[];weights:Record<string,number>
    sculpt?:SculptPreview|null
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
  let sculpting=$state(false), brushSize=$state(.05), strength=$state(.01), previewing=$state(false)
  let stroke=$state<{index:number;center:Vector}[]>([])
  let preview=$state.raw<{key:string;result:SculptPreview}>()
  let proportional=$state(false), connected=$state(true), influence=$state(.2), falloff=$state('smooth')
  let mode=$state('inflate'), axis=$state(2), segments=$state(2)
  const brush=$derived({stroke:stroke.map(p=>p.index),radius:brushSize,strength,brush:mode,falloff,
    delta:mode==='grab'?delta:undefined,normal:mode==='flatten'?[0,1,2].map(i=>Number(i===axis)):undefined})
  const maxStrength=$derived(mode==='inflate'?brushSize:1)
  const validDelta=$derived(delta.some(Boolean)&&delta.every(v=>valid(v,-100000,100000)))
  const strokeKey=$derived(JSON.stringify([scene.ticket,object.uid,data?.fingerprint,brush]))
  const proposed=$derived(preview?.key===strokeKey?preview.result:undefined)
  const source=$derived([scene.ticket,object.uid,scene.snapshot].join('/'))
  const name=$derived(object.name)
  const mesh=$derived(object.type==='MESH')
  const inactive=$derived(busy||reading||previewing)
  const count=$derived(data&&({vertex:data.vertices,edge:data.edges,face:data.faces})[element])
  const current=$derived(data?.index===index&&data?.element===element)
  const valid=(n:number,min:number,max:number)=>Number.isFinite(n)&&n>=min&&n<=max
  const format=(n:number)=>String(Number(n.toFixed(5)))

  $effect(()=>{
    const view=viewport
    if(!current||!data||reading||busy)return
    if(sculpting&&element==='vertex'&&stroke.length)
      view.cage(name,proposed?.points??stroke.map(p=>p.center),false)
    else view.cage(name,data.cage)
    return ()=>view.cage(name,[])
  })

  // Read the latest click only. Blender has one request slot, so stale
  // inspections finish before a new selection is sent over the bridge.
  let queue=Promise.resolve()
  let lastHit:typeof hit
  function addPoint(info:MeshInfo){
    if(stroke.length<32&&stroke.at(-1)?.index!==info.index)
      stroke.push({index:info.index,center:info.center})
  }
  function previewStroke(){
    if(inactive||!current||!data)return
    const key=strokeKey, fingerprint=data.fingerprint
    const params={element:'vertex',index,...brush}
    error=''
    previewing=true
    queue=queue.then(async()=>{
      if(key!==strokeKey)return
      const next=await inspect(params)
      if(next.fingerprint!==fingerprint||!next.sculpt)
        throw Error('The mesh changed. Inspect it again before sculpting.')
      if(strokeKey===key)preview={key,result:next.sculpt}
    }).catch(e=>{error=reason(e)}).finally(()=>{previewing=false})
  }
  $effect(()=>{
    source
    reload
    const picked=hit
    const target=element
    const clicked=picked!==lastHit
    if(clicked){manual=false;lastHit=picked}
    if(!mesh)return
    const point=!manual&&name===picked?.name?picked.point:undefined
    let stale=false
    reading=true
    error=''
    queue=queue.then(async()=>{
      if(stale)return
      const next=await inspect({element:target,index,point})
      if(stale)return
      if(data?.fingerprint!==next.fingerprint){stroke=[];preview=undefined}
      if(clicked&&point&&sculpting&&target==='vertex')addPoint(next)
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
      await apply({action,element,index,token:data.fingerprint,fingerprint:data.fingerprint,...options})
      if(action==='sculpt'){stroke=[];preview=undefined}
      if(action==='move')delta=[0,0,0]
      // Connectivity changes can invalidate an index, even on the same object.
      if(['repair','subdivide','extrude','bevel','dissolve'].includes(action)){manual=true;index=0}
      reload++
    }catch(e){error=reason(e)}
  }
</script>

{#snippet falloffPicker()}
  <label>Falloff
    <select bind:value={falloff}>
      {#each ['smooth','linear','constant','sharp','sphere','root'] as shape}<option value={shape}>{shape}</option>{/each}
    </select>
  </label>
{/snippet}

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
      {#if !data.topology}<p>Moves and brushes preserve shape key offsets. Topology is locked.</p>{/if}
      {#if data.customNormals}<p>Custom normals detected. Check surface shading after editing.</p>{/if}
        <div class="row">
          {#each ['X','Y','Z'] as axis,i}
            <label>Δ{axis}<input type="number" step="any" bind:value={delta[i]}/></label>
          {/each}
        </div>
        <label class="check"><input type="checkbox" bind:checked={proportional}/>Proportional editing</label>
        {#if proportional}
          <div class="row">
            <label>Radius<input type="number" min=".000001" step="any" bind:value={influence}/></label>
            {@render falloffPicker()}
          </div>
          <label class="check"><input type="checkbox" bind:checked={connected}/>Connected vertices only</label>
        {/if}
        <button class="sw-primary" disabled={inactive||!validDelta||(proportional&&!valid(influence,1e-6,100000))}
          onclick={()=>change('move',proportional?{delta,radius:influence,connected,falloff}:{delta})}>Move {element}</button>
      {#if data.topology}
        {#if element==='edge'}
          <button class="sw-btn" disabled={inactive} onclick={()=>change('subdivide')}>Split at midpoint</button>
        {:else if element==='face'}
          <div class="row">
            <label>Distance<input type="number" step="any" bind:value={amount}/></label>
            <button class="sw-btn" disabled={inactive||!amount||!valid(amount,-10000,10000)}
              onclick={()=>change('extrude',{amount})}>Extrude face</button>
          </div>
        {/if}
      {/if}
      {#if element==='vertex'}
          <details bind:open={sculpting}>
            <summary>Sculpt brush</summary>
            <div class="row">
              <label>Brush
                <select bind:value={mode}>
                  {#each ['inflate','smooth','pinch','flatten','grab'] as option}<option value={option}>{option}</option>{/each}
                </select>
              </label>
              {@render falloffPicker()}
            </div>
            {#if mode==='flatten'}
              <label>Plane normal<select bind:value={axis}>
                {#each ['X','Y','Z'] as label,i}<option value={i}>{label}</option>{/each}
              </select></label>
            {/if}
            <p>Click the mesh to extend the stroke. {mode==='inflate'?'Use a signed displacement in local units.':mode==='grab'?'Set the XYZ offset above. Strength scales this offset.':'Strength controls the blend from 0 to 1.'}</p>
            <div class="row">
              <label>Radius<input type="number" min="0.000001" max="10000" step="any" bind:value={brushSize}/></label>
              <label>Strength<input type="number" min={-maxStrength} max={maxStrength} step="any" bind:value={strength}/></label>
            </div>
            <div class="row">
              <button class="sw-btn" disabled={inactive||stroke.length>=32||stroke.at(-1)?.index===index}
                onclick={()=>data&&addPoint(data)}>Add #{index}</button>
              <button class="sw-btn" disabled={inactive||!stroke.length} onclick={()=>stroke.pop()}>Undo point</button>
              <button class="sw-btn" disabled={inactive||!stroke.length} onclick={()=>stroke=[]}>Clear</button>
            </div>
            <p>{stroke.length}/32 points{proposed?' · '+proposed.affected+' vertices · Previewing displaced path':''}</p>
            {#if proposed}
              <button class="sw-primary" disabled={inactive} onclick={()=>change('sculpt',brush)}>Apply stroke</button>
            {:else}
              <button class="sw-btn" disabled={inactive||!stroke.length||!strength||!valid(brushSize,1e-6,10000)||!valid(strength,-maxStrength,maxStrength)||(mode==='grab'&&!validDelta)}
                onclick={previewStroke}>{previewing?'Calculating…':'Preview stroke'}</button>
            {/if}
          </details>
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
          {#if element!=='face'}
            <div class="row">
              <label>Bevel width<input type="number" step="any" min=".00000001" bind:value={amount}/></label>
              <label>Segments<input type="number" step="1" min="1" max="16" bind:value={segments}/></label>
            </div>
            <button class="sw-btn" disabled={inactive||!valid(amount,1e-8,10000)||!Number.isInteger(segments)||!valid(segments,1,16)}
              onclick={()=>change('bevel',{indices:[index],amount,segments})}>Bevel {element}</button>
          {/if}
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
  select{margin-top:3px;text-transform:capitalize}
  select,input[type=number]{background:#12151b;color:#eaf1ff;font:12px var(--mono);padding:6px 4px;width:100%;border-radius:5px;border:1px solid var(--sw-line)}
  label input[type=number]{margin-top:3px}
  .check{display:flex;gap:6px;align-items:center}
  .issue{color:#ffb7aa}
  details{border-top:1px solid var(--sw-line);padding-top:8px}
  summary{cursor:pointer;color:#e4edfc}
  details>*:not(summary),details :global(button.field){margin-top:8px}
  details>button,details>label{width:100%;display:block}
  details :global(button.field){background:#242933;color:#e1eafb;border-color:var(--sw-line);box-shadow:none;justify-content:flex-start}
</style>
