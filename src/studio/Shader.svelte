<script lang="ts">
  import { untrack } from 'svelte'
  import { RefreshCw, Link2, Unlink } from 'lucide-svelte'
  import type { Item, Scene, ShaderGraph } from './scene'
  import type { viewport as createViewport } from './viewport.mjs'
  import { reason } from '../session'

  type Value=string|boolean|number|number[]|null
  type Socket={index:number;name:string;enabled:boolean;writable:boolean;linked:boolean;value:Value}
  type NodeRow={node:string;type:string;location:number[];inputs:Socket[];outputs:Socket[];properties:Record<string,Value>}
  type Report={token:string;material:string|null;managed:boolean;graph:ShaderGraph;nodes:number;users:number;editable:boolean
    nodeTree:NodeRow[];links:{from:string[];to:string[]}[];nodeTypes:string[];nextOffset:number|null}
  let {object,scene,busy,viewport,inspect,apply}:{
    object:Item;scene:Scene;busy:boolean;viewport:ReturnType<typeof createViewport>
    inspect:(p:Record<string,unknown>)=>Promise<Report>
    apply:(p:Record<string,unknown>)=>Promise<void>
  }=$props()
  const links=[
    {key:'linkColor',source:'Color ramp',socket:'Base color'},
    {key:'linkRoughness',source:'Factor',socket:'Roughness'},
    {key:'linkNormal',source:'Bump',socket:'Normal'},
  ] as const
  let report=$state.raw<Report>(), graph=$state<ShaderGraph>()
  let issue=$state(''), reload=$state(0), live=$state(true), available=$state(true)
  let slot=$state(0), offset=$state(0), mode=$state<'nodes'|'recipe'>()
  let nodeName=$state(''), field=$state(''), from=$state(''), draft=$state(''), newType=$state('ShaderNodeValue')
  let remove=$state(false), singleUser=$state(false)
  const direct=$derived(mode?mode==='nodes':!!report?.material&&!report.managed)
  const page=$derived(report?.nodeTree??[])
  const node=$derived(page.find(n=>n.node===nodeName)??page[0])
  const incoming=$derived(report?.links.filter(link=>link.to[0]===node?.node)??[])
  const options=$derived.by(()=>{
    if(!node)return []
    const choices:{id:string;label:string;value:Value;linked:boolean;writable:boolean;operation:Record<string,unknown>}[]=[]
    for(const direction of ['input','output'] as const){
      for(const socket of direction==='input'?node.inputs:node.outputs){
        if(!socket.enabled||(direction==='output'&&!socket.writable))continue
        choices.push({id:direction+socket.index,label:(direction==='input'?'In':'Out')+' · '+socket.name+' #'+socket.index,
          value:socket.value,linked:direction==='input'&&socket.linked,writable:socket.writable,operation:{[direction]:socket.index}})
      }
    }
    for(const [property,value] of Object.entries(node.properties))
      choices.push({id:property,label:'Property · '+property,value,linked:false,writable:true,operation:{property}})
    return choices
  })
  const selected=$derived(options.find(option=>option.id===field)??options[0])
  const outputs=$derived(page.filter(n=>n!==node).flatMap(n=>n.outputs.filter(s=>s.enabled).map(s=>({
    label:n.node+' · '+s.name+' #'+s.index,value:JSON.stringify([n.node,s.index])
  }))))
  $effect(()=>{
    const value=selected?.value
    draft=Array.isArray(value)?value.join(', '):String(value??'')
    from=''
    remove=false
  })
  async function change(op:Record<string,unknown>){
    if(!report||busy)return
    issue=''
    try{
      await apply({action:'nodes',slot,token:report.token,singleUser,ops:[op]})
      if(op.op==='delete'){nodeName='';offset=Math.max(0,offset-(page.length===1?10:0))}
      reload++
    }catch(e){issue=reason(e)}
  }
  function update(){
    const current=selected.value
    let value:Value=draft
    if(typeof current==='boolean')value=draft==='true'
    if(Array.isArray(current)||typeof current==='number'){
      const parts=draft.split(',').map(x=>x.trim()?Number(x):NaN)
      if(parts.length!==(Array.isArray(current)?current.length:1)||!parts.every(Number.isFinite)){
        issue='Enter the same number of numeric components, separated by commas.'
        return
      }
      value=Array.isArray(current)?parts:parts[0]
    }
    change({op:'set',node:node.node,...selected.operation,value})
  }
  const source=$derived(JSON.stringify([scene.snapshot,object.uid,object.stamp,slot,offset,reload]))
  $effect(()=>{
    source
    let stale=false
    issue='';graph=undefined;report=undefined
    untrack(()=>inspect({slot,offset})).then(data=>{
      if(stale)return
      report=data
      if(!data.editable)singleUser=true
      graph={...data.graph}
    }).catch(e=>{if(!stale)issue=reason(e)})
    return ()=>{stale=true}
  })
  $effect(()=>{
    const view=viewport, name=object.name
    const draft=!direct&&live&&graph?$state.snapshot(graph):null
    if(!report)return
    const material=report.material
    available=view.shader(name,material,draft)
    return ()=>{view.shader(name,material,null)}
  })
  async function save(){
    if(!report||!graph||busy)return
    issue=''
    try{
      await apply({action:'shader',slot,token:report.token,...graph})
    }catch(e){issue=reason(e)}
  }
</script>

{#if object.materials.length>1}
  <select aria-label="Material slot" bind:value={slot} disabled={busy} onchange={()=>{offset=0;mode=undefined;nodeName='';field='';singleUser=false}}>
    {#each object.materials as name,i}
      <option value={i}>{i+1} · {name||'Empty'}</option>
    {/each}
  </select>
{/if}
<div class="sw-line">
  <strong class="z-fill z-clip">{report?.material??'New shader'}</strong>
  <button class="sw-icon" title="Reload shader" disabled={busy} onclick={()=>reload++}><RefreshCw/></button>
</div>
{#if issue}<p role="alert">{issue}</p>{/if}
{#if graph&&report}
  <div class="modes">
    <button class="sw-btn" aria-pressed={direct} disabled={busy} onclick={()=>mode='nodes'}>Material nodes</button>
    <button class="sw-btn" aria-pressed={!direct} disabled={busy} onclick={()=>mode='recipe'}>New recipe</button>
  </div>
  {#if direct}
    <div class="nodes">
      {#if report.users>1||!report.editable}
        <label class="toggle"><input type="checkbox" disabled={!report.editable||busy} bind:checked={singleUser}/>Make an object copy</label>
        {#if !singleUser}<p>Changes affect all {report.users} material users.</p>{/if}
      {/if}
      <div class="sw-line">
        <small class="z-fill">{report.nodes} nodes</small>
        {#if offset||report.nextOffset!==null}
          <button class="sw-btn" disabled={!offset||busy} onclick={()=>offset=Math.max(0,offset-10)}>Previous</button>
          <button class="sw-btn" disabled={report.nextOffset===null||busy} onclick={()=>offset=report?.nextOffset??0}>Next</button>
        {/if}
      </div>
      {#if node}
        <select aria-label="Material node" disabled={busy} value={node.node} onchange={e=>{nodeName=e.currentTarget.value;field=''}}>
          {#each page as item}<option value={item.node}>{item.node}</option>{/each}
        </select>
        <small>{node.type}</small>
        {#each incoming as link}
          <small>{link.from.join(' · ')} → {link.to[1]}</small>
        {/each}
        {#if selected}
          <select aria-label="Socket or property" disabled={busy} value={selected.id} onchange={e=>field=e.currentTarget.value}>
            {#each options as option}<option value={option.id}>{option.label}</option>{/each}
          </select>
          {#if selected.writable&&!selected.linked}
            {#if typeof selected.value==='boolean'}
              <select aria-label="Boolean value" disabled={busy} bind:value={draft}>
                <option value="true">On</option><option value="false">Off</option>
              </select>
            {:else}
              <input aria-label="Node value" disabled={busy} bind:value={draft}/>
              {#if Array.isArray(selected.value)}<small>Comma-separated values in Blender order</small>{/if}
            {/if}
            <button class="sw-primary" disabled={busy} onclick={update}>Set value</button>
          {/if}
          {#if 'input' in selected.operation}
            {#if selected.linked}
              <button class="sw-btn" disabled={busy} onclick={()=>change({op:'unlink',node:node.node,...selected.operation})}>
                <Unlink/>Disconnect input
              </button>
            {/if}
            {#if outputs.length}
              <select aria-label="Output to connect" bind:value={from} disabled={busy}>
                <option value="">Choose an output on this page</option>
                {#each outputs as output}<option value={output.value}>{output.label}</option>{/each}
              </select>
              <button class="sw-btn" disabled={busy||!from} onclick={()=>change({op:'link',from:JSON.parse(from),to:[node.node,selected.operation.input]})}>
                <Link2/>{selected.linked?'Replace connection':'Connect input'}
              </button>
            {/if}
          {/if}
        {/if}
        {#if remove}
          <p>Remove {node.node} and its connections?</p>
          <div class="sw-line">
            <button class="sw-btn" disabled={busy} onclick={()=>remove=false}>Cancel</button>
            <button class="sw-btn" disabled={busy} onclick={()=>change({op:'delete',node:node.node})}>Confirm removal</button>
          </div>
        {:else}
          <button class="sw-btn" disabled={busy} onclick={()=>remove=true}>Remove node</button>
        {/if}
      {/if}
      <h4>Add a node</h4>
      <select aria-label="New node type" bind:value={newType} disabled={busy}>
        {#each report.nodeTypes as type}<option value={type}>{type.replace(/^ShaderNode/,'')}</option>{/each}
      </select>
      <button class="sw-primary" disabled={busy} onclick={()=>change({op:'add',type:newType,
        location:node?[node.location[0]-240,node.location[1]]:[0,0]})}>Add node</button>
    </div>
  {:else}
  <label class="toggle"><input type="checkbox" bind:checked={live}/> Live preview</label>
  {#if !available}<p>No matching visible surface for this slot.</p>{/if}
  <section>
    <h4>Texture</h4>
    <select aria-label="Texture node" bind:value={graph.source}>
      <option value="checker">Checker texture</option>
      <option value="gradient">Linear gradient</option>
      <option value="noise">Noise texture</option>
    </select>
    <label>Scale <input type="range" min=".1" max="80" step=".1" bind:value={graph.scale}/>{graph.scale.toFixed(1)}</label>
  </section>
  <section>
    <h4>Color ramp</h4>
    <div class="colors">
      <input type="color" aria-label="First color" bind:value={graph.a}/>
      <div style:background={'linear-gradient(90deg,'+graph.a+' '+Math.max(0,graph.split*100-25)+'%,'+graph.b+' '+Math.min(100,graph.split*100+25)+'%)'}></div>
      <input type="color" aria-label="Second color" bind:value={graph.b}/>
    </div>
    <label>Split <input type="range" min=".02" max=".98" step=".01" bind:value={graph.split}/>{graph.split.toFixed(2)}</label>
  </section>
  <section>
    <h4>Principled BSDF</h4>
    {#each links as link}
      <button class="port" aria-pressed={graph[link.key]} title={'Toggle '+link.socket+' connection'}
        onclick={()=>{if(graph)graph[link.key]=!graph[link.key]}}>
        {link.source}<i></i>{#if graph[link.key]}<Link2/>{:else}<Unlink/>{/if}<i></i>{link.socket}
      </button>
    {/each}
    {#if graph.linkNormal}
      <label>Strength <input type="range" min="0" max="1" step=".01" bind:value={graph.bump}/>{graph.bump.toFixed(2)}</label>
    {/if}
    {#if !graph.linkRoughness}
      <label>Roughness <input type="range" min="0" max="1" step=".01" bind:value={graph.roughness}/>{graph.roughness.toFixed(2)}</label>
    {/if}
    <label>Metallic <input type="range" min="0" max="1" step=".01" bind:value={graph.metallic}/>{graph.metallic.toFixed(2)}</label>
  </section>
  <p>Preview approximates procedural textures and bump. Apply to assign a new material to this object{report.material?' in place of '+report.material:''}.</p>
  <button class="sw-primary" disabled={busy} onclick={save}>Apply shader</button>
  {/if}
{:else if !issue}
  <p>Reading material…</p>
{/if}

<style>
  .modes{display:flex;gap:5px;margin-block:8px}
  .modes button{flex:1;font-size:12px}
  .modes button[aria-pressed=true]{background:var(--sw-accent);color:var(--sw-blue)}
  .nodes{display:grid;grid-template-columns:minmax(0,1fr);gap:8px}
  .nodes input:not([type=checkbox]){border:1px solid var(--sw-line);border-radius:6px;background:#12151b;color:inherit;font:12px var(--mono);padding:6px}
  .nodes small{color:var(--sw-muted);font-size:11px;overflow-wrap:anywhere}
  .nodes p{margin:0}
  .nodes h4{border-top:1px solid var(--sw-line);padding-top:10px}
  section{border:1px solid var(--sw-line);border-radius:9px;padding:9px 10px;display:grid;gap:7px;background:#21252d;position:relative;margin-top:15px}
  section+section:before{content:'';position:absolute;top:-16px;height:15px;left:20px;border-left:2px solid #9ddac9}
  h4{margin:0;font-size:12px;font-weight:600;color:#9ddac9}
  label,.colors{display:flex;gap:8px;align-items:center;font-size:12px;font-variant-numeric:tabular-nums}
  .toggle{margin:8px 0}
  select{width:100%;padding:5px;border:1px solid var(--sw-line);border-radius:6px;background:var(--sw-panel);color:inherit}
  .colors div{flex:1;height:16px;border-radius:4px}
  input[type=color]{width:32px;height:26px;background:transparent;border:0;cursor:pointer}
  input[type=range]{flex:1;min-width:0;accent-color:var(--sw-blue)}
  button.port{font-size:11px;gap:5px;padding:3px 0;color:var(--sw-muted)}
  button.port[aria-pressed=true]{color:var(--sw-blue)}
  i{flex:1;border-top:1px dashed currentColor}
  [aria-pressed=true] i{border-top-style:solid}
  p{font-size:12px;line-height:1.45}
  [role=alert]{color:#ffb59c}
  .sw-primary{width:100%}
</style>
