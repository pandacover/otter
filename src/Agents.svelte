<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { UsersRound, ChevronRight, RefreshCw } from 'lucide-svelte'
  import Flyout from './Flyout.svelte'
  import { call, on } from './bridge'
  import { isBusy, reason, type Thread } from './session'

  type Agent = {
    id: string
    name?: string
    nickname?: string
    role?: string
    model?: string
    effort?: string
    status?: string
    started?: number
    updated?: number
    duration?: number
    result?: string
  }
  type Report = { agents: Agent[]; missing?: boolean; limited?: boolean }
  let { thread }: {thread:Thread} = $props()
  let anchor = $state<HTMLElement>()
  let report = $state.raw<Report>({agents:[]})
  let failure = $state('')
  let loading = $state(false)
  let request = 0
  const current = $derived(thread.id)
  const native = $derived(thread.nativeId)
  const busy = $derived(isBusy(thread.status))
  const running = $derived(report.agents.filter(a=>a.status==='running').length)
  const ordered = $derived([...report.agents].sort((a,b)=>Number(b.status==='running')-Number(a.status==='running')))
  const labels: Record<string,string> = { running:'Running', completed:'Completed', failed:'Failed', stopped:'Stopped', needsReview:'Needs review' }
  const date = new Intl.DateTimeFormat(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'})

  function name(a:Agent) {
    const task = a.name?.split('/').pop()?.replaceAll('_',' ')
    return task && a.name!==a.id ? task : a.nickname || a.role || 'Agent '+a.id.slice(0,8)
  }
  function duration(ms:number) {
    const secs = Math.round(ms/1000)
    return secs < 60 ? secs+'s' : Math.floor(secs/60)+'m '+secs%60+'s'
  }

  async function load() {
    const n = ++request
    const details = !!anchor
    loading = true
    try {
      const v = await call<Report>('session','agents',{threadId:current,details})
      if (n===request) { report = v; failure='' }
    } catch (err) {
      if (n===request) failure = reason(err)
    } finally {
      if (n===request) loading=false
    }
  }
  function close() {
    anchor=undefined
    request++
    loading=false
  }
  $effect(()=>{
    void current
    // A slow response from another chat cannot repopulate this one.
    untrack(close)
    report={agents:[]}
    failure=''
  })
  $effect(()=>{
    void current
    void busy
    if (native) untrack(()=>void load())
  })
  onMount(()=>{
    let timer:ReturnType<typeof setTimeout>|undefined
    const stop=on<{threadId:string}>('agents', event=>{
      if (event.threadId!==current) return
      clearTimeout(timer)
      timer=setTimeout(()=>void load(),150)
    })
    return ()=>{
      request++
      clearTimeout(timer)
      void stop.then(dispose=>dispose())
    }
  })
</script>

<button class={['z-icon','agents',{chosen:!!anchor}]} title="Subagents in this thread" aria-label="Subagents" aria-expanded={!!anchor}
  onclick={event=>{if(anchor) close(); else {anchor=event.currentTarget; void load()}}}>
  <UsersRound size={16}/>
  {#if report.agents.length}
    <span class={{active:running>0}}>{running || (report.limited ? '200+' : report.agents.length)}</span>
  {/if}
</button>
{#if anchor}
  <Flyout {anchor} {close} label="Thread subagents" width={380} form>
    <div class="agents-panel">
      <div class="z-flex heading">
        <strong>Subagents</strong>
        <span class="z-fill">{#if report.agents.length}{running ? running+' running · ' : ''}{report.agents.length}{report.limited?'+':''} total{/if}</span>
        <button class="z-icon" aria-label="Refresh subagents" disabled={loading} onclick={()=>void load()}><RefreshCw size={14}/></button>
      </div>
      {#if failure}
        <p role="alert">{failure}</p>
      {:else if !ordered.length && loading}
        <p>Loading subagents…</p>
      {:else if report.missing}
        <p>Codex history is unavailable. Only live agents can be shown.</p>
      {:else if !ordered.length}
        <p>No subagents in this thread yet.</p>
      {/if}
      {#each ordered as agent (agent.id)}
        <details>
          <summary>
            <ChevronRight size={14}/>
            <div class="who">
              <strong class="z-clip">{name(agent)}</strong>
              <small class="z-clip">{[agent.nickname!==name(agent) && agent.nickname,agent.role,agent.model,agent.effort].filter(Boolean).join(' · ')}</small>
            </div>
            <span class={{active:agent.status==='running','z-danger':agent.status==='failed'}}>{labels[agent.status||''] || (loading?'Checking…':'Unknown')}</span>
          </summary>
          <div class="body">
            {#if agent.started}
              <div class="time">Started {date.format(agent.started)}{#if agent.duration!=null} · {duration(agent.duration)}{/if}</div>
            {/if}
            {#if agent.result}<div class="result">{agent.result}</div>
            {:else if agent.status==='running'}<p>Waiting for the final response.</p>
            {:else}<p>No final response recorded.</p>{/if}
            <div class="identity">{agent.name && agent.name!==agent.id ? agent.name+' · ' : ''}{agent.id}</div>
          </div>
        </details>
      {/each}
      {#if report.limited}<p>Showing the most recent 200 agents.</p>{/if}
    </div>
  </Flyout>
{/if}

<style>
  .agents {position:relative;flex-shrink:0}
  .agents.chosen {color:var(--accent);background:var(--accent-soft)}
  .agents span {position:absolute;right:-2px;bottom:-1px;font:600 10px/1.2 system-ui;background:var(--raised);border-radius:4px;padding:0 2px}
  .agents-panel {text-align:left;white-space:normal;line-height:1.5;user-select:text;font-weight:400;color:var(--text)}
  .heading {gap:9px;padding-bottom:8px}
  .heading strong {font-size:14px;font-weight:610}
  .heading span,small,summary span,p,.time,.identity {font-size:12px;color:var(--muted)}
  .active {color:var(--accent)}
  details {border-top:1px solid var(--edge)}
  summary {list-style:none;display:flex;align-items:center;gap:8px;padding:10px 4px;cursor:pointer;border-radius:5px;user-select:none}
  summary::-webkit-details-marker {display:none}
  summary:hover {background:var(--hover)}
  summary :global(svg) {color:var(--muted)}
  details[open] summary :global(svg) {transform:rotate(90deg)}
  .who {display:grid;flex:1;min-width:0}
  .who strong {font-size:13px;font-weight:570}
  .body {padding:0 4px 13px 26px;overflow-wrap:anywhere}
  .result {white-space:pre-wrap;font-size:13px;line-height:1.55;margin:8px 0}
  .identity {font-size:11px;user-select:all}
  p {margin:7px 0}
  p[role=alert] {color:var(--danger)}
</style>
