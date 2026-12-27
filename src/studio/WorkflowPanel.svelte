<script lang="ts">
  import { X, ArrowUpRight, Play, Pause } from 'lucide-svelte'
  import Picker from '../Picker.svelte'
  import Recipes from './Recipes.svelte'
  import { permissionLabel } from '../permissions'
  import type { Scene, Collab } from './scene'
  import type { Workflow } from './workflow.svelte'

  let {scene,access,workflow,actor,openTask,memory,pending}:{
    scene:Scene;access:Collab;workflow:Workflow;actor:(id:string)=>string
    openTask?:(id:string)=>Promise<void>;memory:string;pending:boolean
  }=$props()
  const steps=$derived(workflow.steps)
  const available=$derived(access.guests.filter(id=>!steps.some(s=>s.task===id)))
  const failed=$derived(steps.some(s=>s.stage==='failed'))
  const labels={planned:'Pending',starting:'Starting',running:'Running',collecting:'Reading handoff',review:'Review',done:'Complete',failed:'Stopped'}
</script>

<section class="workflow" aria-label="Specialist workflow">
  <div class="sw-line">
    <strong class="z-fill">Workflow</strong>
    {#if steps.length}<small>{steps.filter(s=>s.stage==='done').length} / {steps.length} complete</small>{/if}
  </div>
  {#if !workflow.started}
    {#key scene.ticket}
      <Recipes {scene} {access} {workflow} {actor} {pending}/>
    {/key}
    <p>Independent steps run in parallel. Each step sends its report to the specialists that depend on it. Task drafts stay separate.</p>
  {/if}
  {#each steps as step,i (step.task)}
    {const thread=$derived(workflow.thread(step.task))}
    {const reviewer=$derived(access.assignments?.find(a=>a.task===step.task)?.role==='Reviewer')}
    <div class="step">
      <div class="sw-line">
        <b class="z-fill z-clip">{i+1}. {actor(step.task)}</b>
        {#if openTask}<button class="sw-icon" title={'Open '+actor(step.task)} onclick={()=>openTask?.(step.task)}><ArrowUpRight/></button>{/if}
        {#if !workflow.started}<button class="sw-icon" title="Remove step" onclick={()=>workflow.remove(step.task)}><X/></button>{/if}
      </div>
      <small>{access.guests.includes(step.task)&&thread?(thread.plan?'Plan · ':'')+permissionLabel(thread):'Sharing required'}
        {#if workflow.started} · {step.stage==='running'&&thread?.status==='waiting'?'Needs input':labels[step.stage]}{/if}
      </small>
      {#if !workflow.started}
        <textarea aria-label={'Brief for '+actor(step.task)} placeholder="Give this specialist a brief…" rows="2" maxlength="4000" bind:value={step.brief}></textarea>
        {#if i}
          <small>Wait for handoff from</small>
          {#each steps.slice(0,i) as earlier (earlier.task)}
            <label><input type="checkbox" value={earlier.task} checked={step.after.includes(earlier.task)}
              onchange={e=>step.after=e.currentTarget.checked?[...step.after,earlier.task]:step.after.filter(t=>t!==earlier.task)}/>
              <span class="z-clip">{actor(earlier.task)}</span>
            </label>
          {/each}
        {/if}
        <label><input type="checkbox" checked={reviewer||step.hold} disabled={reviewer}
          onchange={e=>step.hold=e.currentTarget.checked}/>Approve report before handoff</label>
      {:else}
        <details open={step.stage==='review'}>
          <summary>{step.summary?'Handoff':'Brief'}</summary>
          <p>{step.summary??step.brief}</p>
        </details>
        {#if step.stage==='review'}
          <button class="sw-btn" onclick={()=>workflow.approve(step)}>Approve report</button>
        {/if}
        {#if step.issue}<p role="alert">{step.issue}</p>{/if}
      {/if}
    </div>
  {/each}
  {#if !workflow.started&&available.length&&steps.length<8}
    <Picker label="Add workflow step" options={available.map(id=>({value:id,label:actor(id)}))} disabled={pending}
      onchange={id=>workflow.add(id,'Inspect the assigned objects and report any issues.')}>Add linked specialist</Picker>
  {/if}
  {#if steps.length}
    {#if failed}
      <p>Dispatch stopped. Check the affected task before creating another workflow.</p>
    {:else if !workflow.started||workflow.paused&&!workflow.finished}
      <p>Uses each task’s permissions{memory?' and the project reference':''}. Runs continue when you leave Studio.</p>
      <button class="sw-btn" disabled={pending} onclick={()=>workflow.start(scene,memory)}>
        <Play/>{workflow.started?'Resume workflow':'Start workflow'}
      </button>
    {:else if !workflow.finished}
      <button class="sw-btn" onclick={()=>workflow.paused=true}><Pause/>Pause dispatch</button>
    {/if}
    {#if workflow.busy}<p>Open a running task to steer or stop it. Pausing holds future steps.</p>{/if}
    {#if !workflow.busy&&(workflow.finished||failed||workflow.paused)}
      <button class="sw-btn" onclick={()=>workflow.clear()}>Clear workflow</button>
    {/if}
    {#if workflow.issue}<p role="alert">{workflow.issue}</p>{/if}
  {/if}
</section>

<style>
  .workflow{display:grid;grid-template-columns:minmax(0,1fr);gap:7px;margin-top:4px;border-top:1px solid var(--sw-line);padding-top:12px}
  .step{display:grid;gap:5px;grid-template-columns:minmax(0,1fr);border:1px solid var(--sw-line);border-radius:8px;padding:8px}
  small{font-size:11px;color:var(--sw-muted)}
  label{display:flex;align-items:center;gap:5px}
  input{accent-color:var(--sw-blue)}
  summary{cursor:pointer;color:var(--sw-blue)}
  p{line-height:1.5;margin:0;white-space:pre-wrap;overflow-wrap:anywhere}
  [role=alert]{color:#ff9c92}
  textarea{resize:vertical;width:100%;font:inherit;color:inherit;background:#12151b;border:1px solid var(--sw-line);border-radius:6px;padding:7px}
</style>
