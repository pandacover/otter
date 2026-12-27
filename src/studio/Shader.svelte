<script lang="ts">
  import { untrack } from 'svelte'
  import { RefreshCw, Link2, Unlink } from 'lucide-svelte'
  import type { Item, Scene, ShaderGraph } from './scene'
  import type { viewport as createViewport } from './viewport.mjs'
  import { reason } from '../session'

  type Report={token:string;material:string|null;managed:boolean;graph:ShaderGraph;nodes:number}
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
  let slot=$state(0)
  const source=$derived(JSON.stringify([scene.snapshot,object.uid,object.stamp,slot,reload]))
  $effect(()=>{
    source
    let stale=false
    issue='';graph=undefined;report=undefined
    untrack(()=>inspect({slot})).then(data=>{
      if(stale)return
      report=data
      graph={...data.graph}
    }).catch(e=>{if(!stale)issue=reason(e)})
    return ()=>{stale=true}
  })
  $effect(()=>{
    const view=viewport, name=object.name
    const draft=live&&graph?$state.snapshot(graph):null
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
  <select aria-label="Material slot" bind:value={slot} disabled={busy}>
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
{:else if !issue}
  <p>Reading material…</p>
{/if}

<style>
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
