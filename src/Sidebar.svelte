<script lang="ts">
  import { onMount, tick } from 'svelte'
  import {
    Archive, Check, CircleAlert, CircleCheck, CircleDashed, CircleHelp, Folder,
    FolderPlus, ListFilter, Monitor, Pin, Plus, Search, Settings, ShieldAlert, SquarePen, X,
  } from 'lucide-svelte'
  import ProjectArt from './ProjectArt.svelte'
  import Palette from './Palette.svelte'
  import Flyout from './Flyout.svelte'
  import { call } from './bridge'
  import { isBusy, matchKey, reason, threadLabel, type Project, type Thread, type Preferences, type Snapshot, type Action, type Hit } from './session'

  let { data, prefs = $bindable(), active, action, open, start, manage, refresh, notify }: {
    data: Snapshot
    prefs: Preferences
    active?: string
    refresh?: () => void
    notify?: (message:string) => void
    action: (a: Action) => void
    open: (id: string, seq?: number) => void
    start: (project: Project) => void
    manage: (target: Thread | Project, anchor: HTMLElement, event?: MouseEvent) => void
  } = $props()

  let now = $state(Date.now())
  onMount(() => {
    const timer = setInterval(()=>now=Date.now(),60000)
    return ()=>clearInterval(timer)
  })
  function age(updated:number) {
    const m = Math.max(0,Math.floor((now-updated)/60000))
    return !updated ? '' : m<1 ? 'now' : m<60 ? m+'m' : m<1440 ? Math.floor(m/60)+'h'
      : m<10080 ? Math.floor(m/1440)+'d' : Math.floor(m/10080)+'w'
  }

  let archive = $state(false)
  let choosing = $state(false)
  let scope = $state<string[]>([])
  let picker = $state<HTMLElement>()
  let filter = $state('')
  let search:HTMLInputElement
  let list:HTMLDivElement
  let input = $state('')
  let focused = $state(false)
  let selected = $state(-1)
  let recent = $state<string[]>([])
  let hits = $state.raw<Hit[]>([])
  let pending = $state(false)
  let failed = $state(false)
  const query = $derived(input.trim())
  const historyVisible = $derived(focused && !query && recent.length>0)
  const projects = $derived(new Map(data.projects.map(p=>[p.id,p])))
  const single = $derived(data.projects.length===1 ? data.projects[0] : undefined)
  const scoped = $derived(data.projects.filter(p=>scope.includes(p.id)))
  const choices = $derived(data.projects.filter(p=>p.name.toLowerCase().includes(filter.trim().toLowerCase())))
  const threads = $derived(data.threads.filter(t=>!scoped.length || scope.includes(t.projectId)))
  const matches = $derived.by(()=>{
    const byThread = new Map<string,Hit>()
    for (const hit of hits) if (hit.threadId && !byThread.has(hit.threadId)) byThread.set(hit.threadId,hit)
    return byThread
  })
  const rows = $derived.by(()=>{
    if (!query) return threads.filter(t=>!!t.archived===archive)
    const lowercase = query.toLowerCase()
    return threads.filter(t=>matches.has(t.id) || threadLabel(t).toLowerCase().includes(lowercase))
  })
  const resultCount = $derived(historyVisible ? recent.length : query ? rows.length : 0)

  $effect(()=>{
    const q = query
    if (list) list.scrollTop=0
    selected = q ? 0 : -1
    hits = []
    failed = false
    pending = !!q
    if (!q) return
    let stale=false
    const timer=setTimeout(()=>{
      void call<Hit[]>('session','search',{query:q})
        .then(results=>{if(!stale) hits=results})
        .catch(()=>{if(!stale) failed=true})
        .finally(()=>{if(!stale) pending=false})
    },120)
    return ()=>{stale=true;clearTimeout(timer)}
  })
  function clear() {
    input=''
    search.focus()
  }
  function useQuery(value:string) {
    input=value
    search.focus()
  }
  function visit(t:Thread) {
    const seq = matches.get(t.id)?.seq
    if (query) {
      archive=!!t.archived
      recent = [query,...recent.filter(q=>q!==query)].slice(0,10)
      input=''
    }
    focused=false
    open(t.id,seq)
  }
  function navigate(e:KeyboardEvent) {
    if(e.isComposing) return
    if(e.key==='Escape') {
      e.preventDefault()
      e.stopPropagation()
      if(query) clear()
      else search.blur()
      return
    }
    if (!resultCount) return
    if(e.key==='Enter' && selected>=0 && selected<resultCount) {
      e.preventDefault()
      if(historyVisible) useQuery(recent[selected])
      else visit(rows[selected])
    } else if(e.key==='ArrowDown'||e.key==='ArrowUp') {
      e.preventDefault()
      selected=selected<0 ? (e.key==='ArrowUp'?resultCount-1:0)
        : (selected+(e.key==='ArrowUp'?-1:1)+resultCount)%resultCount
      list.querySelectorAll('button[data-result]')[selected]?.scrollIntoView?.({block:'nearest'})
    }
  }
  function selectScope(id?:string,multiple=false) {
    scope = !id ? [] : !multiple ? [id] : scope.includes(id) ? scope.filter(k=>k!==id) : [...scope,id]
    if (!multiple) picker=undefined
    archive=false
  }
  function projectMenu(p:Project,event:MouseEvent,anchor:HTMLElement) {
    event.preventDefault()
    const button=picker
    picker=undefined
    if (button) void tick().then(()=>manage(p,button,event))
    else manage(p,anchor,event)
  }
  function shortcut(event:KeyboardEvent) {
    if (event.isComposing || event.defaultPrevented || document.querySelector('dialog[open],.flyout')) return
    const mod = event.ctrlKey && !event.altKey && !event.metaKey
    if (mod && !event.shiftKey && /^[1-9]$/.test(event.key)) {
      const thread=rows[Number(event.key)-1]
      if (!thread || historyVisible) return
      event.preventDefault()
      if (!event.repeat) visit(thread)
    } else if (mod && event.shiftKey && event.code==='KeyP' && refresh) {
      const thread=data.threads.find(t=>t.id===active)
      if(!thread) return
      event.preventDefault()
      if(!event.repeat) void call('session','update',{threadId:thread.id,pinned:!thread.pinned})
        .then(()=>refresh?.()).catch(err=>notify?.(reason(err)))
    } else if (data.projects.length && (matchKey(event,prefs.bindings.newTask) ||
        (mod && event.shiftKey && ['KeyO','KeyN'].includes(event.code)))) {
      event.preventDefault()
      if(!event.repeat) newThread(event.shiftKey && event.code==='KeyN')
    }
  }
  function newThread(shiftKey:boolean) {
    const current = projects.get(data.threads.find(t=>t.id===active)?.projectId??'')
    const p = (shiftKey && current) || (scoped.length===1 && scoped[0]) || single
    archive=false
    input=''
    if (p) start(p)
    else choosing=true
  }
  function status(t:Thread) {
    if (t.status==='waiting') return data.requests.some(r=>r.threadId===t.id && /requestUserInput/i.test(r.method))
      ? {label:'Input',icon:CircleHelp,tone:'input'} : {label:'Approval',icon:ShieldAlert,tone:'warning'}
    if (isBusy(t.status)) return {label:t.status==='starting'?'Setting up':'Working',icon:CircleDashed,tone:'working'}
    if (t.status==='failed'||t.status==='partial'||t.status==='needsReview') return {label:'Failed',icon:CircleAlert,tone:'error'}
    if (prefs.unread.includes(t.id)) return {label:'Done',icon:CircleCheck,tone:'done'}
  }
</script>

<svelte:document onkeydown={shortcut}/>
<nav aria-label="Threads">
  <header>
    <div class="search">
      <Search size={16}/>
      <input bind:this={search} bind:value={input} aria-label="Search threads" placeholder="Search" dir="auto"
        role="combobox" aria-autocomplete="list" aria-expanded={resultCount>0}
        aria-controls="sidebar-thread-search-results" aria-activedescendant={resultCount>selected&&selected>=0?'result-'+selected:undefined}
        onfocus={()=>focused=true} onblur={()=>focused=false} onkeydown={navigate}/>
      {#if query}<button aria-label="Clear thread search" onclick={clear}><X size={12}/></button>{/if}
    </div>
    {#if data.projects.length}
      <button class="icon" title="Projects" aria-label="Projects" aria-haspopup="menu"
        onclick={e=>{filter='';picker=picker?undefined:e.currentTarget}}>
        {#if scoped.length===1}<ProjectArt name={scoped[0].name} cwd={scoped[0].cwd}/>{:else}<ListFilter size={16}/>{/if}
      </button>
      {#if picker}
        <Flyout anchor={picker} label="Projects" width={280} close={()=>picker=undefined}>
          <div class="project-search"><Search size={15}/><input data-focus aria-label="Search projects" placeholder="Search projects..." bind:value={filter}
            onkeydown={e=>{if(e.key==='Enter'&&!e.isComposing&&choices[0]) selectScope(choices[0].id)}}/></div>
          {#if !filter}
            <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>{picker=undefined;action('projects')}}><FolderPlus size={16}/>Add project</button>
            <hr class="z-rule"/>
            <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>selectScope()}><Folder size={16}/><span class="z-fill">All projects</span>{#if !scoped.length}<Check size={14}/>{/if}</button>
          {/if}
          {#each choices as p (p.id)}
            <div class="choice">
              <button class="z-row z-fill" role="menuitem" tabindex="-1" title={p.cwd}
                onclick={e=>selectScope(p.id,e.ctrlKey||e.metaKey||e.shiftKey)}
                oncontextmenu={e=>projectMenu(p,e,e.currentTarget)}>
                <ProjectArt name={p.name} cwd={p.cwd}/><span class="z-clip z-fill">{p.name}</span>
                {#if p.pinned}<Pin size={12}/>{/if}{#if scope.includes(p.id)}<Check size={14}/>{/if}
              </button>
              <button role="menuitem" tabindex="-1" class="icon" aria-label={'Project settings for '+p.name} onclick={e=>projectMenu(p,e,e.currentTarget)}><Settings size={14}/></button>
            </div>
          {:else}<p>No matching projects.</p>{/each}
        </Flyout>
      {/if}
    {/if}
    <button class="icon" aria-label="New thread" title={'New thread ('+prefs.bindings.newTask+')'+(single?'':'\nNew thread in current project: Shift+click (Ctrl+Shift+N)')} disabled={!data.projects.length} onclick={e=>newThread(e.shiftKey)}><SquarePen size={16}/></button>
  </header>
  {#if scoped.length && rows.length}
    <button class="scope" aria-label="Show all projects" title="Show all projects" onclick={()=>selectScope()}>
      <ListFilter size={14}/><span class="z-clip">{scoped.map(p=>p.name).join(', ')}</span><X size={12}/>
    </button>
  {/if}
  <div class="threads" bind:this={list} aria-label={historyVisible?'Recent searches':query?'Search results':'Threads'} id="sidebar-thread-search-results" role={query||historyVisible?'listbox':'list'}>
    {#if historyVisible}
      {#each recent as q,i}
        <button class="z-row" id={'result-'+i} data-result role="option" aria-selected={selected===i} onpointermove={()=>selected=i} onpointerdown={e=>e.preventDefault()} onclick={()=>useQuery(q)}><Search size={14}/><span class="z-clip">{q}</span></button>
      {/each}
      <button class="history" onpointerdown={e=>e.preventDefault()} onclick={()=>recent=[]}>Clear search history</button>
    {:else}
    {#each rows as t,i (t.id)}
      {const p = $derived(projects.get(t.projectId))}
      {const state = $derived(status(t))}
      {const excerpt = $derived(matches.get(t.id)?.text)}
      <div class="item" role="presentation">
        <button class={['thread',{current:active===t.id}]} data-testid="thread-row" data-thread-id={t.id}
          data-result={query?true:undefined} id={query?'result-'+i:undefined} role={query?'option':undefined}
          aria-selected={query?selected===i:undefined} aria-current={active===t.id?'page':undefined}
          onpointermove={()=>{if(query)selected=i}}
          title={threadLabel(t)} onclick={()=>visit(t)} oncontextmenu={e=>{e.preventDefault();manage(t,e.currentTarget,e)}}
          onkeydown={e=>{
            if(e.key==='ArrowDown'||e.key==='ArrowUp'){
              e.preventDefault()
              list.querySelectorAll<HTMLButtonElement>('.thread')[i+(e.key==='ArrowDown'?1:-1)]?.focus()
            }
          }}>
          <span class="top">
            {#if t.draft || t.draftLabel || t.attachments.length}<SquarePen size={13} aria-label="Unsent draft"/>{/if}
            {#if p}<ProjectArt name={p.name} cwd={p.cwd}/>{/if}
            {#if t.pinned}<Pin size={12} aria-label="Pinned"/>{/if}
            <span class="z-fill z-clip" dir="auto">{p?.name}</span>
            {#if state}<span class={'status '+state.tone}><state.icon size={14}/>{state.label}</span>
            {:else}<span>{age(t.updated)}</span>{/if}
          </span>
          <span class="title z-clip" dir="auto">{threadLabel(t)}</span>
          {#if excerpt}<span class="excerpt z-clip">{excerpt}</span>{/if}
          <span class="meta">
            <Monitor size={14}/>Local
            <span class="z-fill"></span>
            {#if t.archived}<Archive size={13} aria-label="Archived"/>{/if}
            {#if t.nativeId || t.model}
              <svg width="14" height="14" viewBox="100 100 411 411" fill="currentColor" aria-label="Codex">
                <path fill-rule="evenodd" clip-rule="evenodd" d="M252.794 108.802C289.191 99.0484 326.265 110.305 351.148 135.135C385.113 126.072 422.85 134.862 449.492 161.505C476.136 188.149 484.925 225.888 475.862 259.85V259.854C500.696 284.735 511.95 321.81 502.198 358.207C492.447 394.602 464.161 421.084 430.215 430.217C421.083 464.162 394.603 492.448 358.206 502.199C321.812 511.951 284.734 500.693 259.852 475.864C225.887 484.927 188.15 476.137 161.507 449.495C134.864 422.851 126.073 385.111 135.136 351.149C110.304 326.266 99.0496 289.192 108.801 252.795C118.552 216.4 146.84 189.918 180.784 180.785C189.917 146.841 216.396 118.553 252.794 108.802ZM374.292 407.145C374.292 411.271 372.092 415.086 368.517 417.148L283.723 466.102C302.487 480.585 327.555 486.459 352.217 479.852C386.997 470.532 410.068 439.312 410.555 405.006V317.717C410.555 315.08 409.125 312.621 406.843 311.303L374.292 292.509V407.145ZM251.868 415.897C248.296 417.959 243.893 417.959 240.317 415.897L155.526 366.942C152.366 390.436 159.811 415.08 177.866 433.136H177.863C203.325 458.594 241.896 462.962 271.85 446.232L347.449 402.586C349.735 401.268 351.148 398.8 351.148 396.163V358.579L251.868 415.897ZM368.602 220.628C366.319 219.309 363.474 219.318 361.191 220.637L328.641 239.431L427.921 296.749C431.496 298.811 433.697 302.627 433.697 306.752V404.661C455.622 395.654 473.244 376.881 479.851 352.218C489.169 317.442 473.668 281.85 444.201 264.274L368.602 220.628ZM177.303 206.34C155.377 215.348 137.756 234.122 131.148 258.783C121.832 293.561 137.331 329.153 166.799 346.727L242.398 390.373C244.68 391.692 247.525 391.684 249.807 390.366L282.357 371.572L183.078 314.253C179.504 312.189 177.303 308.375 177.303 304.251V206.34ZM259.849 279.145V331.858L305.5 358.213L351.15 331.858V279.145L305.5 252.789L259.849 279.145ZM327.276 144.9C308.512 130.418 283.445 124.543 258.782 131.15C224.002 140.471 200.931 171.691 200.445 205.995V293.286C200.445 295.923 201.875 298.381 204.158 299.7L236.707 318.493V203.856C236.707 199.731 238.909 195.916 242.483 193.853L327.276 144.9ZM433.137 177.867C407.675 152.407 369.103 148.038 339.149 164.769L263.55 208.415C261.265 209.734 259.852 212.202 259.852 214.838V252.423L359.132 195.105C362.703 193.041 367.108 193.041 370.682 195.105L455.473 244.06C458.635 220.567 451.189 195.922 433.135 177.867H433.137Z"/>
              </svg>
            {/if}
          </span>
        </button>
      </div>
    {:else}
      <div class="empty" role="status">
        {#if query}{pending?'Searching thread messages…':failed?"Couldn't search thread messages":'No threads found'}
        {:else if !data.projects.length}
          No projects yet
          <button onclick={()=>action('projects')}><Plus size={12}/>Add project</button>
        {:else if scoped.length}
          {scoped.length>1?'No threads in these projects yet':'No threads in '+scoped[0].name+' yet'}
          <button onclick={()=>selectScope()}>Show all projects</button>
        {:else}{archive?'No archived threads':'No threads yet'}{/if}
      </div>
    {/each}
    {/if}
  </div>
  <footer>
    <button class="icon" title="Settings" aria-label="Settings" onclick={()=>action('settings')}><Settings size={16}/></button>
    {#if archive || data.threads.some(t=>t.archived)}
      <button class="icon" aria-label={archive?'Back':'Archived threads'} title={archive?'Back':'Archived threads'} aria-pressed={archive} onclick={()=>{archive=!archive;input=''}}><Archive size={16}/></button>
    {/if}
  </footer>
</nav>
{#if choosing}
  <Palette {data} {open} {active} projectsOnly commands={[]} close={()=>choosing=false}
    choose={id=>{const p=projects.get(id);if(p)start(p)}}/>
{/if}
<style>
  nav {height:100%;display:flex;flex-direction:column;background:var(--sidebar,var(--panel));color:var(--sidebar-foreground,var(--text));font-size:.875rem;user-select:none;--over:var(--sidebar-row-hover,var(--hover));--dim:var(--secondary-label,var(--muted))}
  nav :global(svg){flex:none}
  header,footer,.choice,.top,.meta,.status,.search,.project-search,.scope,.empty button {display:flex;align-items:center}
  header,footer {padding:.5rem;gap:.25rem;flex:none}
  header {color:var(--sidebar-muted-foreground,var(--muted))}
  .search,.project-search {min-width:0;flex:1;gap:.5rem;height:2rem;padding:0 .5rem;border-radius:.375rem}
  .project-search {border-bottom:1px solid var(--line);height:2.5rem}
  input {border:none;outline:none;min-width:0;background:transparent;font:inherit;color:inherit;flex:1;padding:0}
  input::placeholder {color:inherit}
  .icon,.search button {display:grid;place-items:center;width:1.75rem;height:1.75rem;border-radius:.375rem;flex:none}
  .search button {width:1rem;height:1rem}
  .search:hover,.search:focus-within,.icon:hover,.thread:hover,.scope:hover,.history:hover,button[aria-selected=true],.icon[aria-pressed=true] {background:var(--over);color:var(--text)}
  .search:focus-within {box-shadow:inset 0 0 0 1px var(--edge)}
  .scope,.empty button {align-self:flex-start;max-width:calc(100% - 2rem);gap:.375rem;padding:.25rem .625rem;margin:0 1rem;border:1px solid var(--line);border-radius:.375rem;font-size:.75rem;color:var(--muted)}
  .threads {overflow:auto;min-height:0;flex:1;scrollbar-width:thin;padding:.5rem}
  .item {padding:.125rem 0;margin-bottom:1px;content-visibility:auto;contain-intrinsic-size:auto 4.875rem}
  .thread {text-align:left;width:100%;display:block;padding:var(--sidebar-content-inset,.5rem) var(--sidebar-row-content-inset,.625rem);border-radius:.375rem}
  .thread.current {background:var(--sidebar-row-active,var(--selected))}
  :global([data-theme=light]) .current {box-shadow:inset 0 0 0 1px var(--sidebar-border,var(--line))}
  .thread:focus-visible {outline-offset:-2px}
  .top,.meta,.excerpt {font-size:.75rem;color:var(--dim);gap:.375rem;font-variant-numeric:tabular-nums}
  .top {height:1.25rem}
  .title {display:block;font-size:.875rem;line-height:1.25rem;margin-top:.25rem;font-weight:500}
  .meta {height:1rem;margin-top:.125rem}
  .excerpt {display:block}
  .status {font-weight:500;gap:.25rem}
  .working {color:var(--info-foreground,var(--accent))}
  .input {color:#6366f1}
  .warning {color:var(--warning-foreground,#c17c00)}
  .done {color:var(--success-foreground,#16a374)}
  .error {color:var(--error-foreground,var(--danger))}
  .empty,p,.history {display:flex;flex-direction:column;align-items:center;text-align:center;font-size:.75rem;gap:.5rem;color:var(--muted);padding:1.5rem .5rem}
  .empty button {align-self:center}
  .history {padding:.375rem .5rem;border-radius:.375rem}
  footer .icon {width:2rem;height:2rem}
</style>
