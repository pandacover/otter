<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import ChevronRight from 'lucide-svelte/icons/chevron-right'
  import RefreshCw from 'lucide-svelte/icons/refresh-cw'
  import { ArrowLeft, Bot, Plus } from 'lucide-svelte'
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
  let { thread, cardOpen=false, panel=false, selected=$bindable(), openAgents, counts }:{
    thread:Thread
    cardOpen?:boolean
    panel?:boolean
    selected?:string
    openAgents?:(id:string)=>void
    counts?:(total:number|undefined, running:number, limited:boolean)=>void
  } = $props()
  let limit = $state(0)
  let preview = $state<{id:string;right:number;top:number}>()
  function peek(id:string, row:HTMLElement) {
    const rect = row.getBoundingClientRect()
    preview = {id,right:innerWidth-rect.left+12,top:Math.max(8,Math.min(innerHeight-148,rect.top-16))}
  }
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

  async function load(details=expanded) {
    const n = ++request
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
  const chosen = $derived(report.agents.find(a=>a.id===selected))
  const hovered = $derived(cardOpen && limit && report.agents.find(a=>a.id===preview?.id))
  const expanded = $derived(panel || limit>0)
  const count = $derived(failure || (!ordered.length && (loading || report.missing)) ? undefined : ordered.length)
  $effect(()=>{ counts?.(count,running,!!report.limited) })
  $effect(()=>{
    if (!cardOpen) { limit = 0; preview = undefined }
  })
  // Only inspect rollout files while expanded. Ignore stale replies after dismissal.
  const needed = $derived(panel || (!!native && (busy || cardOpen)))
  $effect(()=>{
    const id = current
    const details = expanded
    if (id && needed) untrack(()=>void load(details))
    else loading=false
    return ()=>{ request++ }
  })
  onMount(()=>{
    let timer:ReturnType<typeof setTimeout>|undefined
    const stop=on<{threadId:string}>('agents', event=>{
      if (event.threadId!==current || !needed) return
      clearTimeout(timer)
      timer=setTimeout(()=>{if (needed) void load()},150)
    })
    return ()=>{
      request++
      clearTimeout(timer)
      void stop.then(dispose=>dispose())
    }
  })
</script>

{#snippet status(agent:Agent)}
  <span class={{active:agent.status==='running','z-danger':agent.status==='failed'}}>{labels[agent.status||''] || (loading?'Checking…':'Unknown')}</span>
{/snippet}
{#snippet icon(agent:Agent)}
  <span class={['badge',{done:agent.status==='completed',running:agent.status==='running'}]}><Bot size={15}/></span>
{/snippet}
{#snippet empty()}
  {#if failure}
    <p role="alert">{failure}</p>
  {:else if !ordered.length && loading}
    <p>Loading subagents…</p>
  {:else if report.missing}
    <p>Codex history is unavailable. Only live agents can be shown.</p>
  {:else if !ordered.length}
    <p>No subagents in this thread yet.</p>
  {/if}
{/snippet}

{#if panel}
  <div class="agents-panel">
    <div class="z-flex heading">
      {#if selected}
        <button class="z-icon" aria-label="All subagents" onclick={()=>selected=undefined}><ArrowLeft size={16}/></button>
        <strong class="z-fill z-clip">{chosen ? name(chosen) : 'Subagent'}</strong>
      {:else}
        <span class="z-fill">{running ? running+' running · ' : ''}{ordered.length}{report.limited?'+':''} total</span>
      {/if}
      <button class="z-icon" aria-label="Refresh subagents" disabled={loading} onclick={()=>void load()}><RefreshCw size={14}/></button>
    </div>
    {@render empty()}
    {#if chosen}
      <div class="body">
        <div class="z-flex">{@render icon(chosen)} {@render status(chosen)}</div>
        <small class="z-clip">{[chosen.nickname!==name(chosen) && chosen.nickname,chosen.role,chosen.model,chosen.effort].filter(Boolean).join(' · ')}</small>
        {#if chosen.started}
          <div class="time">Started {date.format(chosen.started)}{#if chosen.duration!=null} · {duration(chosen.duration)}{/if}</div>
        {/if}
        {#if chosen.result}<div class="result">{chosen.result}</div>
        {:else if chosen.status==='running'}<p>Waiting for the final response.</p>
        {:else}<p>No final response recorded.</p>{/if}
        <div class="identity">{chosen.name && chosen.name!==chosen.id ? chosen.name+' · ' : ''}{chosen.id}</div>
      </div>
    {:else if selected && !loading && ordered.length}
      <p>This agent is no longer available.</p>
    {:else if !selected}
      {#each ordered as agent (agent.id)}
        <button class="row" onclick={()=>selected=agent.id}>
          {@render icon(agent)}
          <span class="who z-fill">
            <strong class="z-clip">{name(agent)}</strong>
            <small class="z-clip">{[agent.model,agent.effort,agent.result].filter(Boolean).join(' · ')}</small>
          </span>
          <small>{#if agent.duration!=null}{duration(agent.duration)}{:else}{@render status(agent)}{/if}</small>
        </button>
      {/each}
      {#if report.limited}<p>Showing the most recent 200 agents.</p>{/if}
    {/if}
  </div>
{:else if cardOpen}
  <button class="row" role="menuitem" aria-expanded={limit>0} onclick={()=>limit=limit?0:9}>
    <Bot size={17}/><span class="z-fill">Previous agents</span>
    {#if !limit && count!=null}<small>{running ? running+' running · ' : ''}{count}{report.limited?'+':''}</small>{/if}
    <ChevronRight size={15} style={limit?'transform:rotate(90deg)':''}/>
  </button>
  {#if limit}
    {@render empty()}
    <div class="list" onscroll={()=>preview=undefined}>
      {#each ordered.slice(0,limit) as agent (agent.id)}
        <button class="row" role="menuitem" onmouseenter={e=>peek(agent.id,e.currentTarget)}
          onmouseleave={()=>preview=undefined} onfocus={e=>peek(agent.id,e.currentTarget)} onblur={()=>preview=undefined}
          onclick={()=>openAgents?.(agent.id)}>
          {@render icon(agent)}
          <span class="z-fill z-clip">{name(agent)}</span>
          <small>{#if agent.duration!=null}{duration(agent.duration)}{:else}{@render status(agent)}{/if}</small>
        </button>
      {/each}
    </div>
    {#if ordered.length>limit}
      <button class="row more" role="menuitem" onclick={()=>limit+=9}><Plus size={15}/>Show {ordered.length-limit} more</button>
    {/if}
    {#if preview && hovered}
      <div class="peek" role="tooltip" style:right={preview.right+'px'} style:top={preview.top+'px'}>
        <div class="z-flex"><strong class="z-fill z-clip">{name(hovered)}</strong>
          {#if hovered.duration!=null}{duration(hovered.duration)}{/if}
        </div>
        <small>{[hovered.model,hovered.effort].filter(Boolean).join(' · ')} {@render status(hovered)}</small>
        <div class="z-clip">{hovered.result || 'Open subagent'}</div>
      </div>
    {/if}
  {/if}
{/if}

<style>
  .agents-panel {height:100%;overflow:auto;padding:0 10px 12px;line-height:1.5;user-select:text;font-size:13px;color:var(--text)}
  .heading {gap:9px;padding:8px;position:sticky;top:0;background:var(--bg);z-index:1}
  .heading strong {font-size:14px;font-weight:610}
  .heading span,small,p,.time,.identity,.more {font-size:12px;color:var(--muted)}
  .active {color:var(--accent)}
  .row {display:flex;align-items:center;gap:12px;min-height:35px;width:100%;padding:0 11px;text-align:left;font-weight:520;border-radius:7px}
  .row:hover,.row:focus-visible {background:var(--hover)}
  .row :global(svg) {color:var(--muted);flex:none}
  .list {max-height:clamp(105px,100dvh - 523px,245px);overflow:auto;overscroll-behavior:contain}
  .badge {position:relative;display:grid;place-items:center;background:var(--hover);width:19px;height:19px;border-radius:50%}
  .badge:is(.done,.running)::after {position:absolute;content:'';right:0;bottom:0;width:6px;height:6px;border-radius:50%;background:#23aa79;box-shadow:0 0 0 1px var(--bg)}
  .badge.running::after {background:var(--accent)}
  .agents-panel .row {padding:9px 8px}
  .who {display:grid}
  .who strong {font-size:13px;font-weight:570}
  .body {padding:8px;overflow-wrap:anywhere}
  .result {white-space:pre-wrap;line-height:1.55;margin:14px 0}
  .identity {font-size:11px;user-select:all}
  .peek {position:fixed;width:fit-content;max-width:min(300px,42vw);pointer-events:none;padding:10px 12px;
    background:var(--raised);border:1px solid var(--line);border-radius:10px;box-shadow:var(--shadow);font-size:12px;line-height:1.6}
  .peek .z-flex,.body .z-flex {gap:8px}
  p {margin:7px 10px}
  p[role=alert] {color:var(--danger)}
</style>
