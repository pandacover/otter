<script lang="ts">
  import { onMount } from 'svelte'
  import Picker from '../Picker.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene,Collab } from './scene'
  import type { Workflow } from './workflow.svelte'
  import { bindRecipe,presets,recipe,roleOf,type Library,type Recipe } from './recipes'

  let {scene,access,workflow,actor,pending}:{
    scene:Scene;access:Collab;workflow:Workflow;actor:(id:string)=>string;pending:boolean
  }=$props()
  let library=$state.raw<Library>(), issue=$state(''), saving=$state(false)
  let selected=$state(''), name=$state(''), goal=$state(''), confirmDelete=$state(false)
  let picks=$state<string[]>([])
  const choices=$derived([...presets,...(library?.items??[])])
  const item=$derived(choices.find(t=>t.name===selected))
  const custom=$derived(library?.items.some(t=>t.name===selected))
  const candidates=(role:string)=>access.guests.filter(id=>roleOf(access,id)===role)
  function identity(){
    const {owner,session,ticket,scene:title,file}=scene
    return {threadId:owner,session,ticket,scene:title,file}
  }
  onMount(()=>{
    if(scene.owner)call<Library>('studio','templates',identity()).then(doc=>library=doc).catch(e=>issue=reason(e))
  })
  function choose(value:string){
    selected=value
    picks=[]
    confirmDelete=false
    goal=''
    issue=''
  }
  async function save(items:Recipe[],next:string){
    if(!library||saving)return
    saving=true
    try{
      library=await call<Library>('studio','saveTemplates',{...identity(),revision:library.revision,items})
      name=''
      choose(next)
    }catch(e){issue=reason(e)}
    finally{saving=false}
  }
  function store(){
    if(!library||!name.trim())return
    if(workflow.steps.some(s=>!access.guests.includes(s.task))){
      issue='Relink missing specialists before saving.'
      return
    }
    if(choices.some(t=>t.name.toLowerCase()===name.trim().toLowerCase())){
      issue='Choose a new template name.'
      return
    }
    const next=recipe(name,workflow.steps,access)
    void save([...library.items,next],next.name)
  }
  function load(){
    if(!item||workflow.started||workflow.steps.length)return
    try{
      workflow.steps=bindRecipe(item,picks,access,scene,goal)
      workflow.issue=issue=''
      confirmDelete=false
    }catch(e){issue=reason(e)}
  }
</script>

<details>
  <summary>Workflow templates</summary>
  <div class="recipes">
    {#if workflow.steps.length}
      <small>Save roles, briefs, prerequisites and approvals. Use {'{object}, {frame}, {scene}, {file} or {goal}'} for values that change between runs.</small>
      <input aria-label="Template name" maxlength="80" placeholder="Template name" bind:value={name}/>
      <button class="sw-btn" disabled={pending||!library||saving||!name.trim()} onclick={store}>Save template</button>
      {#if custom}<small>Project template · {selected}</small>{/if}
      <button class="sw-btn" disabled={pending||saving} onclick={()=>workflow.clear()}>Clear draft</button>
    {:else}
      <Picker label="Workflow template" options={choices.map(t=>({label:t.name,value:t.name}))}
        value={selected} disabled={saving} onchange={choose} placeholder="Choose a template"/>
      {#if item}
        {#if item.steps.some(step=>step.brief.includes('{goal}'))}
          <input aria-label="Workflow goal" placeholder={item===presets[0]?'Target mesh name':'Goal or asset'} maxlength="500" bind:value={goal}/>
        {/if}
        {#each item.steps as step,i}
          <div>
            <strong>{i+1}. {step.role}</strong>
            <small>{step.brief}</small>
            {#if candidates(step.role).length}
              <Picker label={'Task for step '+(i+1)} value={picks[i]}
                options={candidates(step.role).map(id=>({value:id,label:actor(id),disabled:id!==picks[i]&&picks.includes(id)}))}
                onchange={id=>picks[i]=id} placeholder="Choose a linked task"/>
            {:else}
              <small>Link a {step.role} task above.</small>
            {/if}
          </div>
        {/each}
        <button class="sw-btn" disabled={pending||saving} onclick={load}>Load draft for review</button>
        {#if custom&&library}
          <button class="sw-btn" disabled={saving} onclick={()=>{
            if(confirmDelete&&library)void save(library.items.filter(t=>t.name!==selected),'')
            else confirmDelete=true
          }}>{confirmDelete?'Confirm deletion':'Delete template'}</button>
        {/if}
      {/if}
    {/if}
    {#if issue}<small role="alert">{issue}</small>{/if}
  </div>
</details>

<style>
  .recipes,.recipes div{display:grid;grid-template-columns:minmax(0,1fr);gap:6px}
  .recipes{margin-top:8px;gap:10px}
  summary{cursor:pointer;color:var(--sw-blue)}
  small{line-height:1.45;color:var(--sw-muted);overflow-wrap:anywhere}
  input{width:100%;font:inherit;color:inherit;background:#12151b;border:1px solid var(--sw-line);border-radius:6px;padding:7px}
  [role=alert]{color:#ff9c92}
</style>
