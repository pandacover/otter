<script lang="ts">
  import { tick } from 'svelte'
  import {
    ArrowLeft, ArrowUpRight, Bot, ChevronDown, ChevronRight, CodeXml,
    Ellipsis, FileDiff, Folder, GitBranch, GitFork, Monitor, Plus, SquareMenu, Workflow,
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
  type Panel = 'changes' | 'studio' | 'activity' | 'visual' | 'automation'
  let { thread, threads, origin, panels, panel, studioConnected, proposals,
    openTask, togglePanel, addScript, manage, notify }:{
    thread:Thread
    threads:Thread[]
    origin?:Thread
    panels:readonly {id:Panel; name:string; icon:typeof Monitor}[]
    panel?:Panel
    studioConnected:boolean
    proposals:number
    openTask:(id:string)=>void
    togglePanel:(id:Panel)=>void
    addScript:()=>void
    manage:(anchor:HTMLElement)=>void
    notify:(text:string)=>void
  } = $props()

  let trigger = $state<HTMLButtonElement>()!
  let visible = $state(false)
  let choosing = $state(false)
  let specialists = $state(false)
  let agentAnchor = $state<HTMLElement>()
  let agents = $state.raw<{total?:number;running:number;limited:boolean}>({running:0,limited:false})
  let summary = $state.raw<Summary>()
  let failure = $state('')
  let launching = $state(false)
  const cwd = $derived(thread.cwd)
  const active = $derived(isBusy(thread.status) ? agents.running : 0)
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
    visible = choosing = false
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
  let chooser = $state<HTMLButtonElement>()
  let back = $state<HTMLButtonElement>()
  function selectEditor(show:boolean) {
    choosing = show
    void tick().then(()=>(show ? back : chooser)?.focus())
  }
</script>

<button class={['trigger','z-icon',{open:visible || !!agentAnchor || specialists}]} aria-label="Thread details" title={hint} aria-haspopup="menu"
  bind:this={trigger}
  onclick={()=>visible ? close() : visible=true}
  onkeydown={e=>{if (e.key==='ArrowDown') {e.preventDefault();visible=true}}}>
  <SquareMenu size={18}/>
  {#if proposals || active}
    <b>{proposals || active}</b>
  {:else if studioConnected || panel}
    <i class={{connected:studioConnected}}></i>
  {/if}
</button>

{#if visible}
  <Flyout anchor={trigger} flush width={320} label="Thread details" {close}>
    <div class="card">
      {#if choosing}
        <div class="group">
          <button role="menuitem" tabindex="-1" bind:this={back} aria-label="Back to thread details" onclick={()=>selectEditor(false)}>
            <ArrowLeft size={16}/>Open project in
          </button>
          {#each [...installed,explorer] as app}
            <button role="menuitem" tabindex="-1" disabled={launching} onclick={()=>run(()=>void launch(app.value))}>
              {#if app.value==='explorer'}<Folder size={17}/>{:else}<CodeXml size={17}/>{/if}
              <span class="z-fill">{app.label}</span>
              {#if app===preferred}<small>Default</small>{/if}
            </button>
          {/each}
        </div>
      {:else}
        <div class="group">
          <div class="host">
            <Monitor size={17}/>
            <span class="z-fill z-clip" title={summary?.host}>{summary?.host || (failure?'Host unavailable':'Reading workspace…')}</span>
            <button role="menuitem" tabindex="-1" title="Manage task" aria-label="Manage task" aria-haspopup="menu"
              onclick={()=>run(()=>manage(trigger))}><Ellipsis size={16}/></button>
          </div>
          <button class="muted" role="menuitem" tabindex="-1" title={cwd} disabled={launching} onclick={()=>run(()=>void launch('explorer'))}>
            <Folder size={17}/><span class="z-clip">{summary?.checkout ?? 'Project folder'}</span>
          </button>
          <div class="split">
            <button role="menuitem" tabindex="-1" disabled={launching || (!summary && !failure)} onclick={()=>run(()=>void launch(preferred.value))}>
              <CodeXml size={17}/><span class="z-clip">Open in {preferred.label}</span>
            </button>
            <button role="menuitem" tabindex="-1" title="Choose editor" aria-label="Choose editor" bind:this={chooser}
              disabled={!summary || launching} onclick={()=>selectEditor(true)}><ChevronDown size={16}/></button>
          </div>
          <button role="menuitem" tabindex="-1" onclick={()=>run(addScript)}><Plus size={17}/>Add project script</button>
          {#if failure}<p role="alert">{failure}</p>{/if}
        </div>
        <div class="group">
          {#if summary?.branch}
            <button role="menuitem" tabindex="-1" title={summary.branch} onclick={()=>run(()=>togglePanel('changes'))}>
              <GitBranch size={17}/><span class="z-fill z-clip">{summary.branch}</span><ChevronRight size={15}/>
            </button>
          {/if}
          <button role="menuitem" tabindex="-1" aria-label="Changes and files" title={changes} class={{current:panel==='changes'}}
            onclick={()=>run(()=>togglePanel('changes'))}>
            <FileDiff size={17}/>
            <span class="diff z-fill">Changes {#if summary?.base}<small class="z-clip">vs {summary.base}</small>{/if}</span>
            {#if summary?.added!=null && summary.removed!=null}
              <span class="counts"><span>+{numbers.format(summary.added)}</span> −{numbers.format(summary.removed)}</span>
            {:else}<ChevronRight size={15}/>{/if}
          </button>
        </div>
        <div class="group">
          <div class="caption">Lineage</div>
          {#if origin}
            <button role="menuitem" tabindex="-1" title={threadLabel(origin)} onclick={()=>origin && run(()=>openTask(origin!.id))}>
              <GitFork size={17}/><span class="z-fill z-clip">{thread.forkTurnId?'Forked from':'Child of'} {threadLabel(origin)}</span><ArrowUpRight size={15}/>
            </button>
          {/if}
          <button role="menuitem" tabindex="-1" title="Codex subagents in this thread" onclick={()=>run(()=>agentAnchor=trigger)}>
            <Bot size={17}/><span class="z-fill">Previous agents</span>
            {#if agents.total!=null}
              <small class={{live:active>0}}>{active ? active+' running · ' : ''}{agents.total}{agents.limited?'+':''}</small>
            {/if}
            <ChevronRight size={15}/>
          </button>
          <button role="menuitem" tabindex="-1" aria-haspopup="dialog" title="Delegate work to separate Zero threads" onclick={()=>run(()=>specialists=true)}>
            <Workflow size={17}/><span class="z-fill">Task specialists</span><ChevronRight size={15}/>
          </button>
        </div>
        <div class="group tools">
          {#each panels as p}
            {#if p.id!=='changes'}
              <button role="menuitem" tabindex="-1" aria-label={p.name} title={p.id==='studio'?'Blender Studio':p.name}
                class={{current:panel===p.id}} aria-current={panel===p.id} onclick={()=>run(()=>togglePanel(p.id))}>
                <p.icon size={16}/><span class="z-clip">{p.id==='visual'?'Preview':p.name}</span>
                {#if p.id==='studio'}
                  {#if proposals}<small class="live">{proposals}</small>{:else if studioConnected}<i class="connected"></i>{/if}
                {/if}
              </button>
            {/if}
          {/each}
        </div>
      {/if}
    </div>
  </Flyout>
{/if}

<Agents {thread} bind:anchor={agentAnchor} cardOpen={visible}
  counts={(total,running,limited)=>agents={total,running,limited}}/>
<Orchestration {thread} {threads} {openTask} bind:visible={specialists}/>

<style>
  .trigger {position:relative;border-radius:8px;width:32px;height:32px}
  .trigger.open {background:var(--hover);color:var(--text)}
  .trigger b {position:absolute;right:-2px;bottom:-1px;font-size:10px;font-weight:600;line-height:14px;background:var(--action);color:white;border-radius:5px;padding:0 4px}
  i {display:block;width:6px;height:6px;border-radius:50%;background:var(--accent)}
  .trigger i {position:absolute;bottom:2px;right:2px;box-shadow:0 0 0 2px var(--panel)}
  i.connected {background:#23aa79}
  :global(.flyout.flush):has(> .card) {border-radius:16px;max-height:min(var(--available),100dvh - 16px);background:var(--raised);box-shadow:var(--shadow)}
  :global([data-theme=dark] .flyout.flush):has(> .card) {background:var(--panel)}
  .card {--added:#007b5a;--removed:#be3730;letter-spacing:-.02em}
  :global([data-theme=dark]) .card {--added:#51dfb3;--removed:#ff8079}
  .group {padding:9px 10px}
  .group+.group {border-top:1px solid var(--line)}
  .card button[role],.host,.caption {display:flex;align-items:center;gap:12px;width:100%;padding:0 11px;min-width:0;min-height:35px;text-align:left;font-weight:520;border-radius:7px}
  .card button[role]:enabled:hover {background:var(--hover)}
  .card button[role]:focus-visible {box-shadow:inset 0 0 0 1px var(--edge)}
  .card button.current,.live {color:var(--accent)}
  .caption,.host,.muted,small,.card :global(svg) {color:var(--muted)}
  .caption {min-height:31px}
  .card :global(svg) {flex:none;stroke-width:1.65}
  .split,.diff,.counts {display:flex;align-items:center}
  .host {padding-right:0}
  .host button[role],.split button[role]:last-child {flex:none;width:36px;justify-content:center;padding:0}
  .diff {gap:6px;white-space:nowrap;overflow-wrap:normal}
  .counts {gap:9px;white-space:nowrap;font:600 11.5px var(--mono);color:var(--removed)}
  .counts span {color:var(--added)}
  small {font-weight:450;font-size:12px}
  .tools {display:grid;grid-template-columns:repeat(2,minmax(0,1fr))}
  .tools button[role] {font-size:12.5px;gap:8px;min-height:32px}
  @media(max-width:290px) {
    .tools {grid-template-columns:1fr}
    .card button[role] {padding-inline:5px;gap:6px}
    .counts {gap:4px;font-size:11px}
  }
</style>
