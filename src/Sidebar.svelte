<script lang="ts">
  import ProjectArt from './ProjectArt.svelte'
  import Picker from './Picker.svelte'
  import {
    Archive,
    ChevronDown,
    ChevronRight,
    Ellipsis,
    FolderPlus,
    Plus,
    Settings,
    Pin,
    ListFilter,
    LoaderCircle,
    MessageSquareText,
  } from 'lucide-svelte'
  import {
    isBusy,
    labels,
    threadLabel,
    type Project,
    type Thread,
    type Preferences,
    type Snapshot,
    type Action,
  } from './session'
  let {
    data,
    prefs = $bindable(),
    active,
    action,
    open,
    start,
    manage,
  }: {
    data: Snapshot
    prefs: Preferences
    active?: string
    action: (a: Action) => void
    open: (id: string) => void
    start: (project: Project) => void
    manage: (target: Thread | Project, anchor: HTMLElement, event?: MouseEvent) => void
  } = $props()
  let archive = $state(false),
    filter = $state('all'),
    expanded = $state<string[]>([])
  let revealHidden = $state(false)
  const hidden = $derived(new Set(prefs.hiddenProjects ?? []))
  const hiddenProjects = $derived(data.projects.filter(p=>hidden.has(p.id)))
  const queued = $derived(new Set(data.queue.map((q) => q.threadId)))
  const paused = $derived(new Set(data.queue.filter((q) => q.paused).map((q) => q.threadId)))
  const inProgress = $derived(new Set(data.threads.filter(t=>isBusy(t.status)||queued.has(t.id)).map(t=>t.id)))
  const groups = $derived.by(() => {
    const map = new Map<string, Thread[]>()
    for (const t of data.threads) {
      if (
        hidden.has(t.projectId) || !!t.archived !== archive ||
        (filter === 'unread' && !prefs.unread.includes(t.id)) ||
        (filter === 'pinned' && !t.pinned)
      )
        continue
      const key = t.pinned && !archive ? 'pinned' : t.projectId
      if (!map.has(key)) map.set(key, [])
      map.get(key)!.push(t)
    }
    for (const rows of map.values()) {
      rows.sort((a,b)=>Number(inProgress.has(b.id))-Number(inProgress.has(a.id)))
    }
    return map
  })
  const projects = $derived(new Map(data.projects.map(p=>[p.id,p])))
  function detail(t:Thread) {
    if (t.status === 'needsReview' || t.status === 'waiting') return labels[t.status]
    if (paused.has(t.id) && !isBusy(t.status)) return 'Queue paused'
    if (isBusy(t.status) || t.status==='failed' || t.status==='partial') return labels[t.status]
    if (queued.has(t.id)) return 'Queued'
    if (t.draftLabel || t.draft || t.attachments.length) return 'Draft'
    if (t.status === 'stopped') return 'Stopped'
    return t.preview?.replace(/[*#_>]+/g,'').replace(/\s+/g,' ').trim() || t.model || (t.status==='idle'?'Local workspace':'Completed')
  }
  function toggle(ids: string[], id: string) {
    return ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]
  }
  function age(updated: number) {
    if (!updated) return ''
    const m = Math.floor((Date.now() - updated) / 60000)
    return m < 1
      ? 'now'
      : m < 60
        ? m + 'm'
        : m < 1440
          ? Math.floor(m / 60) + 'h'
          : m < 10080
            ? Math.floor(m / 1440) + 'd'
            : new Date(updated).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
  }
</script>
{#snippet row(t:Thread)}
  {const attention = $derived(t.status==='waiting'||t.status==='needsReview')}
  <div class={['row',{selected:t.id===active, compact:prefs.density==='compact'&&!attention&&!isBusy(t.status)&&!queued.has(t.id)}]}>
    <button class="item" data-testid="thread-row" data-thread-id={t.id} aria-current={t.id===active?'page':undefined}
      title={threadLabel(t)} onclick={()=>open(t.id)} oncontextmenu={e=>{e.preventDefault();manage(t,e.currentTarget,e)}}>
      <span class="z-flex">
        <span class={['z-clip z-fill',{unread:prefs.unread.includes(t.id)}]}>{threadLabel(t)}</span>
        <small class="age">{prefs.unread.includes(t.id)?'New':age(t.updated)}</small>
      </span>
      <small class={['meta','z-flex',{attention,bad:['failed','partial'].includes(t.status)}]}>
        {#if isBusy(t.status)&&!attention}<LoaderCircle class="busy" size={13}/>
        {:else if attention}<MessageSquareText size={13}/>{/if}
        {#if t.pinned && !archive}<span class="project-name z-clip">{projects.get(t.projectId)?.name}</span>{/if}
        <span class="z-clip z-fill">{detail(t)}</span>
      </small>
    </button>
    <button class="z-icon more" aria-label={'Manage '+threadLabel(t)} aria-haspopup="menu" onclick={e=>manage(t,e.currentTarget)}><Ellipsis size={15}/></button>
  </div>
{/snippet}
<nav aria-label="Workspace">
  <div class="section z-flex">
    <span class="z-fill">{archive?'Archived':filter==='all'?'Projects':filter==='pinned'?'Pinned tasks':'Unread'}</span>
    <Picker label="Filter tasks" variant="icon" value={filter} onchange={v=>filter=v}
      options={[{value:'all',label:'All tasks'}, {value:'pinned',label:'Pinned tasks'}, {value:'unread',label:'Unread'}]}>
      <ListFilter size={15}/>
    </Picker>
    {#if !archive}
      <button class="z-icon" aria-label="Open folder" title={'Add project · '+prefs.bindings.projects} onclick={()=>action('projects')}><FolderPlus size={16}/></button>
    {/if}
  </div>
  <div class="projects z-fill">
    {#if groups.has('pinned')}
      <div class="heading z-flex"><Pin size={14}/>Pinned</div>
      {#each groups.get('pinned')||[] as t (t.id)}{@render row(t)}{/each}
    {/if}
    {#each data.projects.filter(p=>!hidden.has(p.id)).map(p=>({p,threads:groups.get(p.id)||[],closed:prefs.collapsed.includes(p.id)})) as {p,threads,closed} (p.id)}
      {#if threads.length||(!archive&&filter==='all')}
        <div class="group z-flex">
          <button class="heading z-flex z-fill" title={p.cwd} oncontextmenu={e=>{e.preventDefault();manage(p,e.currentTarget,e)}} aria-expanded={!closed} onclick={()=>prefs.collapsed=toggle(prefs.collapsed,p.id)}>
            <ProjectArt name={p.name} cwd={p.cwd}/>
            <span class="z-clip">{p.name}</span>
            {#if p.scratch}<small>Scratch</small>{/if}
            {#if closed && threads.some(t=>inProgress.has(t.id))}<small class="attention">{threads.filter(t=>inProgress.has(t.id)).length} active</small>{/if}
            {#if closed}<ChevronRight size={13}/>{:else}<ChevronDown size={13}/>{/if}
          </button>
          <button class="z-icon" aria-label={'Manage project '+p.name} aria-haspopup="menu" onclick={e=>manage(p,e.currentTarget)}><Ellipsis size={15}/></button>
          {#if !archive}
            <button class="z-icon create" aria-label={'Start task in '+p.name} title={'New task in '+p.name+' · '+prefs.bindings.newTask} onclick={()=>{filter='all';start(p)}}><Plus size={16}/></button>
          {/if}
        </div>
        {#if !closed}
          {#each threads as t,i (t.id)}
            {#if i<8||expanded.includes(p.id)||t.id===active}{@render row(t)}{/if}
          {/each}
          {#if threads.length>8}<button class="extra" onclick={()=>expanded=toggle(expanded,p.id)}>{expanded.includes(p.id)?'Show less':'Show all '+threads.length}</button>{/if}
        {/if}
      {/if}
    {/each}
    {#if !groups.size}
      {#if archive||filter!=='all'}<p>No matching tasks</p>
      {:else if !data.projects.length}<p>Open a folder to start a project.</p>{/if}
    {/if}
    {#if hiddenProjects.length && !archive}
      <button class="extra" aria-expanded={revealHidden} onclick={()=>revealHidden=!revealHidden}>Hidden projects ({hiddenProjects.length})</button>
      {#if revealHidden}
        {#each hiddenProjects as p (p.id)}
          <button class="z-row" title={p.cwd} onclick={()=>prefs.hiddenProjects=toggle(prefs.hiddenProjects??[],p.id)}>
            <ProjectArt name={p.name} cwd={p.cwd}/><span class="z-fill z-clip">{p.name}</span>Show
          </button>
        {/each}
      {/if}
    {/if}
  </div>
  <footer class="z-flex">
    <button class="account z-fill z-flex" title="Settings" aria-label="Settings" onclick={()=>action('settings')}>
      <span class="avatar">{data.account?.slice(0,1).toUpperCase()||'Z'}</span>
      <span class="z-fill z-clip">{data.account?.split('@')[0]||'Zero'}<small class="z-clip">{data.account||'Connect Codex'}</small></span>
      <Settings size={15}/>
    </button>
    <button class={['z-icon',{selected:archive}]} aria-label={archive?'Back to projects':'Archive'} title={archive?'Back to projects':'Archive'} onclick={()=>{archive=!archive;filter='all'}}><Archive size={15}/></button>
  </footer>
</nav>
<style>
  nav {height:100%;display:flex;flex-direction:column;padding:0 9px 8px;user-select:none;font-size:13px; background:var(--panel)}
  .section {margin:4px 1px 3px 9px;font-size:13px;font-weight:550;gap:0;min-height:28px}
  .projects {overflow:auto;scrollbar-width:thin;scrollbar-gutter:stable;margin-right:-7px}
  .group {gap:0; margin-top:12px}
  .group:first-child {margin-top:0}
  .group:not(:hover,:focus-within) .z-icon:not(.create,[aria-expanded=true]) {opacity:0}
  .heading {padding:6px 9px; font-size:13px; font-weight:550; gap:8px; border-radius:6px}
  .heading :global(svg:first-child) {width:21px; height:21px; flex:none; border-radius:5px}
  .heading :global(.lucide-chevron-down),.heading :global(.lucide-chevron-right) {color:var(--muted)}
  .row {position:relative;border-radius:6px;margin-bottom:1px}
  .item,.extra {display:block;width:100%;text-align:left; padding:7px 9px;border-radius:6px;line-height:18px}
  .group ~ .row .item {padding-left:21px}
  .compact .meta {display:none}
  .compact .item {padding-block:5px}
  .row:hover,.extra:hover,.heading:hover,.account:hover {background:var(--hover)}
  .selected {background:var(--selected)}
  .selected .item,.unread {font-weight:550}
  small,.extra,p {font-size:12px; color:var(--muted); font-weight:400}
  .age {font-variant-numeric:tabular-nums;white-space:nowrap}
  .meta {margin-top:3px; gap:5px;line-height:16px}
  .meta :global(svg) {opacity:.75}
  .attention,.unread+.age {color:var(--accent)}
  .bad {color:var(--danger)}
  .project-name {max-width:45%;padding-right:6px;border-right:1px solid var(--edge)}
  .more {position:absolute;right:3px;top:2px;opacity:0}
  .row:is(:hover,:focus-within) .more,.more:global([aria-expanded=true]) {opacity:1}
  .row:is(:hover,:focus-within,:has(.more:global([aria-expanded=true]))) .age {visibility:hidden;min-width:24px}
  .meta :global(.busy) {animation:turn 1.5s linear infinite;color:var(--accent)}
  @keyframes turn {to{transform:rotate(360deg)}}
  p {margin-left:9px}
  footer {padding-top:7px;gap:1px;border-top:1px solid var(--line);margin-top:6px}
  .account {border-radius:6px;text-align:left;padding:5px 7px;font-weight:500}
  .avatar {display:grid;place-items:center;background:#323655;color:white;border-radius:6px;width:29px;height:29px;font-weight:600}
  .account small {display:block;font-size:11px}
  .account :global(svg) {color:var(--muted)}
  nav :focus-visible {outline-offset:-2px}
  @media(max-height:650px){.section{margin-top:4px}}
</style>
