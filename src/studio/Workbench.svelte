<script lang="ts">
  import { Box, Bone, Layers as Stack, Blend, X, ScanEye, Video, Orbit } from 'lucide-svelte'
  import { call } from '../bridge'
  import type { Scene,Item,CreationTool } from './scene'
  import type { viewport as createViewport } from './viewport.mjs'
  import Modeling from './Modeling.svelte'
  import Layers from './Layers.svelte'
  import Rigging from './Rigging.svelte'
  import Shader from './Shader.svelte'
  import Evaluation from './Evaluation.svelte'
  import Capture from './Capture.svelte'
  import Physics from './Physics.svelte'

  type Tool=CreationTool|'physics'
  type Params=Record<string,unknown>
  let {scene,object,threadId,viewport,frame,busy,hit,commit,close}:{
    scene:Scene;object:Item;threadId:string;viewport:ReturnType<typeof createViewport>
    frame:number;busy:boolean;hit?:{name:string;point:number[]}
    commit:(tool:Tool,params:Params)=>Promise<void>;close:()=>void
  }=$props()
  const tabs=[
    {key:'modeling',title:'Mesh',icon:Box,mesh:true},
    {key:'rigging',title:'Rig',icon:Bone,mesh:false},
    {key:'layers',title:'Motion',icon:Stack,mesh:false},
    {key:'shader',title:'Shader',icon:Blend,mesh:true},
    {key:'physics',title:'Physics',icon:Orbit,mesh:true},
    {key:'capture',title:'Capture',icon:Video,mesh:false},
    {key:'evaluation',title:'Evaluate',icon:ScanEye,mesh:true},
  ] as const
  let tool=$state<Tool>('modeling')
  $effect(()=>{
    if(object.type!=='MESH'&&tabs.some(t=>t.key===tool&&t.mesh))tool='rigging'
  })
  function inspect(params:Params){
    const {session,ticket,file,scene:name}=scene
    return call<any>('studio','study',{
      threadId,session,ticket,file,scene:name,tool,params,name:object.name,uid:object.uid
    })
  }
  function apply(params:Params){
    if(busy)throw Error('Wait for Studio to finish in Object Mode.')
    return commit(tool,params)
  }
</script>

<aside class="sw-creation" aria-label="Creation tools">
  <div class="sw-line">
    <strong class="z-fill z-clip">{object.name}</strong>
    <button class="sw-icon" title="Close creation tools" onclick={close}><X/></button>
  </div>
  <div class="tabs">
    {#each tabs as tab}
      <button aria-pressed={tool===tab.key} disabled={busy||tab.mesh&&object.type!=='MESH'}
        onclick={()=>tool=tab.key}><tab.icon/>{tab.title}</button>
    {/each}
  </div>
  <div class="body">
    {#if scene.mode!=='OBJECT'}
      <p>Switch to Object Mode in Blender.</p>
    {:else if tool==='modeling'&&object.type==='MESH'}
      <Modeling {viewport} {scene} {object} {busy} {hit} {inspect} {apply}/>
    {:else if tool==='rigging'}
      <Rigging {scene} {object} {busy} {inspect} {apply}/>
    {:else if tool==='layers'}
      <Layers {scene} {object} {busy} {viewport} {frame} {inspect} {apply}/>
    {:else if tool==='physics'&&object.type==='MESH'}
      <Physics {scene} {object} {busy} {inspect} {apply}/>
    {:else if tool==='capture'}
      <Capture {scene} {object} {threadId} {busy} {inspect} {apply}/>
    {:else if tool==='evaluation'&&object.type==='MESH'}
      <Evaluation {scene} {object} {busy} {inspect} {apply}/>
    {:else if tool==='shader'}
      <Shader {scene} {object} {busy} {viewport} {inspect} {apply}/>
    {/if}
  </div>
  <small>Studio saves a recovery copy before applying edits.</small>
</aside>

<style>
  aside{width:304px;display:flex;flex-direction:column;min-height:0;background:var(--sw-panel);border-left:1px solid var(--sw-line)}
  .sw-line{padding:6px 8px 4px 14px}
  .tabs{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:3px;padding:0 10px 10px;border-bottom:1px solid var(--sw-line)}
  .tabs button{font-size:11px;flex-direction:column;gap:4px;padding:7px 4px;height:auto}
  .tabs button[aria-pressed=true]{color:var(--sw-blue);background:var(--sw-accent)}
  .body{overflow:auto;overscroll-behavior:contain;padding:13px;min-height:0;flex:1;scrollbar-width:thin}
  small{padding:8px 13px;border-top:1px solid var(--sw-line);font-size:11px;line-height:1.45}
</style>
