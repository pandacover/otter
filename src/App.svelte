<script lang="ts">
  import './zero.css'
  import { onMount, tick, untrack } from 'svelte'
  import {
    Activity,
    ArrowLeft, ArrowRight, Plus, MessageSquareDashed,
    Bot,
    CalendarClock,
    ChevronDown,
    GitCompare,
    PanelLeft,
    Search,
    PanelsTopLeft,
    RefreshCw,
    SquarePen,
    X,
  } from 'lucide-svelte'
  import { call, on } from './bridge'
  import {
    captions,
    draftPreview,
    isBusy,
    labels,
    matchKey,
    preferences,
    reason,
    type Action,
    type Message,
    type Project,
    type SessionEvent,
    type Thread,
  } from './session'
  import { Workspace } from './workspace.svelte'
  import { editor, editors } from './editor.svelte'
  import Composer from './Composer.svelte'
  import Timeline from './Timeline.svelte'
  import Rewind from './timeline/Rewind.svelte'
  import { positions } from './timeline/history'
  import Agents from './Agents.svelte'
  import ThreadCard from './ThreadCard.svelte'
  import { isTauri } from '@tauri-apps/api/core'
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import WindowControls from './WindowControls.svelte'
  import Sidebar from './Sidebar.svelte'
  import Palette from './Palette.svelte'
  import Modal from './Modal.svelte'
  import Manage from './Manage.svelte'
  import Settings from './Settings.svelte'
  import { SvelteMap } from 'svelte/reactivity'
  import ActivityPanel from './ActivityPanel.svelte'

  type Overlay = 'search' | 'settings' | 'manage' | 'close'
  type Panel = 'agents' | 'activity' | 'changes' | 'visual' | 'automation'
  type WindowEvent = { kind: 'focus' | 'close'; threadId?: string; busy?: boolean }
  let selectedAgent = $state<string>()
  const panels = [
    { id: 'agents', name: 'Subagents', icon: Bot },
    { id: 'activity', name: 'Activity', icon: Activity },
    { id: 'changes', name: 'Changes and files', icon: GitCompare },
    { id: 'visual', name: 'Preview and capture', icon: PanelsTopLeft },
    { id: 'automation', name: 'Automation', icon: CalendarClock },
  ] as const
  let prefs = $state(preferences())
  let overlay = $state<Overlay>(),
    panel = $state<Panel>(),
    target = $state.raw<Thread | Project>(),
    anchor = $state<HTMLElement>(),
    point = $state<{x:number; y:number}>()
  let titleButton = $state<HTMLButtonElement>()
  let scriptRequest = $state<{threadId:string}>()
  let width = $state(window.innerWidth),
    smallNav = $state(false),
    drawer = $state<HTMLElement>(),
    nav = $state<HTMLElement>()
  let dark = $state(window.matchMedia('(prefers-color-scheme: dark)').matches)
  let html = $state.raw<{source:string}>(),
    loginId = $state('')
  let composer: Composer,
    previousFocus: HTMLElement | null = null
  let toast = $state(''),
    timer: number | undefined
  let connectOnOpen = $state(false)
  let creating = $state(false),
    dialogError = $state(''),
    closing = $state(false)
  let initializing = $state(true)
  let unbound = $state(false),
    workRunning = $state(false)
  const workspace = new Workspace(
    untrack(() => prefs),
    notify,
  )
  const data = $derived(workspace.data)
  const thread = $derived(workspace.thread)
  // Draft saves are debounced. Include the live draft even before the next snapshot.
  const localDrafts = new SvelteMap<string,string>()
  const placeholders = $derived(new Set(data.threads.filter(t =>
    t.placeholder && !(localDrafts.get(t.id) ?? (t.draft || t.attachments.length)) &&
    !data.queue.some(q => q.threadId === t.id)
  ).map(t=>t.id)))
  const navigation = $derived({...data, threads:data.threads
    .filter(t=>!placeholders.has(t.id))
    .map(t=>{
      if (t.status!=='idle') return t
      const draftLabel = localDrafts.get(t.id) ?? draftPreview(t.draft,t.attachments)
      return draftLabel ? {...t, draftLabel} : t
    })})
  const project = $derived(data.projects.find((p) => p.id === thread?.projectId))
  const busy = $derived(!!thread && isBusy(thread.status))
  let checkpoint = $state<{threadId:string; cwd:string; id?:number; file?:{path:string; line?:number}; reference?:string}>()
  const activeFolder = $derived(thread?.cwd)
  const finishedRun = $derived(busy ? undefined : thread?.runId)
  let branch = $state('')
  let branchFolder = ''
  $effect(() => {
    const cwd = activeFolder
    void finishedRun
    if (!cwd) return
    if (busy && branchFolder===cwd) return
    if (branchFolder!==cwd) {
      branch = ''
      branchFolder = ''
    }
    let current = true
    void call<string>('git','branch',{cwd}).then(value => {
      if (current && typeof value === 'string') {
        branchFolder = cwd
        branch = value
      }
    }).catch(() => { if (current) branch = '' }) // Plain folders do not have a branch.
    return () => { current = false }
  })
  const panelWidth = $derived(prefs.width || Math.round(Math.max(364,Math.min(660,width*.34))))
  const narrow = $derived(width < 768)
  const showNav = $derived(narrow ? smallNav : prefs.sidebar)
  let draggingWidth = $state<number>()
  const sidebarMax = $derived(Math.max(208, width - (narrow ? 48 : 640)))
  const sidebarWidth = $derived(Math.max(208, Math.min(sidebarMax, draggingWidth ?? prefs.sidebarWidth)))
  function saveWidth() {
    if (draggingWidth !== undefined) prefs.sidebarWidth = sidebarWidth
    draggingWidth = undefined
  }
  const floating = $derived((narrow || width - (showNav ? sidebarWidth : 0) < panelWidth + 460))
  const origin = $derived(data.threads.find((t) => t.id === thread?.parentId))
  const outbox = new SvelteMap<string, Message>()
  const outgoing = $derived(thread && outbox.get(thread.id))
  const home = $derived(!thread || (thread.status === 'idle' && !workspace.jump && !outgoing))
  const selected = $derived(panels.find((p) => p.id === panel))
  const props = $derived.by(() => {
    const threadId = thread?.id || ''
    return {
      threadId,
      cwd: thread?.cwd || '',
      busy,
      notify,
      compose(text: string) {
        if (threadId !== workspace.active) {
          notify('Return to the original task to attach this context.')
          return
        }
        composer.compose(text)
        if (floating) {
          panel = undefined
          html = undefined
          focusComposer()
        }
      },
      async attach(path: string) {
        if (threadId !== workspace.active)
          throw Error('The selected task changed. Return to the original task before attaching.')
        await composer.attach(path)
      },
    }
  })
  const commands = $derived([
    ...data.threads
      .filter((t) => isBusy(t.status))
      .map((t) => ({ name: t.title, key: labels[t.status], run: () => open(t.id) })),
    ...(['newTask', 'projects', 'settings', 'sidebar', 'focus', 'next', 'prev'] as const).map((id) => ({
      name: captions[id],
      key: prefs.bindings[id],
      run: () => action(id),
    })),
    { name: 'Start without a project', key:'Ctrl+Alt+N', run: () => startScratch() },
    ...(thread
      ? panels.map((p) => ({
          name: p.name,
          key: p.id === 'activity' || p.id === 'changes' ? prefs.bindings[p.id] : undefined,
          run: () => togglePanel(p.id),
        }))
      : []),
    ...(thread ? [
      { name: 'Manage thread', run: () => thread && manage(thread) },
      { name: 'Copy thread ID', run: () => thread && copyIdentifier(thread.id) },
    ] : []),
  ])
  async function copyIdentifier(id: string) {
    try {
      await navigator.clipboard.writeText(id)
      notify('Thread ID copied')
    } catch (err) {
      report(err)
    }
  }
  let usageOnOpen = $state(false)
  let rewind = $state.raw<Message>()
  let historyEpoch = $state(0)
  let back = $state<string[]>([]), forward = $state<string[]>([])
  function travel(direction:'back'|'forward') {
    const from = direction==='back'?back:forward
    const to = direction==='back'?forward:back
    while (from.length) {
      const id = from.pop()!
      if (data.threads.some(t=>t.id===id)) {
        if (workspace.active) to.push(workspace.active)
        void open(id, undefined, true)
        return
      }
    }
  }
  function rewound(saved: Thread) {
    rewind = undefined
    composer.restoreDraft(saved)
    localDrafts.delete(saved.id)
    positions.delete(saved.id)
    workspace.data = {...data, threads:data.threads.map(t => t.id === saved.id ? saved : t)}
    if (workspace.active === saved.id) {
      workspace.jump = undefined
      checkpoint = undefined
      historyEpoch++
      focusComposer()
    }
    void workspace.refresh()
    notify('Conversation rewound.')
  }
  function notify(message: string) {
    toast = message
    clearTimeout(timer)
    timer = window.setTimeout(() => (toast = ''), 6500)
  }
  function report(err: unknown) {
    notify(reason(err))
  }
  function show(view?: Overlay) {
    dialogError = ''
    connectOnOpen = false
    usageOnOpen = false
    overlay = view
  }
  function manage(t: Project | Thread, trigger: HTMLElement | undefined = titleButton, event?: MouseEvent) {
    if (!trigger) return
    if (overlay==='manage' && anchor===trigger && !event) return dismiss()
    anchor = trigger
    point = event && (event.clientX || event.clientY) ? {x:event.clientX,y:event.clientY} : undefined
    target = t
    show('manage')
  }
  function dismiss() {
    show()
  }
  function focusComposer() {
    void tick().then(() => composer?.focus())
  }
  function toggleNav() {
    if (narrow) {
      smallNav = !smallNav
      if (smallNav) {
        panel = undefined
        void tick().then(() => nav?.querySelector('button')?.focus())
      } else focusComposer()
    } else {
      if (panel && floating) closePanel()
      prefs.sidebar = !prefs.sidebar
    }
  }
  function closePanel() {
    panel = undefined
    html = undefined
    const focus = previousFocus
    void tick().then(() => (focus?.isConnected ? focus.focus({ preventScroll: true }) : composer?.focus()))
  }
  function revealPanel(id: Panel, turn?: number, file?: { path:string; line?:number }) {
    if (!thread) {
      composer.chooseProject()
      return
    }
    scriptRequest = undefined
    if (id==='agents') selectedAgent = undefined
    if (!panel) previousFocus = document.activeElement as HTMLElement
    smallNav = false
    checkpoint = thread && (turn || file) ? {threadId:thread.id,cwd:thread.cwd,id:turn,file} : undefined
    panel = id
    void tick().then(() => drawer?.querySelector('button')?.focus({ preventScroll: true }))
  }
  function compareBranch(reference:string) {
    if (!thread) return
    revealPanel('changes')
    checkpoint = {threadId:thread.id,cwd:thread.cwd,reference}
  }
  function openAgents(id?:string) {
    revealPanel('agents')
    selectedAgent = id
  }
  function addScript() {
    if (!thread) return
    revealPanel('automation')
    scriptRequest = {threadId:thread.id}
  }
  function togglePanel(id: Panel) {
    if (panel === id) closePanel()
    else revealPanel(id)
  }
  async function open(id: string, seq?: number, navigating=false) {
    if (!data.threads.some((t) => t.id === id)) await workspace.refresh()
    if (!data.threads.some((t) => t.id === id)) {
      notify('This task is no longer available.')
      return
    }
    if (!navigating && id !== workspace.active) {
      if (workspace.active) back.push(workspace.active)
      forward=[]
    }
    if (id !== workspace.active || seq != null) {
      panel = undefined
      html = undefined
    }
    smallNav = false
    workspace.select(id, seq)
    if (!seq) focusComposer()
  }
  async function inspect(id: string) {
    await open(id)
    await tick()
    if (workspace.active === id) revealPanel('changes')
  }
  function reset() {
    panel = undefined
    smallNav = false
    html = undefined
    workspace.select()
    focusComposer()
  }
  async function start(p: Project) {
    const permission = data.permissionDefaults?.[p.id] ?? data.permissionDefaults?.[''] ?? 'edits'
    const reusable = (t: Thread) => t.projectId===p.id && t.cwd===p.cwd && placeholders.has(t.id) &&
      (t.permission ?? (t.readOnly ? 'readOnly' : 'edits'))===permission && !t.plan
    const blank = thread && reusable(thread) ? thread : data.threads.find(reusable)
    const t = blank ?? await call<Thread>('session', 'create', { projectId: p.id })
    if (!thread && composer.hasUnboundDraft()) composer.adopt(t)
    if (!blank) workspace.append([{...t,placeholder:true}])
    dismiss()
    await open(t.id)
    await workspace.refresh()
  }
  async function create(p?: Project, path?: string, name?: string) {
    if (creating) return
    creating = true
    dialogError = ''
    try {
      if (p) await start(p)
      else {
        const cwd = name ? undefined : path || (await call<string | null>('shell', 'folder'))
        if (!cwd && !name) return
        await start(await call<Project>('session', 'project', name ? { name, scratch: true } : { cwd }))
      }
    } catch (e) {
      if (overlay) dialogError = reason(e)
      else report(e)
    } finally {
      creating = false
    }
  }
  function startScratch() {
    void create(undefined, undefined, 'No project')
  }
  async function ensure(): Promise<Thread> {
    if (thread) return thread
    composer.chooseProject()
    throw Error('Choose a folder or start a scratch task before sending.')
  }
  async function remove(id: string) {
    await composer.flush()
    await call('session', 'delete', { threadId: id })
    composer.forget(id)
    localDrafts.delete(id)
    if (workspace.active === id) reset()
    await workspace.refresh()
  }
  function action(id: Action) {
    switch (id) {
      case 'search':
        show('search')
        break
      case 'newTask':
        if (project && !composer.hasUnboundDraft()) void create(project)
        else reset()
        break
      case 'settings':
        show('settings')
        break
      case 'projects':
        void create()
        break
      case 'sidebar':
        toggleNav()
        break
      case 'changes':
      case 'activity':
        togglePanel(id)
        break
      case 'focus':
        if (floating) panel = undefined
        smallNav = false
        focusComposer()
        break
      case 'stop':
        void composer.stop()
        break
      case 'send':
        break
      case 'next':
      case 'prev': {
        const tasks = navigation.threads.filter((t) => !t.archived)
        const i = tasks.findIndex((t) => t.id === thread?.id)
        if (tasks.length) void open(tasks[(i + (id === 'next' ? 1 : -1) + tasks.length) % tasks.length].id)
      }
    }
  }
  function keydown(e: KeyboardEvent) {
    if (e.isComposing || e.defaultPrevented || overlay || document.querySelector('dialog[open]')) return
    if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase()==='u') {
      e.preventDefault()
      show('settings')
      usageOnOpen=true
      return
    }
    if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase()==='o' && thread) {
      e.preventDefault()
      if (e.repeat) return
      const {cwd,id} = thread
      void call<{editors:string[]}>('git','threadSummary',{cwd}).then(summary=>{
        const choices=editors.filter(e=>e.value!=='notepad'&&summary.editors.includes(e.value))
        const app=choices.find(e=>e.value===editor.current.value)??choices[0]
        return call('shell','editProject',{threadId:id,editor:app?.value??'explorer'})
      }).catch(report)
      return
    }
    if (e.ctrlKey && !e.shiftKey && !e.altKey && ['[',']'].includes(e.key)) {
      e.preventDefault()
      travel(e.key==='['?'back':'forward')
      return
    }
    if (e.ctrlKey && e.altKey && e.code==='KeyN') {
      e.preventDefault()
      startScratch()
      return
    }
    if (e.ctrlKey && !e.altKey && e.key==='Tab') {
      e.preventDefault()
      action(e.shiftKey?'prev':'next')
      return
    }
    if (e.ctrlKey && e.shiftKey && !e.altKey && ['KeyO','KeyN','KeyJ'].includes(e.code)) {
      e.preventDefault()
      if (e.code==='KeyJ') togglePanel('visual')
      else action('newTask')
      return
    }
    if (e.altKey && !e.ctrlKey && !e.shiftKey && (e.key==='ArrowLeft'||e.key==='ArrowRight')) {
      e.preventDefault()
      travel(e.key==='ArrowLeft'?'back':'forward')
      return
    }
    if (e.key === 'Escape') {
      if (smallNav) toggleNav()
      else if (panel) closePanel()
      else if (busy && !(e.target instanceof HTMLElement && e.target.closest('input,textarea,[contenteditable=true]'))) void composer.stop()
      else toast = ''
      return
    }
    const id = (Object.keys(prefs.bindings) as Action[]).find(
      (k) => k !== 'send' && matchKey(e, prefs.bindings[k]),
    )
    if (id) {
      e.preventDefault()
      if (!e.repeat) action(id)
    }
  }
  async function finish(mode: 'quit' | 'tray' | 'cancel') {
    if (closing) return
    closing = true
    try {
      if (mode !== 'cancel') await Promise.all([composer.flush(), workspace.flushSelection()])
      await call('shell', 'close', { mode })
      if (mode === 'cancel') {
        dismiss()
        if (unbound) reset()
      }
    } catch (e) {
      overlay = 'close'
      dialogError = reason(e)
    } finally {
      closing = false
    }
  }
  function windowEvent(event: WindowEvent) {
    if (event.kind === 'focus') {
      if (event.threadId && overlay !== 'close') {
        dismiss()
        void open(event.threadId)
      }
    } else {
      workRunning = !!event.busy || data.threads.some((t) => isBusy(t.status))
      unbound = composer.hasUnboundDraft()
      if (prefs.keepRunningInTray) void finish('tray')
      else if (workRunning || unbound) show('close')
      else void finish('quit')
    }
  }
  $effect(() => {
    document.documentElement.dataset.theme = prefs.theme === 'system' ? (dark ? 'dark' : 'light') : prefs.theme
    document.documentElement.style.setProperty('--reading', prefs.size + 'px')
  })
  $effect(() => {
    if (data.account && data.connected) prefs.reconnect = true
    const json = JSON.stringify(prefs)
    try {
      localStorage.setItem('zero.prefs', json)
    } catch {
      notify('Could not save workspace preferences.')
    }
  })
  onMount(() => {
    const theme = window.matchMedia('(prefers-color-scheme: dark)')
    const updateTheme = () => (dark = theme.matches)
    theme.addEventListener('change', updateTheme)
    const shell = on<WindowEvent>('shell', windowEvent).catch(report)
    const drop = isTauri() && getCurrentWebview().onDragDropEvent(({payload})=>{
      if (payload.type!=='drop' || overlay || document.querySelector('dialog[open]')) return
      const {x,y} = payload.position
      if (document.elementFromPoint(x/devicePixelRatio,y/devicePixelRatio)?.closest('main:not([inert])')) {
        void composer.dropFiles(payload.paths)
      }
    }).catch(report)
    const session = on<SessionEvent>('session', workspace.receive).catch(report)
    let disposed = false
    const loaded = session.then(async () => {
      if (!disposed) await workspace.refresh()
    }).finally(() => { if (!disposed) initializing = false })
    composer.focus()
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        void call<{ threadId?: string; bench?: string }>('shell', 'ready')
          .then(async (r) => {
            await loaded
            if (disposed) return
            if (r?.threadId) void open(r.threadId)
            else if (!thread && !workspace.failure && !composer.hasUnboundDraft()) {
              const first = data.projects.find(p=>!p.scratch)
              if (first) void create(first)
            }
            if (
              !data.connected &&
              !workspace.failure &&
              (r?.bench === 'D' || (!r?.bench && (prefs.reconnect || data.threads.some((t) => t.nativeId))))
            ) {
              await call('session', 'connect')
              if (!disposed) await workspace.refresh()
            }
          })
          .catch(report)
      })
    })
    return () => {
      disposed = true
      workspace.cancelSelection()
      cancelAnimationFrame(frame)
      clearTimeout(timer)
      theme.removeEventListener('change', updateTheme)
      void shell.then((off) => off?.())
      if (drop) void drop.then(off=>off?.())
      void session.then((off) => off?.())
    }
  })
</script>

<svelte:window bind:innerWidth={width} onkeydown={keydown} onfocus={workspace.markRead}/>
<div class="app" style:--sidebar-width={sidebarWidth+'px'}>
  <header class="top z-flex" data-tauri-drag-region>
    <div class={['brand z-flex',{expanded:showNav&&!narrow}]} data-tauri-drag-region>
      <button class="z-icon" aria-label={showNav?'Hide sidebar':'Show sidebar'} aria-expanded={showNav}
        title={(showNav?'Hide':'Show')+' sidebar · '+prefs.bindings.sidebar} onclick={toggleNav}><PanelLeft size={16}/></button>
      {#if showNav && !narrow}
        <button class="z-icon" aria-label="Back" disabled={!back.length} onclick={()=>travel('back')}><ArrowLeft size={14}/></button>
        <button class="z-icon" aria-label="Forward" disabled={!forward.length} onclick={()=>travel('forward')}><ArrowRight size={14}/></button>
        <strong data-tauri-drag-region>Zero</strong>
      {/if}
      <button class="z-icon" title={'Search · '+prefs.bindings.search} aria-label="Search" onclick={()=>action('search')}><Search size={16}/></button>
    </div>
    {#if thread}
      {#if project}<span class="breadcrumb z-clip">{project.name}</span><span class="divider">/</span>{/if}
      <button class="thread-title z-flex" bind:this={titleButton} title={thread.title} aria-label="Manage current thread" aria-haspopup="menu"
        onclick={e=>thread&&manage(thread,e.currentTarget)}>
        <span class="z-clip">{thread.title}</span><ChevronDown size={14}/>
      </button>
    {:else}
      <span class="thread-title" data-tauri-drag-region>New thread</span>
    {/if}
    {#if !showNav && thread}
      <button class="z-icon" title="New thread" aria-label="New thread" onclick={()=>action('newTask')}><SquarePen size={16}/></button>
    {/if}
    <div class="z-fill" data-tauri-drag-region></div>
    {#if thread}
      {#if busy||thread.status==='failed'}
        <span class={['state',{hot:busy,'z-danger':thread.status==='failed'}]} role="status">{labels[thread.status]}</span>
      {/if}
      {#key thread.id}
        <ThreadCard {thread} threads={data.threads} {origin} {panels} {panel} {togglePanel} {addScript} {notify}
          {openAgents} {compareBranch} inset={panel&&!floating ? panelWidth+5 : 0}
          manage={anchor=>thread && manage(thread,anchor)} openTask={id=>void open(id)}/>
      {/key}

    {/if}
    {#if isTauri()}<WindowControls/>{/if}
  </header>

  {#if showNav}
    {#if narrow}<button class="scrim" aria-label="Hide navigation" onclick={toggleNav}></button>{/if}
    <div class={['sidebar',{overlay:narrow}]} bind:this={nav} inert={!!panel&&floating}>
      <Sidebar data={navigation} refresh={workspace.refresh} {notify} bind:prefs active={workspace.active} {action} {open} start={p=>void create(p)} {manage}/>
      <input class="resize nav-resize" aria-label="Sidebar width" title="Drag to resize · Double-click to reset"
        type="range" min="208" max={sidebarMax} value={sidebarWidth}
        oninput={e=>prefs.sidebarWidth=e.currentTarget.valueAsNumber}
        onpointerdown={e=>{e.preventDefault();e.currentTarget.setPointerCapture(e.pointerId)}}
        onpointermove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))draggingWidth=Math.round(e.clientX)}}
        onlostpointercapture={saveWidth} ondblclick={()=>prefs.sidebarWidth=256}/>
    </div>
  {/if}
  <main class="z-fill" inert={narrow&&smallNav||!!panel&&floating}>
    {#if workspace.failure}
      <div class="strip z-flex" role="alert"><span class="z-fill">{workspace.failure}</span><button class="z-btn" onclick={workspace.refresh}><RefreshCw size={14}/>Retry</button></div>
    {/if}
    {#if origin}
      <button class="origin z-clip" onclick={()=>origin&&open(origin.id)}
        title={thread?.forkTurnId?'Inherited Codex context through turn '+thread.forkTurnId:'Return to parent task'}>
        {thread?.forkTurnId?'Forked from':'Child of'} {origin.title}
      </button>
    {/if}
    <div class={['body z-fill',{home,initializing}]}>
      {#if !home && thread}
        {#key thread.id + ':' + historyEpoch}
          <Timeline rewind={message=>rewind=message} {thread} {outgoing} reviewTurn={id=>revealPanel('changes',id)} reviewFile={(path,line)=>revealPanel('changes',undefined,{path,line})} {notify} jump={workspace.jump} revision={workspace.revision} refresh={workspace.refresh}
            requests={data.requests.filter(r=>r.threadId===thread?.id)} preview={code=>{html={source:code};revealPanel('visual')}}/>
        {/key}
      {/if}
      {#if !thread && !data.projects.length && !initializing}
        <section class="welcome">
          <h1>What should we work on?</h1>
          <p>Add a project, or start without one.</p>
          <div class="z-flex">
            <button class="z-primary z-flex" disabled={creating} onclick={()=>void create()}><Plus size={16}/>Add project</button>
            <button class="z-btn z-flex" disabled={creating} onclick={startScratch}><MessageSquareDashed size={16}/>Start without a project</button>
          </div>
        </section>
      {/if}
      <div class="bottom" hidden={!thread&&!data.projects.length}>
        {#if home && !initializing && (thread || data.projects.length)}
          <section class="headline">
            {#if project && !project.scratch}
              <h1>What should we build<span>{' in '}<button onclick={()=>composer.chooseProject()}>{project.name}<ChevronDown size={18}/></button></span>?</h1>
              <button class="small" onclick={()=>composer.chooseProject()}>{project.name}<ChevronDown size={16}/></button>
              <button class="without" onclick={startScratch}>or start without a project</button>
            {:else}
              <h1>What should we work on?</h1>
              <button onclick={()=>composer.chooseProject()}>No project<ChevronDown size={16}/></button>
            {/if}
          </section>
        {/if}
        {#if thread?.archived}
          <div class="strip z-flex"><span class="z-fill">Archived task</span><button class="z-btn" onclick={e=>thread&&manage(thread,e.currentTarget)}>Manage</button></div>
        {/if}
        <Composer followUpBehavior={prefs.followUpBehavior} {branch} {home} identity={data} parentTitle={origin?.title} projects={data.projects} selectProject={p=>void create(p)} bind:this={composer} {thread} models={data.models} queue={data.queue.filter(q=>q.threadId===thread?.id)}
          {notify} refresh={workspace.refresh} revision={workspace.revision} {ensure} choose={()=>void create()}
          draftState={(id,label)=>localDrafts.set(id,label)} accountReady={!!(data.connected&&data.account)}
          showPending={(id,message)=>{if(message)outbox.set(id,message);else outbox.delete(id)}}
          connect={()=>{show('settings');connectOnOpen=true}} suggest={prefs.promptSuggestions && !overlay && !rewind} sendKey={prefs.bindings.send} stopKey={prefs.bindings.stop}/>
      </div>
    </div>
  </main>
  {#if panel&&thread}
    {#if floating}<button class="scrim" aria-label="Dismiss panel" onclick={closePanel}></button>{/if}
    <aside bind:this={drawer} aria-label={selected?.name} class={{overlay:floating}} style:width={panelWidth+'px'}>
      <input class="resize" aria-label="Panel width" type="range" min="340" max="760" step="8" value={panelWidth} oninput={e=>prefs.width=e.currentTarget.valueAsNumber}
        onpointerdown={e=>{ e.preventDefault();e.currentTarget.setPointerCapture(e.pointerId) }}
        onpointermove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))prefs.width=Math.max(340,Math.min(760,width-e.clientX))}}/>
      <div class={['panel-title','z-flex',{compact:panel==='changes'}]}>
        {#if selected && panel!=='changes'}<selected.icon size={15}/><strong class="z-fill">{selected.name}</strong>{/if}
        <button class="z-icon" aria-label="Close panel" onclick={closePanel}><X size={17}/></button>
      </div>
      <div class="content z-fill">
        {#key thread.id + ':' + historyEpoch}
          {#if panel==='agents'}
            <Agents {thread} panel bind:selected={selectedAgent}/>
          {:else if panel==='activity'}
            <ActivityPanel {thread} {data} {inspect} {open} {notify} refresh={workspace.refresh} compose={props.compose} showChanges={()=>revealPanel('changes')}/>
          {:else if panel==='changes'}
            {#await import('./GitPanel.svelte') then module}
              <module.default {...props} {checkpoint} openWorkspace={path=>void create(undefined,path)}/>
            {:catch error}<p role="alert">{reason(error)}</p>{/await}
          {:else if panel==='visual'}
            {#await import('./VisualPanel.svelte') then module}
              <module.default {...props} {html}/>
            {:catch error}<p role="alert">{reason(error)}</p>{/await}
          {:else}
            {#await import('./AutomationPanel.svelte') then module}
              <module.default {...props} {scriptRequest}/>
            {:catch error}<p role="alert">{reason(error)}</p>{/await}
          {/if}
        {/key}
      </div>
    </aside>
  {/if}
</div>
{#if rewind}
  <Rewind message={rewind} prepare={(id,editing)=>composer.prepareRewind(id,editing)}
    done={rewound} cancel={()=>{rewind=undefined}}/>
{/if}
{#if overlay==='search'}
  <Palette active={workspace.active} data={navigation} {commands} close={dismiss} {open} choose={id=>void create(data.projects.find(p=>p.id===id))}/>
{:else if overlay==='settings'}
  <Settings {data} {connectOnOpen} {usageOnOpen} bind:prefs bind:loginId active={thread?.id} close={dismiss} refresh={workspace.refresh} {notify}/>
{:else if overlay==='manage'&&target&&anchor}
  {#key anchor}
    <Manage {target} start={p=>void create(p)} markUnread={id=>prefs.unread=[...new Set([...prefs.unread,id])]} {anchor} {point} {notify} close={dismiss} refresh={workspace.refresh} {remove}/>
  {/key}
{:else if overlay==='close'}
  <Modal title={workRunning?'Tasks are still running':'Close Zero?'} close={()=>finish('cancel')}>
    {#if workRunning}<p>Keep Zero in the system tray to let tasks finish. Quitting will stop them.</p>{/if}
    {#if unbound}<p class="z-danger">You have a draft without a folder. Closing will discard it. Cancel and choose a folder to save it.</p>{/if}
    {#if dialogError}<p role="alert">{dialogError}</p>{/if}
    <div class="z-flex">
      <button data-focus class="z-btn" disabled={closing} onclick={()=>finish('cancel')}>Cancel</button>
      <div class="z-fill"></div>
      <button class="z-btn z-danger" disabled={closing} onclick={()=>finish('quit')}>{workRunning?'Stop and quit':'Quit'}</button>
      {#if workRunning}<button class="z-primary" disabled={closing} onclick={()=>finish('tray')}>Keep running</button>{/if}
    </div>
  </Modal>
{/if}
{#if toast}
  <div class="toast z-flex" role="status"><span class="z-fill">{toast}</span>
    <button class="z-icon" aria-label="Dismiss" onclick={()=>toast=''}><X size={15}/></button></div>
{/if}
<style>
  .app {--bar:40px;display:flex; height:100%; isolation:isolate; padding:var(--bar) 0 0; background:var(--panel)}
  main,.body,aside {display:flex; flex-direction:column; min-height:0; background:var(--bg)}
  main {--chat-content-max-width:736px;container-type:inline-size; --gutter:20px;margin-left:0}
  .sidebar + main,aside {border-left:1px solid var(--line)}
  main,aside {border-top:1px solid var(--line); overflow:hidden}
  .body {position:relative;isolation:isolate}
  .sidebar {position:relative;width:var(--sidebar-width); flex:none; max-width:92vw}
  .resize.nav-resize {left:auto;right:-4px}
  .top {position:fixed;inset:0 0 auto;height:var(--bar);padding:0 8px;gap:3px;user-select:none;z-index:4}
  .brand {flex:none;gap:0;padding-right:8px}
  .top {background:var(--bg)}
  .brand.expanded {background:var(--panel);height:100%;margin-left:-8px;padding-left:8px;border-right:1px solid var(--line)}
  .breadcrumb,.divider {color:var(--muted);font-size:14px}
  .breadcrumb {margin:0 6px 0 12px;max-width:25%}
  .divider {opacity:.5}
  .brand.expanded {width:var(--sidebar-width)}
  .brand strong {font:500 14px var(--display);margin-left:8px;margin-right:auto}
  .thread-title {min-width:0;max-width:70%;font-size:14px;font-weight:500;border-radius:6px;padding:6px 9px;gap:6px}
  .thread-title :global(svg) {color:var(--muted);opacity:0}
  .thread-title:hover :global(svg) {opacity:1}
  button.thread-title:is(:hover,:global([aria-expanded=true])) {background:var(--hover)}
  .top > .z-fill {flex:1 0 32px;align-self:stretch}
  .origin {color:var(--muted); font-size:12px; align-self:flex-start; margin:6px 24px; max-width:calc(100% - 48px)}
  .origin:hover {color:var(--accent)}
  .state {color:var(--muted); font-size:12px; white-space:nowrap; margin-right:11px}
  .state.z-danger {color:var(--danger)}
  .state.hot {color:var(--accent)}
  .bottom {padding:10px var(--gutter) 16px; flex:none; max-height:68vh; overflow-x:hidden; overflow-y:auto; overscroll-behavior:none}
  .home {overflow-x:hidden; overflow-y:auto; overscroll-behavior:none; --column:736px}
  .home:has(.headline)::before {content:'';flex:0 0 max(8rem,50% - 5rem)}
  .welcome,.headline {text-align:center;align-self:center}
  .welcome {margin:auto;max-width:512px;padding:32px}
  .welcome h1,.headline h1 {margin:0;font-size:30px;line-height:36px;font-weight:600;letter-spacing:-.025em}
  .welcome p,.without {color:var(--muted);margin:8px 0 0;font-size:14px}
  .welcome div {justify-content:center;gap:8px;flex-wrap:wrap;margin-top:24px}
  .welcome button {gap:6px;padding:8px 14px}
  .headline {position:absolute;bottom:100%;left:0;right:0;padding:0 12px 6px}
  .headline h1 {font-weight:400}
  .headline button {display:inline-flex;align-items:center;gap:4px;max-width:100%;font-weight:500;overflow-wrap:anywhere}
  .headline button:hover {text-decoration:underline}
  .headline .without {display:block;margin:8px auto 0;font-weight:400}
  .headline .small {display:none}
  @media(max-width:1023px) {
    .headline h1 span {display:none}
    .headline .small {display:inline-flex}
  }
  @media(max-height:544px) {.home:has(.headline)::before {flex-basis:max(8rem,100% - 12rem)}}
  .home .bottom {position:relative;max-height:none;overflow:visible;animation:z-in .18s ease-out}
  /* A restored thread should never flash the bright empty workspace. */
  .body.initializing {background:var(--bg)}
  .initializing .bottom {opacity:0; animation:none; pointer-events:none}
  .strip {max-width:var(--column); width:100%; margin:0 auto 10px; flex-wrap:wrap; padding:9px 12px; background:var(--panel); border-radius:10px; font-size:13px; overflow-wrap:anywhere}
  .scrim {position:fixed; inset:var(--bar) 0 0; z-index:2; background:#0e16152c; cursor:default}
  .overlay {position:fixed; inset:var(--bar) auto 0 0; z-index:3; box-shadow:var(--shadow); animation:z-in .14s ease-out}
  aside {position:relative; margin-left:0; flex:none; min-width:min(340px,100vw); max-width:100vw; animation:z-slide .16s ease-out}
  aside.overlay {left:auto; right:0; max-width:min(94vw,760px)}
  .panel-title {min-height:44px; font-size:13px; border-bottom:1px solid var(--line); justify-content:space-between; padding:0 12px 0 18px}
  .panel-title.compact {position:absolute; right:8px; top:7px; min-height:0; padding:0; border:0; z-index:1}
  .panel-title strong {font-weight:600; letter-spacing:-.2px}
  .content {min-height:0; overflow:hidden}
  .resize {position:absolute; inset:0 auto 0 0; z-index:2; appearance:none; width:8px; height:100%; margin:0; background:transparent; cursor:ew-resize; touch-action:none; opacity:0}
  .resize:is(:hover,:focus-visible,:active) {opacity:1; background:linear-gradient(90deg,transparent 3px,var(--accent) 3px 5px,transparent 5px)}
  .resize::-webkit-slider-thumb {appearance:none}
  .toast {position:fixed; left:50%; bottom:20px; transform:translateX(-50%); padding:6px 7px 6px 16px; max-width:min(92vw,660px); max-height:40vh; overflow:auto; border:1px solid var(--line); border-radius:12px; background:var(--raised); box-shadow:var(--shadow); z-index:10; font-size:13px; overflow-wrap:anywhere}
  p[role=alert] {color:var(--danger); overflow-wrap:anywhere}
  @media (max-width:560px) {
    .breadcrumb,.divider,.top .brand .z-icon[aria-label="Search"] {display:none}
    .top > .z-fill {flex-basis:0}
    .top {padding:0}
    .thread-title {flex:1; padding-inline:4px;gap:0}
  }
  @media (max-width:1000px) {
    .state{display:none}
    .top {gap:0}
  }
</style>
