<script lang="ts">
  import { tick } from 'svelte'
  import {
    ArrowUpRight, ChevronDown, ChevronRight, CodeXml,
    Ellipsis, FileDiff, Folder, GitBranch, GitFork, Monitor, Plus, PanelRight, Search, SquareMenu, Workflow,
  } from 'lucide-svelte'
  import Agents from './Agents.svelte'
  import Flyout from './Flyout.svelte'
  import Orchestration from './Orchestration.svelte'
  import { call } from './bridge'
  import { editor, editors } from './editor.svelte'
  import { isBusy, reason, threadLabel, type Thread } from './session'

  type Summary = {
    host:string; checkout:'Local checkout'|'Git worktree'; editors:string[]
    branch:string|null; base:string|null; added:number|null; removed:number|null
  }
  type Panel = 'agents' | 'changes' | 'studio' | 'activity' | 'visual' | 'automation'
  let { thread, threads, origin, panels, panel, studioConnected, proposals,
    openTask, openAgents, compareBranch, inset, togglePanel, addScript, manage, notify }:{
    thread:Thread
    threads:Thread[]
    origin?:Thread
    panels:readonly {id:Panel; name:string; icon:typeof Monitor}[]
    panel?:Panel
    studioConnected:boolean
    proposals:number
    openTask:(id:string)=>void
    openAgents:(id?:string)=>void
    compareBranch:(ref:string)=>void
    inset:number
    togglePanel:(id:Panel)=>void
    addScript:()=>void
    manage:(anchor:HTMLElement)=>void
    notify:(text:string)=>void
  } = $props()

  let trigger = $state<HTMLButtonElement>()!
  let chooser = $state<HTMLElement>()
  let branchAnchor = $state<HTMLElement>()
  let refs = $state.raw<string[]>()
  let query = $state('')
  let refError = $state('')
  const filtered = $derived(refs?.filter(r=>r.toLowerCase().includes(query.trim().toLowerCase())))
  $effect(()=>{
    if (!branchAnchor) return
    let current = true
    refs = undefined
    refError = query = ''
    void call<string[]>('git','branchRefs',{cwd}).then(data=>{
      if (current) refs = data
    }).catch(e=>{ if (current) refError = reason(e) })
    return ()=>{ current=false }
  })
  let specialists = $state(false)
  let card:HTMLDivElement
  let pinned = $state(false)
  const visible = $derived(pinned && panel!=='agents')
  let agents = $state.raw<{total?:number;running:number;limited:boolean}>({running:0,limited:false})
  let summary = $state.raw<Summary>()
  let failure = $state('')
  let launching = $state(false)
  const cwd = $derived(thread.cwd)
  const busy = $derived(isBusy(thread.status))
  const active = $derived(busy ? agents.running : 0)
  const hint = $derived(['Thread details', active && active+' subagents running',
    proposals && proposals+' Studio changes to review', studioConnected && 'Studio connected'].filter(Boolean).join(' · '))
  const explorer = {value:'explorer',label:'File Explorer'}
  const installed = $derived(editors.filter(e=>e.value!=='notepad' && summary?.editors?.includes(e.value)))
  const preferred = $derived(installed.find(e=>e.value===editor.current.value) ?? installed[0] ?? explorer)
  const numbers = new Intl.NumberFormat()
  const changes = $derived(summary?.base ? 'Tracked changes vs '+summary.base : 'Changes and files')

  // Opening the menu is the only reason to run a diff. Discard late results
  // on dismissal, thread change or a project folder change.
  $effect(()=>{
    if (!visible) return
    let current = true
    summary = undefined
    failure = ''
    void call<Summary>('git','threadSummary',{cwd}).then(value=>{
      if (current) summary = value
    }).catch(e=>{ if (current) failure = reason(e) })
    return ()=>{ current=false }
  })

  function close() {
    pinned = false
    chooser = branchAnchor = undefined
  }
  function run(action:()=>void) {
    close()
    trigger.focus({preventScroll:true})
    action()
  }
  async function launch(value:string) {
    if (launching) return
    launching = true
    try {
      await call('shell','editProject',{threadId:thread.id,editor:value})
    } catch (e) { notify(reason(e)) }
    finally { launching = false }
  }
  function items() {
    return Array.from(card.querySelectorAll<HTMLButtonElement>('[role=menuitem]:enabled'))
  }
  function navigate(event:KeyboardEvent) {
    if (event.isComposing || event.defaultPrevented || !visible || chooser || branchAnchor) return
    if (event.key==='Escape' && !document.querySelector('dialog[open]')) {
      event.preventDefault()
      close()
      trigger.focus()
      return
    }
    const rows = items()
    const i = rows.indexOf(event.target as HTMLButtonElement)
    if (i<0 || !['ArrowDown','ArrowUp','Home','End'].includes(event.key)) return
    event.preventDefault()
    const next = event.key==='Home' ? 0 : event.key==='End' ? rows.length-1 : i+(event.key==='ArrowDown'?1:-1)
    rows[(next+rows.length)%rows.length]?.focus()
  }
  function toggle(keyboard=false) {
    if (panel==='agents') {
      togglePanel('agents')
      pinned = true
    } else if (visible && !keyboard) return close()
    else pinned = true
    if (keyboard) void tick().then(()=>items()[0]?.focus())
  }
</script>

<svelte:document onkeydown={navigate}/>

<button class={['trigger','z-icon',{open:visible || specialists}]} aria-label="Thread details" title={hint} aria-haspopup="menu" aria-expanded={visible}
  bind:this={trigger}
  onclick={e=>toggle(e.detail===0 && !visible)}
  onkeydown={e=>{if (e.key==='ArrowDown') {e.preventDefault();toggle(true)}}}>
  <SquareMenu size={18}/>
  {#if proposals || active}
    <b>{proposals || active}</b>
  {:else if studioConnected || panel}
    <i class={{connected:studioConnected}}></i>
  {/if}
</button>

<button class="z-icon" aria-label="Toggle subagents panel" title="Toggle subagents panel"
  aria-pressed={panel==='agents'} onclick={()=>togglePanel('agents')}><PanelRight size={17}/></button>

<div class="thread-details card" hidden={!visible} role="menu" aria-label={visible?'Thread details':undefined}
  style:right={inset+17+'px'} bind:this={card}>
  {#if visible}
    <div class="group">
      <div class="host">
        <Monitor size={17}/>
        <span class="z-fill z-clip" title={summary?.host}>{summary?.host || (failure?'Host unavailable':'Reading workspace…')}</span>
        <button role="menuitem" title="Manage task" aria-label="Manage task" aria-haspopup="menu"
          onclick={()=>run(()=>manage(trigger))}><Ellipsis size={16}/></button>
      </div>
      <button class="muted" role="menuitem" title={cwd} disabled={launching} onclick={()=>run(()=>void launch('explorer'))}>
        <Folder size={17}/><span class="z-clip">{summary?.checkout ?? 'Project folder'}</span>
      </button>
      <div class="split">
        <button role="menuitem" disabled={launching || (!summary && !failure)} onclick={()=>run(()=>void launch(preferred.value))}>
          <CodeXml size={17}/><span class="z-clip">Open in {preferred.label}</span>
        </button>
        <button role="menuitem" title="Choose editor" aria-label="Choose editor" aria-haspopup="menu"
          disabled={!summary || launching} onclick={e=>chooser=chooser?undefined:e.currentTarget}><ChevronDown size={16}/></button>
        {#if chooser}
          <Flyout anchor={chooser} label="Open project in" close={()=>chooser=undefined}>
            {#each [...installed,explorer] as app}
              <button class="z-row" role="menuitem" tabindex="-1" disabled={launching} onclick={()=>run(()=>void launch(app.value))}>
                {#if app.value==='explorer'}<Folder size={17}/>{:else}<CodeXml size={17}/>{/if}
                <span class="z-fill">{app.label}</span>
                {#if app===preferred}<small>Default</small>{/if}
              </button>
            {/each}
          </Flyout>
        {/if}
      </div>
      <button role="menuitem" onclick={()=>run(addScript)}><Plus size={17}/>Add project script</button>
      {#if failure}<p role="alert">{failure}</p>{/if}
    </div>
    <div class="group">
      {#if summary?.branch}
        <button role="menuitem" aria-haspopup="menu" title={summary.branch} aria-label="Compare branch"
          onclick={e=>branchAnchor=branchAnchor?undefined:e.currentTarget}>
          <GitBranch size={17}/><span class="z-fill z-clip">{summary.branch}</span><ChevronDown size={15}/>
        </button>
        {#if branchAnchor}
          <Flyout anchor={branchAnchor} label="Compare branch" close={()=>branchAnchor=undefined} width={282}>
            <label class="search">
              <Search size={15}/>
              <input data-focus aria-label="Search refs" placeholder="Search refs…" bind:value={query}
                onkeydown={e=>{
                  if(e.key==='Enter' && !e.isComposing && filtered?.length) run(()=>compareBranch(filtered![0]))
                }}/>
            </label>
            {#if refError}<p role="alert">{refError}</p>
            {:else if !filtered}<p>Loading branches…</p>
            {:else}
              {#each filtered as ref}
                <button class="z-row" role="menuitem" tabindex="-1" title={'Compare with '+ref} onclick={()=>run(()=>compareBranch(ref))}>
                  <span class="z-fill z-clip">{ref}</span>
                  {#if ref===summary.branch}<small>current</small>{:else if ref===summary.base}<small>upstream</small>{/if}
                </button>
              {:else}<p>No matching branches</p>{/each}
            {/if}
          </Flyout>
        {/if}
      {/if}
      <button role="menuitem" aria-label="Changes and files" title={changes} class={{current:panel==='changes'}}
        onclick={()=>run(()=>togglePanel('changes'))}>
        <FileDiff size={17}/>
        <span class="diff z-fill">Changes {#if summary?.base}<small class="z-clip">vs {summary.base}</small>{/if}</span>
        {#if summary?.added!=null && summary.removed!=null}
          <span class="counts"><span>+{numbers.format(summary.added)}</span> −{numbers.format(summary.removed)}</span>
        {:else}<ChevronRight size={15}/>{/if}
      </button>
    </div>
    <div class="group tools">
      {#each panels as p}
        {#if p.id!=='changes' && p.id!=='agents'}
          <button role="menuitem" aria-label={p.name} title={p.id==='studio'?'Blender Studio':p.name}
            class={{current:panel===p.id}} aria-current={panel===p.id} onclick={()=>run(()=>togglePanel(p.id))}>
            <p.icon size={16}/>
            {#if p.id==='studio'}
              {#if proposals}<small class="live">{proposals}</small>{:else if studioConnected}<i class="connected"></i>{/if}
            {/if}
          </button>
        {/if}
      {/each}
      <button role="menuitem" aria-label="Task specialists" aria-haspopup="dialog" title="Task specialists"
        onclick={()=>run(()=>specialists=true)}><Workflow size={16}/></button>
    </div>
  {/if}
  <div class="group">
    {#if visible}
      <div class="caption">
        <span class="z-fill">Lineage</span>
        <button role="menuitem" aria-label="Open subagents in panel" title="Open subagents in panel"
          onclick={()=>openAgents()}><PanelRight size={16}/></button>
      </div>
      {#if origin}
        <button role="menuitem" title={threadLabel(origin)} onclick={()=>origin && run(()=>openTask(origin!.id))}>
          <GitFork size={17}/><span class="z-fill z-clip">{thread.forkTurnId?'Forked from':'Child of'} {threadLabel(origin)}</span><ArrowUpRight size={15}/>
        </button>
      {/if}
    {/if}
    <Agents {thread} cardOpen={visible} {openAgents}
      counts={(total,running,limited)=>agents={total,running,limited}}/>
  </div>
</div>

<Orchestration {thread} {threads} {openTask} bind:visible={specialists}/>

<style>
  .trigger {position:relative;border-radius:8px;width:32px;height:32px}
  .trigger.open {background:var(--hover);color:var(--text)}
  .trigger b {position:absolute;right:-2px;bottom:-1px;font-size:10px;font-weight:600;line-height:14px;background:var(--action);color:white;border-radius:5px;padding:0 4px}
  i {display:block;width:6px;height:6px;border-radius:50%;background:var(--accent)}
  .trigger i {position:absolute;bottom:2px;right:2px;box-shadow:0 0 0 2px var(--panel)}
  i.connected {background:#23aa79}
  .thread-details {
    position:fixed;top:calc(var(--bar) + 10px);width:306px;max-width:calc(100vw - 34px);
    max-height:calc(100dvh - var(--bar) - 28px);overflow:auto;overscroll-behavior:contain;
    border-radius:16px;border:1px solid var(--line);background:var(--raised);box-shadow:var(--lift);
    text-align:left;color:var(--text);font-size:13px;animation:z-in .12s ease-out
  }
  :global([data-theme=dark]) .thread-details {background:var(--panel)}
  .search {position:sticky;top:-5px;display:flex;align-items:center;gap:8px;padding:10px 8px;background:var(--raised);border-bottom:1px solid var(--edge)}
  .search input {min-width:0;flex:1;outline:none;background:transparent;border:0}
  .search:focus-within {border-color:var(--accent)}
  p {padding:8px;color:var(--muted)}
  .card {--added:#007b5a;--removed:#be3730;letter-spacing:-.02em}
  :global([data-theme=dark]) .card {--added:#51dfb3;--removed:#ff8079}
  .group {padding:8px 9px}
  .split:hover {background:var(--hover);border-radius:7px}
  .group+.group {border-top:1px solid var(--line)}
  .card button[role],.host,.caption {display:flex;align-items:center;gap:12px;width:100%;padding:0 11px;min-width:0;min-height:35px;text-align:left;font-weight:520;border-radius:7px}
  .card button[role]:enabled:hover {background:var(--hover)}
  .card button[role]:focus-visible {box-shadow:inset 0 0 0 1px var(--edge)}
  .card button.current,.live {color:var(--accent)}
  .caption,.host,.muted,small,.card :global(svg) {color:var(--muted)}
  .caption {padding-right:0;font-size:12px}
  .caption button[role] {width:36px;justify-content:center;padding:0}
  .card :global(svg) {flex:none;stroke-width:1.65}
  .split,.diff,.counts {display:flex;align-items:center}
  .host {padding-right:0}
  .host button[role],.split > button[aria-haspopup] {flex:none;width:36px;justify-content:center;padding:0}
  .diff {gap:6px;white-space:nowrap;overflow-wrap:normal}
  .counts {gap:9px;white-space:nowrap;font:600 11.5px var(--mono);color:var(--removed)}
  .counts span {color:var(--added)}
  small {font-weight:450;font-size:12px}
  .tools {display:flex;gap:4px;padding-block:4px}
  .tools button[role] {justify-content:center;gap:4px;min-height:30px;padding:0}
  .tools button.current :global(svg) {color:var(--accent)}
</style>
