<script lang="ts">
  import { Shield, ShieldCheck, Undo2, X, UserPlus, ArrowUpRight } from 'lucide-svelte'
  import { getContext } from 'svelte'
  import Picker from '../Picker.svelte'
  import WorkflowPanel from './WorkflowPanel.svelte'
  import { Workflow } from './workflow.svelte'
  import { reason } from '../session'
  import type { Scene, Task, Collab, Edit } from './scene'

  let { scene, access, tasks, actor, close, update, undo, pending, createTask, openTask, memory='' }:{
    memory?:string
    createTask?:(title:string,brief:string,reviewer?:boolean)=>Promise<string>;openTask?:(id:string)=>Promise<void>
    scene:Scene;access:Collab;tasks:Task[];actor:(id:string)=>string
    close:()=>void;update:(changes:Partial<Collab>)=>void;undo:(id:string)=>void;pending:boolean
  }=$props()
  const guests=$derived(access.guests)
  const workflow=getContext<Workflow|undefined>(Workflow)
  $effect(()=>workflow?.bind(scene))
  const candidates=$derived(tasks.filter(t=>!guests.includes(t.id)).map(t=>({value:t.id,label:t.title})))
  const locked=$derived(access.protected.includes(scene.uid))
  const assignments=$derived(access.assignments??[])
  const roles=['Modeler','Animator','Rigger','Material artist','Reviewer','Director']
  const roster=$derived([...(scene.owner?[scene.owner]:[]),...guests])
  let creating=$state(false), brief=$state(''), role=$state(roles[0]), issue=$state('')
  const assigned=$derived(assignments.find(a=>a.objects.includes(scene.uid)))
  function assign(task:string){
    const next=assignments.map(a=>({...a,objects:a.objects.filter(id=>id!==scene.uid)}))
    if(task){
      const entry=next.find(a=>a.task===task)
      if(entry)entry.objects.push(scene.uid)
      else next.push({task,role:'Contributor',objects:[scene.uid]})
    }
    update({assignments:next})
  }
  function setRole(task:string,role:string){
    const others=assignments.filter(a=>a.task!==task)
    const objects=assignments.find(a=>a.task===task)?.objects??[]
    update({assignments:[...others,{task,role,objects}]})
  }
  async function create(schedule=false){
    if(!createTask||!brief.trim()||creating||pending)return
    const {uid,active,ticket}=scene
    const reviewer=role==='Reviewer'
    const reserve=!!uid&&!assigned&&!locked&&!reviewer
    const epoch=access.epoch
    const text=['Studio role · '+role,brief.trim(),
      reserve?'Work on '+JSON.stringify(active)+'.':'',
      'Inspect the linked scene and check your assignments before editing. Verify your results in Studio.',
      memory&&'Project reference\n'+memory].filter(Boolean).join('\n')
    creating=true
    issue=''
    try{
      const task=await createTask(role+' · '+(reserve?active:'Studio').slice(0,64),schedule?'':text,reviewer)
      if(epoch!==access.epoch||scene.ticket!==ticket||pending){
        issue='Task created. Sharing changed during setup. Add the task below.'
        return
      }
      if(schedule)workflow?.add(task,brief)
      brief=''
      update({guests:[...guests,task],assignments:[...assignments,{task,role,objects:reserve?[uid]:[]}]})
    }catch(e){issue=reason(e)}
    finally{creating=false}
  }
  function describe(edit:Edit){
    if(edit.kind==='keys')return (edit.bone?edit.bone+' · ':'')+edit.channel+' · '+edit.points.length+' keys'
    if(edit.kind==='moveKey')return edit.channel+' · '+edit.frame+' → '+edit.to
    if(edit.kind==='modifier')return edit.value
    const channel='channel' in edit ? edit.channel+' · frame '+edit.frame : edit.kind
    return ('bone' in edit&&edit.bone ? edit.bone+' · ' : '')+
      (edit.kind==='unkey'?'Removed key · ':edit.kind==='key'?'Key · ':'')+channel
  }
</script>

<section aria-label="Collaboration" class="team">
  <div class="sw-line"><strong class="z-fill">Collaboration</strong>
    <button class="sw-icon" title="Close collaboration" onclick={close}><X/></button>
  </div>
  <div class="sw-line">
    <button class="sw-btn z-fill" aria-pressed={!access.live} disabled={pending||!access.live} onclick={()=>update({live:false})}>Review first</button>
    <button class="sw-btn z-fill" aria-pressed={access.live} disabled={pending||access.live} onclick={()=>update({live:true})}>Live edits</button>
  </div>
  <p>{access.live?'Agents can edit within their assignments and on unassigned objects. Pause to require review.':'Agents can inspect and propose edits. Enabling live edits saves a recovery checkpoint first.'}</p>
  {#if scene.headless}<p>Live agent edits trigger a local recovery copy after about a minute.</p>{/if}
  {#if scene.uid}
    <button class="sw-btn" disabled={pending} aria-pressed={locked}
      onclick={()=>update({protected:locked?access.protected.filter(id=>id!==scene.uid):[...access.protected,scene.uid]})}>
      {#if locked}<ShieldCheck/>{:else}<Shield/>{/if}
      <span class="z-clip">{locked?'Unprotect':'Protect'} {scene.active}</span>
    </button>
    <Picker label="Object owner" disabled={pending||creating} value={assigned?.task??''}
      options={[{value:'',label:'All specialists'},...roster.map(id=>({value:id,label:actor(id)}))]} onchange={assign}/>
    <p>{locked?'Protection overrides assignments.':assigned?'Only this task can edit the selected object live.':'Any linked writable task can edit this object when live.'}</p>
  {/if}
  {#if access.protected.length}
    <details>
      <summary>Protected objects · {access.protected.length}</summary>
      {#each access.protected as uid}
        <div class="sw-line"><span class="z-fill z-clip">{scene.objects.find(o=>o.uid===uid)?.name??'Unavailable object'}</span>
          <button class="sw-icon" title="Remove protection" disabled={pending} onclick={()=>update({protected:access.protected.filter(id=>id!==uid)})}><X/></button>
        </div>
      {/each}
    </details>
  {/if}
  <h4>Specialists · {roster.length}</h4>
  {#each roster as id (id)}
    {const entry=$derived(assignments.find(a=>a.task===id))}
    <details>
      <summary>{actor(id)} · {entry?.role??'Contributor'} ({entry?.objects.length??0})</summary>
      <Picker label="Specialist role" value={entry?.role??'Contributor'} disabled={pending||creating}
        options={['Contributor',...roles].map(label=>({value:label,label}))} onchange={role=>setRole(id,role)}/>
      {#each entry?.objects??[] as uid}
        <div class="sw-line"><span class="z-fill z-clip">{scene.objects.find(o=>o.uid===uid)?.name??'Missing object'}</span>
          <button class="sw-icon" title="Release object" disabled={pending||creating} onclick={()=>
            update({assignments:assignments.map(a=>({...a,objects:a.objects.filter(n=>n!==uid)}))})}><X/></button>
        </div>
      {/each}
      {#if id!==scene.owner}
        <div class="sw-line">
          {#if openTask}<button class="sw-btn" onclick={()=>openTask?.(id)}>Open task<ArrowUpRight/></button>{/if}
          <button class="sw-btn" disabled={pending||creating} onclick={()=>update({
            guests:guests.filter(t=>t!==id),assignments:assignments.filter(a=>a.task!==id)
          })}>Stop sharing</button>
        </div>
      {/if}
    </details>
  {/each}
  {#if createTask&&guests.length<8}
    <details>
      <summary>New specialist</summary>
      <Picker label="New role" value={role} options={roles.map(label=>({value:label,label}))} disabled={creating} onchange={v=>role=v}/>
      <textarea placeholder="Describe their part of the scene…" aria-label="Specialist brief" rows="3" bind:value={brief} maxlength="4000" disabled={creating}></textarea>
      <p>{role==='Reviewer'?'Creates a read-only reviewer. ':scene.uid&&!locked&&!assigned?'Assigns '+scene.active+'. ':''}Create a draft or plan a workflow step.</p>
      <button class="sw-btn" disabled={creating||pending||!brief.trim()} onclick={()=>create()}><UserPlus/>Create and share</button>
      {#if workflow&&!workflow.started}
        <button class="sw-btn" disabled={creating||pending||!brief.trim()||workflow.steps.length>=8} onclick={()=>create(true)}>Create for workflow</button>
      {/if}
      {#if issue}<p role="alert">{issue}</p>{/if}
    </details>
  {/if}
  {#if candidates.length&&guests.length<8}
    <Picker label="Share scene with task" options={candidates} searchable disabled={pending}
      onchange={id=>update({guests:[...guests,id]})}>
      <UserPlus/>Share scene with task
    </Picker>
  {:else if !guests.length}
    <p>Open another task to share this scene with its agent.</p>
  {/if}
  {#if workflow&&(guests.length||workflow.steps.length)}
    <WorkflowPanel {scene} {access} {workflow} {actor} {openTask} {memory} pending={pending||creating}/>
  {/if}
  <h4>Session history</h4>
  {#each scene.history??[] as change (change.id)}
    <div class={['sw-line change',{undone:change.undone}]}>
      <div class="z-fill">
        <div class="z-clip">{change.name} · {describe(change.edit)}</div>
        <small class="z-clip">{actor(change.actor)}{change.undone?' · Undone':''}</small>
      </div>
      {#if !change.undone}
        <button class="sw-icon" title={'Undo '+change.name+' '+describe(change.edit)} disabled={pending} onclick={()=>undo(change.id)}><Undo2/></button>
      {/if}
    </div>
  {:else}
    <p>Edits made through Studio will appear here.</p>
  {/each}
</section>

<style>
  .team{position:absolute;inset:9px 9px auto auto;width:min(300px,100% - 18px);max-height:calc(100% - 18px);overflow:auto;overscroll-behavior:contain;
    padding:10px 14px 14px;background:#171a21f7;backdrop-filter:blur(14px);box-shadow:0 8px 25px #080a1133;border-radius:12px;border:1px solid var(--sw-line);
    display:grid;grid-template-columns:minmax(0,1fr);gap:7px;font-size:12px}
  .team strong{font-size:14px}
  .team h4{margin:3px 0 0;padding-top:12px;border-top:1px solid var(--sw-line);font-size:13px;font-weight:550}
  .team p{margin:0;line-height:1.55}
  .team button[aria-pressed=true]{color:var(--sw-blue);background:var(--sw-accent);opacity:1}
  .team :global(button.field){background:#242933;color:#e1eafb;border-color:var(--sw-line);box-shadow:none}
  .team summary{cursor:pointer;color:var(--sw-muted);overflow-wrap:anywhere}
  .team textarea{resize:vertical;font:inherit;width:100%;padding:8px;border:1px solid var(--sw-line);border-radius:6px;background:#12151b;color:inherit}
  .team details[open]>*+*{margin-top:6px}
  .team .change{line-height:1.5}
  .change small{display:block;font-size:11px}
  .undone{opacity:.65}
</style>
