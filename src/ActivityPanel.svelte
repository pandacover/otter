<script lang="ts">
  import { ArrowUpRight, FileDiff, GitFork, LoaderCircle, Minimize2, Search } from 'lucide-svelte'
  import { call } from './bridge'
  import Usage from './Usage.svelte'
  import LinkedTask from './LinkedTask.svelte'
  import { reason, isBusy, threadLabel, type Thread, type Snapshot } from './session'

  let {thread,data,open,notify,refresh,compose,showChanges}: {
    thread:Thread
    data:Snapshot
    open:(id:string)=>void
    notify:(message:string)=>void
    refresh:()=>Promise<void>
    compose:(text:string)=>void
    showChanges:()=>void
    inspect?:(id:string)=>void
  } = $props()
  type Skill = {name:string;description:string;path:string;enabled:boolean}
  const parent = $derived(data.threads.find(t=>t.id===thread.parentId))
  const children = $derived(data.threads.filter(t=>t.parentId===thread.id && !t.archived))
  let pending = $state('')
  let error = $state('')
  let skills = $state.raw<Skill[]>()
  let search = $state('')
  const locked = $derived(!data.connected || !thread.nativeId || isBusy(thread.status) || thread.status==='needsReview' || thread.archived || !!pending)
  const matches = $derived(skills?.filter(s=>(s.name+' '+s.description).toLowerCase().includes(search.trim().toLowerCase())))
  let generation = 0
  const currentThread = $derived(thread.id)
  $effect(()=>{
    if(currentThread) {skills=undefined;pending=search=error=''}
    return ()=>{generation++}
  })
  async function execute(op:'fork'|'compact'|'skills') {
    if (pending) return
    const current = generation
    const threadId = thread.id
    pending=op
    error=''
    try {
      if (op==='fork') {
        const next=await call<Thread>('session','fork',{threadId,readOnly:thread.readOnly})
        await refresh()
        if (generation===current) open(next.id)
      } else if (op==='compact') {
        await call('session','compact',{threadId})
        if (generation===current) notify('Requested context compaction.')
        await refresh()
      } else {
        const result=await call<Skill[]>('session','skills',{threadId})
        if (generation===current) skills=result
      }
    } catch(e) {
      if (generation===current) error=reason(e)
    } finally {
      if (generation===current) pending=''
    }
  }
</script>
<div class="activity">
  <section>
    <button class="z-row" onclick={showChanges}><FileDiff size={16}/>Changes</button>
    <button class="z-row" disabled={locked} onclick={()=>execute('fork')}><GitFork size={16}/>Fork thread</button>
  </section>
  {#if parent || children.length}
    <section>
      <h3>Lineage</h3>
      {#if parent}
        <button class="z-row" onclick={()=>parent && open(parent.id)}>
          <GitFork size={16}/><span class="z-clip z-fill">{threadLabel(parent)}</span><small>Parent</small><ArrowUpRight size={14}/>
        </button>
      {/if}
      {#each children as child (child.id)}<LinkedTask {child} {open}/>{/each}
    </section>
  {/if}
  <section>
    <Usage usage={thread.usage} limits={data.rateLimits}/>
    <button class="z-row" disabled={locked} onclick={()=>execute('compact')}><Minimize2 size={16}/>Compact context</button>
    <button class="z-row" disabled={!data.connected || !!pending} aria-expanded={skills!=null}
      onclick={()=>{if(skills) skills=undefined;else void execute('skills')}}><Search size={16}/>Skills</button>
    {#if matches}
      <input class="z-field" aria-label="Search skills" placeholder="Search skills..." bind:value={search}/>
      {#each matches as skill}
        <button class="z-row" disabled={!skill.enabled} title={skill.path} onclick={()=>compose('$'+skill.name+' ')}>
          <span>{skill.name}<small>{skill.description}</small></span>
        </button>
      {:else}<p>No matching skills.</p>{/each}
    {/if}
    {#if error}<p role="alert" class="z-danger">{error}</p>
    {:else if pending}<p role="status"><LoaderCircle size={14}/> Loading…</p>{/if}
  </section>
</div>
<style>
  .activity {height:100%;overflow:auto;font-size:.875rem}
  section {padding:.5rem}
  section+section {border-top:1px solid var(--line)}
  .z-row {min-height:2rem;gap:.625rem;padding:.375rem .5rem;font-size:inherit;font-weight:500;border-radius:.5rem}
  .z-row :global(svg),small,h3 {color:var(--muted)}
  h3,small,p {font-size:.75rem;font-weight:400;overflow-wrap:anywhere}
  h3,p {margin:.5rem}
  small {display:block}
  input {width:100%;margin:.375rem 0}
</style>
