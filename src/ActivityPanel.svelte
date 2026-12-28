<script lang="ts">
  import Picker from './Picker.svelte'
  import { permissionLabel } from './permissions'
  import { GitFork, ArrowUpRight, RefreshCw, Plus, GitCompare } from 'lucide-svelte'
  import { call } from './bridge'
  import Usage from './Usage.svelte'
  import LinkedTask from './LinkedTask.svelte'
  import { reason, isBusy, speedOptions, standardTier, type Thread, type Snapshot, type Goal } from './session'
  let {
    thread,
    data,
    open,
    notify,
    refresh,
    compose,
    showChanges,
    inspect,
  }: {
    thread: Thread
    data: Snapshot
    open: (id: string) => void
    notify: (s: string) => void
    refresh: () => Promise<void>
    compose: (s: string) => void
    showChanges: () => void
    inspect: (id: string) => void
  } = $props()
  type Run = { runId: string; status: string; started: number; ended?: number; turnId?: string; error?: string }
  type Side = {side:'A'|'B'; branch:string; path?:string; destination?:string; threadId?:string; started:boolean; error?:string}
  type Pair = {base:string; results:Side[]}
  let comparison = $state<Pair>()
  let original = $state({text:'',modelA:'',modelB:''})
  const slots = $derived(data.concurrency - data.threads.filter(t=>isBusy(t.status)).length)
  type Skill = { name: string; description: string; path: string; enabled: boolean }
  type Flow = 'fork' | 'child' | 'compare' | 'set' | 'clear' | 'compact'
  const parent = $derived(data.threads.find((t) => t.id === thread.parentId))
  const children = $derived(data.threads.filter((t) => t.parentId === thread.id))
  const locked = $derived(isBusy(thread.status) || thread.status === 'needsReview' || thread.archived)
  let pending = $state(''),
    error = $state(''),
    runs = $state<Run[]>([]),
    runFailure = $state(''),
    skills = $state<Skill[]>()
  const ready = $derived(!!(data.connected && data.account) && !locked && !pending)
  let flow = $state<Flow>(),
    text = $state(''),
    readOnly = $state(true),
    budget = $state(20000),
    base = $state('HEAD'),
    modelA = $state(''),
    modelB = $state('')
  const goal = $derived(thread.goal)
  const model = $derived(data.models.find(m => thread.model ? m.model===thread.model : m.isDefault))
  const speed = $derived(speedOptions(model).find(s=>s.value===(thread.serviceTier??standardTier)))
  $effect(() => {
    const { id, status, runId } = thread
    if (!id || (!status && !runId)) return
    let stale = false
    void call<Run[]>('session', 'runs', { threadId: id })
      .then((value) => {
        if (!stale) {
          runs = value
          runFailure = ''
        }
      })
      .catch((e) => {
        if (!stale) runFailure = reason(e)
      })
    return () => {
      stale = true
    }
  })
  function begin(which: Flow) {
    if (which === "compare") comparison = undefined
    flow = which
    text = ''
    error = ''
    readOnly = true
    modelA = thread.model || data.models.find((m) => m.isDefault)?.model || data.models[0]?.model || ''
    modelB = data.models.find((m) => m.model !== modelA)?.model || modelA
  }
  async function execute(which: Flow | 'pause' | 'resume' | 'get' | 'skills', side?:Side['side']) {
    if (pending) return
    pending = which
    error = ''
    const threadId = thread.id
    try {
      let next: string | undefined
      if (which === 'fork' || which === 'child') {
        const t = await call<Thread>('session', which, { threadId, readOnly, title: text.trim() || undefined })
        next = t.id
      } else if (which === 'compare') {
        if (!side) original = {text,modelA,modelB}
        const pair = await call<Pair>('session','compare',{threadId,...original,base:side?comparison?.base:base,side})
        if (side && comparison) {
          comparison.results = comparison.results.map(item=>item.side===side?pair.results[0]:item)
        } else comparison = pair
      } else if (which === 'compact') {
        await call('session', 'compact', { threadId })
        notify('Requested context compaction.')
      } else if (which === 'skills') {
        skills = await call<Skill[]>('session', 'skills', { threadId })
      } else {
        await call<Goal | null>('session', 'goal', {
          threadId,
          op: which,
          ...(which === 'set' ? { objective: text, tokenBudget: budget } : {}),
        })
      }
      flow = undefined
      await refresh()
      if (next) open(next)
    } catch (e) {
      error = reason(e)
    } finally {
      pending = ''
    }
  }
</script>
<div class="activity">
  <section>
    <h3>{thread.title}</h3>
    <div class="z-mute">{thread.cwd}</div>
    <p>{permissionLabel(thread)}{thread.plan?' · Plan':''} · {model?.displayName||thread.model||'Default model'}{thread.effort?' · '+thread.effort:''} · {speed ? speed.label+' speed' : 'Saved speed unavailable'}</p>
    {#if thread.forkTurnId}<p class="z-mute">Inherited context through turn {thread.forkTurnId}</p>{/if}
    <button class="z-btn" onclick={showChanges}><GitCompare size={15}/>Inspect changes</button>
  </section>
  <section>
    <h3>Linked tasks</h3>
    {#if parent}<button class="z-row" onclick={()=>open(parent.id)}>Parent · {parent.title}<ArrowUpRight size={14}/></button>{/if}
    {#each children as child (child.id)}
      <LinkedTask {child} waiting={data.requests.some(r=>r.threadId===child.id)} {open} {inspect}/>
    {/each}
    {#if !data.account}<p class="z-mute">Connect Codex in Settings to use task controls.</p>{/if}
    <div class="z-flex">
      <button class="z-btn" disabled={!ready||!thread.nativeId} title="Continue with a copy of the current Codex context" onclick={()=>begin('fork')}><GitFork size={14}/>Fork</button>
      <button class="z-btn" disabled={!ready} onclick={()=>begin('child')}><Plus size={14}/>Child task</button>
      <button class="z-btn" disabled={!ready||thread.readOnly} onclick={()=>begin('compare')}>Compare</button>
    </div>
    {#if comparison}
      <div aria-live="polite">
        <h4>Comparison · {comparison.base.slice(0,10)}</h4>
        {#each comparison.results as item (item.side)}
          <div class="comparison">
            <strong>Approach {item.side} · {item.started ? 'Started' : item.threadId ? 'Check task' : 'Setup failed'}</strong>
            <div class="z-mute">{item.path || item.destination || item.branch}</div>
            {#if item.error}<p class="z-danger">{item.error}</p>{/if}
            {#if item.threadId}
              <button class="z-btn" onclick={()=>open(item.threadId!)}>Open approach {item.side}</button>
            {:else if !item.path}
              <button class="z-btn" disabled={!ready||slots<1} onclick={()=>execute('compare',item.side)}>Retry {item.side} only</button>
            {:else}
              <button class="z-btn" onclick={showChanges}>Inspect worktrees</button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
    {#if flow==='fork'||flow==='child'}
      <form onsubmit={e=>{e.preventDefault();if(flow)void execute(flow)}}>
        <p>{flow==='fork'?'Copy the current Codex context from “'+thread.title+'”.':'Start with a fresh context.'} Both tasks share the folder. Your original draft stays here.</p>
        <input class="z-field" aria-label="Title" placeholder="Task title" maxlength="256" bind:value={text}/>
        <label class="z-flex"><input type="checkbox" bind:checked={readOnly} disabled={thread.readOnly||thread.permissionLocked}/>Read only</label>
        {#if !readOnly}<p>Uses the parent’s {permissionLabel(thread)} permission.</p>{/if}
        {@render controls('Create task',!ready)}
      </form>
    {:else if flow==='compare'}
      <form onsubmit={e=>{e.preventDefault();void execute('compare')}}>
        <p>Start two tasks in separate worktrees at one Git revision. Both inherit this task’s permissions and mode. Uncommitted changes stay here.</p>
        <label>Base revision<input class="z-field" required bind:value={base}/></label>
        <div class="approach">Approach A
          <Picker label="Approach A" value={modelA} onchange={v=>modelA=v}
            options={data.models.map(m=>({value:m.model,label:m.displayName||m.model}))}/>
        </div>
        <div class="approach">Approach B
          <Picker label="Approach B" value={modelB} onchange={v=>modelB=v}
            options={data.models.map(m=>({value:m.model,label:m.displayName||m.model}))}/>
        </div>
        <textarea class="z-field" rows="3" required aria-label="Shared instructions" placeholder="Shared instructions" bind:value={text}></textarea>
        {#if slots<2}<p role="status">Two free slots are required. Finish other tasks or raise Parallel tasks in Settings.</p>{/if}
        {@render controls('Start both tasks',!ready||slots<2||!text.trim()||!modelA||!modelB||!base.trim())}
      </form>
    {/if}
  </section>
  <section>
    <div class="z-flex"><h3 class="z-fill">Goal</h3><button class="z-icon" title="Refresh goal" aria-label="Refresh goal" disabled={!data.connected||!thread.nativeId||!!pending} onclick={()=>execute('get')}><RefreshCw size={15}/></button></div>
    {#if goal}
      <strong>{goal.objective}</strong>
      <p>{goal.status} · {goal.tokensUsed?.toLocaleString()??'Unknown'} / {goal.tokenBudget?.toLocaleString()??'unknown'} tokens</p>
      <p class="z-mute">Goal status comes from Codex. Review command results separately.</p>
      <div class="z-flex">
        {#if goal.status==='active'}<button class="z-btn" disabled={!!pending} onclick={()=>execute('pause')}>Pause</button>
        {:else if goal.status!=='complete'}<button class="z-btn" disabled={!ready||thread.plan} onclick={()=>execute('resume')}>Resume</button>{/if}
        <button class="z-btn" disabled={!!pending} onclick={()=>begin('clear')}>Clear…</button>
      </div>
    {:else if flow!=='set'}
      <p class="z-mute">{thread.nativeId?'Give Codex a specific objective and token budget.':'Send a message before setting a Codex goal.'}</p>
      <button class="z-btn" disabled={!ready||!thread.nativeId||thread.plan} onclick={()=>begin('set')}>Set goal</button>
    {/if}
    {#if thread.plan}<p class="z-mute">Switch to Build before starting or resuming a goal.</p>{/if}
    {#if flow==='set'}
      <form onsubmit={e=>{e.preventDefault();void execute('set')}}>
        <textarea class="z-field" aria-label="Objective" rows="3" placeholder="Describe a measurable outcome" required bind:value={text}></textarea>
        <label>Token budget<input class="z-field" type="number" step="1" min="1" required bind:value={budget}/></label>
        <p>Setting this goal starts Codex work in {thread.cwd} with {permissionLabel(thread)} permissions.</p>
        {@render controls('Start goal',!ready||thread.plan===true||!text.trim()||!(budget>0))}
      </form>
    {:else if flow==='clear'}
      <form onsubmit={e=>{e.preventDefault();void execute('clear')}}><p>Clear the goal without undoing completed work?</p>{@render controls('Clear goal',!!pending)}</form>
    {/if}
  </section>
  <section>
    <h3>Context</h3>
    <Usage usage={thread.usage} limits={data.rateLimits}/>
    <div class="z-flex">
      <button class="z-btn" disabled={!ready||!thread.nativeId} onclick={()=>begin('compact')}>Compact…</button>
      <button class="z-btn" disabled={!data.connected||!!pending} onclick={()=>execute('skills')}>Discover skills</button>
    </div>
    {#if flow==='compact'}
      <form onsubmit={e=>{e.preventDefault();void execute('compact')}}>
        <p>Codex will summarize earlier context to free space. Details may be lost from future turns. Local history is unchanged.</p>
        {@render controls('Compact context',!ready)}
      </form>
    {/if}
    {#if skills}
      {#each skills as skill}
        <button class="z-row linked" disabled={!skill.enabled} title={skill.path} onclick={()=>compose('$'+skill.name+' ')}>
          <span>{skill.name}{skill.enabled?'':' (disabled)'}<small>{skill.description}</small></span>
        </button>
      {:else}<p>No skills reported.</p>{/each}
    {/if}
  </section>
  <section>
    <h3>Run history</h3>
    {#if runFailure}<p role="alert">{runFailure}</p>{/if}
    {#each runs as run (run.runId)}
      <details><summary>{run.status} · {new Date(run.started).toLocaleString()}</summary>
        <p>Run {run.runId}</p>{#if run.turnId}<p>Turn {run.turnId}</p>{/if}
        {#if run.ended}<p>Ended {new Date(run.ended).toLocaleString()}</p>{/if}
        {#if run.error}<p class="z-danger">{run.error}</p>{/if}
      </details>
    {:else}{#if !runFailure}<p class="z-mute">No recorded runs yet.</p>{/if}{/each}
  </section>
  {#if error}<div class="feedback z-danger" role="alert">{error}</div>
  {:else if pending}<div class="feedback" role="status">Working…</div>{/if}
</div>
{#snippet controls(label:string,disabled:boolean)}
  <div class="z-flex"><button class="z-btn" type="button" disabled={!!pending} onclick={()=>flow=undefined}>Cancel</button><button class="z-primary" {disabled}>{label}</button></div>
{/snippet}
<style>
  .comparison {padding-block:8px; border-bottom:1px solid var(--line)}
  .comparison div {margin:5px 0}
  .activity {height:100%; overflow:auto; padding:0 18px 22px; font-size:13px; overflow-wrap:anywhere}
  h3 {margin:0 0 8px; font-size:14px; font-weight:600}
  .z-flex {flex-wrap:wrap; margin-top:10px; gap:6px}
  section {padding:15px 0; border-top:1px solid var(--line)}
  small {display:block; font-size:12px; color:var(--muted); margin-top:3px}
  form,.feedback {padding:12px; border-radius:10px; background:var(--panel); margin-top:12px}
  .feedback {position:sticky; bottom:0; box-shadow:var(--shadow)}
  .linked {margin-bottom:6px; border:1px solid var(--line)}
  .approach {display:grid; gap:5px; margin-bottom:10px}
  .z-field {width:100%; display:block; margin:5px 0 10px}
  input {accent-color:var(--accent)}
  details {padding:6px 0}
  summary {cursor:pointer}
</style>
