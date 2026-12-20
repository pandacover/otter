<script lang="ts">
  import {
    Archive,
    ChevronDown,
    ChevronRight,
    Ellipsis,
    Folder,
    FolderPlus,
    PanelLeft,
    Plus,
    Search,
    Settings2,
    SquarePen,
    Pin,
    FolderOpen,
    ListFilter,
  } from 'lucide-svelte'
  import {
    isBusy,
    labels,
    type Project,
    type Thread,
    type Preferences,
    type Snapshot,
    type Action,
  } from './session'
  import logo from '../src-tauri/icons/zero.svg'
  let {
    data,
    prefs = $bindable(),
    active,
    action,
    open,
    start,
    manage,
    project,
  }: {
    data: Snapshot
    prefs: Preferences
    active?: string
    action: (a: Action) => void
    open: (id: string) => void
    start: (project: Project) => void
    manage: (t: Thread) => void
    project: (p: Project) => void
  } = $props()
  let archive = $state(false),
    filter = $state('all'),
    expanded = $state<string[]>([])
  const queued = $derived(new Set(data.queue.map((q) => q.threadId)))
  const paused = $derived(new Set(data.queue.filter((q) => q.paused).map((q) => q.threadId)))
  const live = $derived(data.threads.filter((t) => isBusy(t.status) || queued.has(t.id)))
  const inProgress = $derived(new Set(live.map((t) => t.id)))
  const groups = $derived.by(() => {
    const map = new Map<string, Thread[]>()
    for (const t of data.threads) {
      if (
        inProgress.has(t.id) ||
        !!t.archived !== archive ||
        (filter === 'unread' && !prefs.unread.includes(t.id)) ||
        (filter === 'pinned' && !t.pinned)
      )
        continue
      const key = t.pinned && !archive ? 'pinned' : t.projectId
      if (!map.has(key)) map.set(key, [])
      map.get(key)!.push(t)
    }
    return map
  })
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
  <div class={['row z-flex',{selected:t.id===active}]}>
    <button class="item z-flex z-fill" data-testid="thread-row" data-thread-id={t.id} aria-current={t.id===active?'page':undefined}
      title={t.title} onclick={()=>open(t.id)} oncontextmenu={e=>{e.preventDefault();manage(t)}}>
      <span class={['z-clip z-fill',{unread:prefs.unread.includes(t.id)}]}>{t.title||'New task'}</span>
      <small class={{hot:isBusy(t.status)||prefs.unread.includes(t.id),bad:['failed','partial','needsReview'].includes(t.status)}}>
        {paused.has(t.id)&&!isBusy(t.status)&&t.status!=='needsReview'?'Queue paused':
          (t.status==='completed'||t.status==='idle'?'':labels[t.status]) || (queued.has(t.id)?'Queued':prefs.unread.includes(t.id)?'New':age(t.updated))}
      </small>
    </button>
    <button class="z-icon more" aria-label={'Manage '+t.title} onclick={()=>manage(t)}><Ellipsis size={16}/></button>
  </div>
{/snippet}
<nav aria-label="Workspace">
  <header class="z-flex">
    <img src={logo} width="26" height="26" alt=""/>
    <strong class="z-fill">Zero</strong>
    <button class="z-icon" title={'Hide sidebar · '+prefs.bindings.sidebar} aria-label="Hide sidebar" onclick={()=>action('sidebar')}><PanelLeft size={17}/></button>
  </header>
  <button class="z-row nav" onclick={()=>action('newTask')}><SquarePen size={17}/><span class="z-fill">New task</span><kbd>{prefs.bindings.newTask}</kbd></button>
  <button class="z-row nav" onclick={()=>action('search')}><Search size={17}/><span class="z-fill">Search</span><kbd>{prefs.bindings.search}</kbd></button>
  {#if live.length}
    <div class="section z-flex"><span class="z-fill">Task monitor</span><small>{live.length}</small></div>
    <div class="live">{#each live as t (t.id)}{@render row(t)}{/each}</div>
  {/if}
  <div class="section z-flex"><span class="z-fill">{archive?'Archived':filter==='all'?'Projects':filter==='pinned'?'Pinned tasks':'Unread'}</span>
    <label class="z-icon" title="Filter tasks"><ListFilter size={15}/><select aria-label="Filter tasks" bind:value={filter}>
      <option value="all">All tasks</option><option value="pinned">Pinned tasks</option><option value="unread">Unread</option>
    </select></label>
    <button class="z-icon" aria-label="Open folder" title="Open folder" onclick={()=>action('projects')}><FolderPlus size={16}/></button>
  </div>
  <div class="projects z-fill">
    {#if groups.has('pinned')}
      <div class="heading z-flex"><Pin size={14}/>Pinned</div>
      {#each groups.get('pinned')||[] as t (t.id)}{@render row(t)}{/each}
    {/if}
    {#each data.projects.map(p=>({p,threads:groups.get(p.id)||[],closed:prefs.collapsed.includes(p.id)})) as {p,threads,closed} (p.id)}
      {#if threads.length||(!archive&&filter==='all')}
        <div class="group z-flex">
          <button class="heading z-flex z-fill" title={p.cwd} aria-expanded={!closed} onclick={()=>prefs.collapsed=toggle(prefs.collapsed,p.id)}>
            <span class="symbol"><Folder size={16}/>{#if closed}<ChevronRight size={15}/>{:else}<ChevronDown size={15}/>{/if}</span>
            <span class="z-clip">{p.name}</span>
            {#if p.scratch}<small>Scratch</small>{/if}
          </button>
          <button class="z-icon" aria-label={'Manage project '+p.name} onclick={()=>project(p)}><Ellipsis size={15}/></button>
          <button class="z-icon" aria-label={'Start task in '+p.name} title="New task" onclick={()=>start(p)}><Plus size={16}/></button>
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
      {:else if !data.projects.length}<button class="add z-row" onclick={()=>action('projects')}><FolderOpen size={16}/>Open a folder</button>{/if}
    {/if}
  </div>
  <footer>
    <button class={['z-row nav',{selected:archive}]} onclick={()=>{archive=!archive;filter='all'}}><Archive size={16}/>{archive?'Back to projects':'Archive'}</button>
    <button class="z-row nav" onclick={()=>action('settings')}><Settings2 size={16}/>Settings</button>
  </footer>
</nav>
<style>
  nav { height:100%; display:flex; flex-direction:column; background:var(--panel); padding:0 11px 11px; border-right:1px solid var(--line); user-select:none }
  header { padding:0 1px 0 9px; min-height:61px; gap:9px; margin-bottom:4px }
  strong { font:650 19px var(--display); letter-spacing:-.65px }
  .nav { font-size:14px; min-height:36px; gap:11px; font-weight:500 }
  kbd { font-size:11px; font-weight:400 }
  .section { padding:0 2px 0 10px; margin-top:21px; min-height:30px; color:var(--muted); font-size:12px; font-weight:550; gap:4px }
  .projects,.live { overflow:auto; scrollbar-width:none }
  .live { max-height:24%; flex-shrink:0 }
  .section .z-icon,.group .z-icon { width:28px; min-height:28px; border-radius:6px; }
  label { position:relative; }
  select { position:absolute; inset:0; opacity:0; cursor:pointer; width:100% }
  label:is(:hover,:focus-within),.group:hover { background:var(--hover) }
  .group { margin-top:5px; gap:4px; border-radius:8px; padding-right:2px }
  .heading { font-size:13px; font-weight:550; min-height:32px; gap:9px; padding-left:10px }
  .symbol { display:flex; color:var(--muted) }
  .heading:not(:hover)[aria-expanded=true] .symbol :global(svg:last-child),.heading:is(:hover,[aria-expanded=false]) .symbol :global(svg:first-child) {display:none}
  .row { position:relative; border-radius:8px; gap:0 }
  .item,.extra { padding:7px 10px 7px 35px; text-align:left; line-height:19px; font-size:13px; border-radius:8px; }
  .live .item { padding-left:10px }
  .row:hover,.extra:hover { background:var(--hover) }
  .row.selected, .selected { background:color-mix(in srgb,var(--accent) 9%,transparent) }
  .selected .item { font-weight:550; color:var(--accent) }
  .more { position:absolute; right:2px; opacity:0; width:27px; min-height:26px }
  .row:is(:hover,:focus-within) .more {opacity:1}
  .row:is(:hover,:focus-within) small {visibility:hidden}
  small,.extra,p { font-size:12px; font-weight:400; color:var(--muted); white-space:nowrap }
  .hot,.unread { color:var(--accent); font-weight:600 }
  .bad { color:var(--danger) }
  .extra { display:block; width:100%; }
  p { margin-left:10px }
  .add { color:var(--muted); margin-top:4px }
  footer { padding-top:8px; border-top:1px solid var(--line); margin-top:8px }
  footer .nav { font-size:13px; font-weight:400; min-height:33px }
  nav :focus-visible { outline-offset:-2px }
  @media(max-height:550px){.section{margin-top:6px} header{min-height:46px}}
</style>
