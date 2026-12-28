<script lang="ts">
  import './zero.css'
  import { onMount, setContext, tick, untrack } from 'svelte'
  import {
    Activity,
    Box,
    CalendarClock,
    ChevronDown,
    PanelRight,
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
  import Composer from './Composer.svelte'
  import Timeline from './Timeline.svelte'
  import Rewind from './timeline/Rewind.svelte'
  import { positions } from './timeline/history'
  import type { RewindMode } from './session'
  import Agents from './Agents.svelte'
  import Panorama from './Panorama.svelte'
  import Orchestration from './Orchestration.svelte'
  import { isTauri } from '@tauri-apps/api/core'
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import WindowControls from './WindowControls.svelte'
  import logo from '../src-tauri/icons/zero.svg'
  import Sidebar from './Sidebar.svelte'
  import Palette from './Palette.svelte'
  import Modal from './Modal.svelte'
  import Manage from './Manage.svelte'
  import Flyout from './Flyout.svelte'
  import MessageSquareText from 'lucide-svelte/icons/message-square-text'
  import Settings from './Settings.svelte'
  import { SvelteMap } from 'svelte/reactivity'
  import ActivityPanel from './ActivityPanel.svelte'

  type Overlay = 'search' | 'settings' | 'scratch' | 'manage' | 'close' | 'acknowledge'
  type Panel = 'studio' | 'activity' | 'changes' | 'visual' | 'automation'
  import type { Proposal } from './studio/scene'
  import { Workflow } from './studio/workflow.svelte'
  const proposals = new SvelteMap<string, Proposal[]>()
  let studioOwner = $state(''), closingStudio = $state(false)
  type WindowEvent = { studio?:boolean; kind: 'focus' | 'close'; threadId?: string; busy?: boolean }
  const panels = [
    { id: 'activity', name: 'Activity', icon: Activity },
    { id: 'changes', name: 'Changes and files', icon: GitCompare },
    { id: 'studio', name: 'Studio', icon: Box },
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
  let width = $state(window.innerWidth),
    smallNav = $state(false),
    drawer = $state<HTMLElement>(),
    nav = $state<HTMLElement>()
  let dark = $state(window.matchMedia('(prefers-color-scheme: dark)').matches)
  let html = $state.raw<{source:string}>(),
    scratch = $state(''),
    loginId = $state('')
  let composer: Composer,
    previousFocus: HTMLElement | null = null
  let toast = $state(''),
    timer: number | undefined
  let connectOnOpen = $state(false)
  let creating = $state(false),
    dialogError = $state(''),
    closing = $state(false),
    recovering = $state(false)
  let initializing = $state(true)
  let unbound = $state(false),
    workRunning = $state(false)
  const workspace = new Workspace(
    untrack(() => prefs),
    notify,
  )
  const data = $derived(workspace.data)
  // Keep following accepted turns when opening a specialist or hiding Studio.
  const workflow = setContext(Workflow, new Workflow(workspace, notify))
  $effect(() => {
    const snapshot = data
    untrack(() => workflow.observe(snapshot))
  })
  const thread = $derived(workspace.thread)
  // Draft saves are debounced. Include the live draft even before the next snapshot.
  const localDrafts = new SvelteMap<string,string>()
  const placeholders = $derived(new Set(data.threads.filter(t =>
    t.id !== studioOwner && t.placeholder && !(localDrafts.get(t.id) ?? (t.draft || t.attachments.length)) &&
    !data.queue.some(q => q.threadId === t.id)
  ).map(t=>t.id)))
  const navigation = $derived({...data, threads:data.threads
    .filter(t=>!placeholders.has(t.id))
    .map(t=>{
      if (t.status!=='idle') return t
      const draftLabel = localDrafts.get(t.id) ?? draftPreview(t.draft,t.attachments)
      return draftLabel ? {...t, draftLabel} : t
    })})
  let requestAnchor = $state<HTMLElement>()
  let requestFocus = $state<{id:string}>()
  const waiting = $derived(data.requests.map(r=>({
    ...r, title:data.threads.find(t=>t.id===r.threadId)?.title ?? 'Task'
  })))
  async function reviewRequest(r: typeof waiting[number]) {
    requestAnchor = undefined
    panel = undefined
    html = undefined
    await open(r.threadId)
    requestFocus = {id:r.requestId}
  }
  function hideProject(id:string) {
    prefs.hiddenProjects = [...new Set([...(prefs.hiddenProjects??[]),id])]
    notify('Project hidden. Restore it from Hidden projects in the sidebar.')
  }
  const project = $derived(data.projects.find((p) => p.id === thread?.projectId))
  const busy = $derived(!!thread && isBusy(thread.status))
  let checkpoint = $state<{threadId:string; cwd:string; id?:number; file?:{path:string; line?:number}}>()
  const activeFolder = $derived(thread?.cwd)
  const canWarm = $derived(thread?.readOnly === false && !thread.archived && !busy)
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
    void call<string>('git','branch',{cwd, warm:canWarm}).then(value => {
      if (current && typeof value === 'string') {
        branchFolder = cwd
        branch = value
      }
    }).catch(() => { if (current) branch = '' }) // Plain folders do not have a branch.
    return () => { current = false }
  })
  const panelWidth = $derived(prefs.width || Math.round(Math.max(364,Math.min(660,width*.34))))
  const studio = $derived(panel === 'studio')
  const narrow = $derived(width < 880 || studio)
  const showNav = $derived(narrow ? smallNav : prefs.sidebar)
  let draggingWidth = $state<number>()
  const sidebarMax = $derived(Math.max(200, Math.min(520, width - (narrow ? 48 : 540))))
  const sidebarWidth = $derived(Math.max(200, Math.min(sidebarMax, draggingWidth ?? prefs.sidebarWidth)))
  function saveWidth() {
    if (draggingWidth !== undefined) prefs.sidebarWidth = sidebarWidth
    draggingWidth = undefined
  }
  const floating = $derived(!studio && (narrow || width - (showNav ? sidebarWidth : 0) < panelWidth + 460))
  const review = $derived(thread?.status === 'needsReview')
  const resumable = $derived(thread?.runId && !thread.archived && thread.goal?.status!=='active'
    && (review || thread.status==='stopped' || thread.status==='partial' || thread.status==='failed'))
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
    { name: 'Start a scratch task', run: () => show('scratch') },
    ...(!thread ? [{name:'Studio',run:()=>togglePanel('studio')}] : []),
    ...(thread
      ? panels.map((p) => ({
          name: p.name,
          key: p.id === 'activity' || p.id === 'changes' ? prefs.bindings[p.id] : undefined,
          run: () => togglePanel(p.id),
        }))
      : []),
    ...(thread ? [
      { name: 'Manage task', run: () => thread && manage(thread) },
      { name: 'Copy thread ID', run: () => thread && copyIdentifier(thread.id) },
    ] : []),
    ...(thread?.nativeId ? [{name:'Copy Codex thread ID',run:()=>thread?.nativeId && copyIdentifier(thread.nativeId)}] : []),
  ])
  async function copyIdentifier(id: string) {
    try {
      await navigator.clipboard.writeText(id)
      notify('Thread ID copied')
    } catch (err) {
      report(err)
    }
  }
  let rewind = $state.raw<{message:Message;mode:RewindMode}>()
  let historyEpoch = $state(0)
  let backup = $state('')
  function rewound(saved: Thread & { recovery?:string }) {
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
    notify(saved.recovery ? 'Conversation and files reverted.' : 'Conversation rewound.')
    backup = saved.recovery || ''
  }
  function notify(message: string) {
    backup = ''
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
    overlay = view
    if (view === 'scratch') scratch = ''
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
        if (!studio) panel = undefined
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
    if (!thread && id!=='studio') {
      composer.chooseProject()
      return
    }
    if (!panel) previousFocus = document.activeElement as HTMLElement
    smallNav = false
    checkpoint = thread && (turn || file) ? {threadId:thread.id,cwd:thread.cwd,id:turn,file} : undefined
    panel = id
    void tick().then(() => drawer?.querySelector('button')?.focus({ preventScroll: true }))
  }
  function togglePanel(id: Panel) {
    if (panel === id) closePanel()
    else revealPanel(id)
  }
  async function open(id: string, seq?: number) {
    if (!data.threads.some((t) => t.id === id)) await workspace.refresh()
    if (!data.threads.some((t) => t.id === id)) {
      notify('This task is no longer available.')
      return
    }
    if (id !== workspace.active || seq != null) {
      if (!(studio&&!thread)) panel = undefined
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
    if (prefs.hiddenProjects?.includes(p.id)) prefs.hiddenProjects = prefs.hiddenProjects.filter(id=>id!==p.id)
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
  async function createStudioTask(title:string,brief:string,reviewer=false) {
    if(!thread||thread.archived)throw Error('Choose an active Studio task.')
    const created=await call<Thread>('session','create',{
      projectId:thread.projectId,title,activate:false,permission:reviewer?'readOnly':thread.permission,
      readOnly:reviewer||thread.readOnly,plan:thread.plan,model:thread.model,effort:thread.effort,
    })
    if(!brief){
      workspace.append([created])
      return created.id
    }
    try {
      const draft=await call<Thread>('session','draft',{
        threadId:created.id,revision:created.revision,text:brief,attachments:[],
      })
      workspace.append([draft])
      return draft.id
    } catch (e) {
      workspace.append([created])
      throw Error('Task created, but the brief was not saved. '+reason(e))
    }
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
  async function recover(action: 'acknowledge' | 'reconcile' | 'resumeTurn', continueAfterReview=false) {
    if (!thread || recovering) return
    const id = thread.id
    const payload = {threadId:id, runId:thread.runId}
    const checking = review && action==='resumeTurn'
    recovering = true
    try {
      if (continueAfterReview) await call('session','acknowledge',payload)
      const result = await call<{alreadyCompleted?:boolean}>('session', action, payload)
      if (thread?.id === id) {
        if (result?.alreadyCompleted) notify('Codex already finished this turn.')
        if (overlay==='acknowledge') dismiss()
      }
      workspace.revision++
      await workspace.refresh()
    } catch (e) {
      await workspace.refresh()
      if (checking && !overlay && thread?.id===id && thread.runId===payload.runId && review) {
        show('acknowledge')
        dialogError = reason(e)
      } else if (overlay==='acknowledge' && review) {
        dialogError = reason(e)
      } else {
        if (overlay==='acknowledge') dismiss()
        report(e)
      }
    } finally {
      recovering = false
    }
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
        const tasks = navigation.threads.filter((t) => !t.archived && !prefs.hiddenProjects?.includes(t.projectId))
        const i = tasks.findIndex((t) => t.id === thread?.id)
        if (tasks.length) void open(tasks[(i + (id === 'next' ? 1 : -1) + tasks.length) % tasks.length].id)
      }
    }
  }
  function keydown(e: KeyboardEvent) {
    if (e.isComposing || e.defaultPrevented || overlay || document.querySelector('dialog[open]')) return
    if (e.key === 'Escape') {
      if (smallNav) toggleNav()
      else if (panel) closePanel()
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
      closingStudio = !!event.studio
      workRunning = !!event.busy || data.threads.some((t) => isBusy(t.status))
      unbound = composer.hasUnboundDraft()
      if (workRunning || unbound) show('close')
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
    const reviewStudio = on<Proposal>('studio-proposal', p => {
      const queue = proposals.get(p.threadId) ?? []
      proposals.set(p.threadId, [...queue.slice(-15), p])
      notify('Blender change ready for review in Studio.')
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
      void reviewStudio.then(off=>off?.())
      void session.then((off) => off?.())
    }
  })
</script>

<svelte:window bind:innerWidth={width} onkeydown={keydown} onfocus={workspace.markRead}/>
<div class={['app',{studio}]} style:--sidebar-width={sidebarWidth+'px'}>
  <header class="top z-flex" data-tauri-drag-region>
    <div class={['brand z-flex',{expanded:showNav&&!narrow}]} data-tauri-drag-region>
      <button class="z-icon" aria-label={showNav?'Hide sidebar':'Show sidebar'} aria-expanded={showNav}
        title={(showNav?'Hide':'Show')+' sidebar · '+prefs.bindings.sidebar} onclick={toggleNav}><PanelLeft size={16}/></button>
      <img src={logo} width="23" height="23" alt="" draggable="false" data-tauri-drag-region/>
      <strong data-tauri-drag-region>Zero</strong>
      <button class="z-icon" title={'Search · '+prefs.bindings.search} aria-label="Search" onclick={()=>action('search')}><Search size={16}/></button>
    </div>
    {#if thread}
      <button class="thread-title z-flex" bind:this={titleButton} title={thread.title} aria-label="Manage current task" aria-haspopup="menu"
        onclick={e=>thread&&manage(thread,e.currentTarget)}>
        <span class="z-clip">{thread.title}</span><ChevronDown size={14}/>
      </button>
    {:else}
      <span class="thread-title" data-tauri-drag-region>New task</span>
    {/if}
    {#if !showNav && thread}
      <button class="z-icon" title="New task" aria-label="New task" onclick={()=>action('newTask')}><SquarePen size={16}/></button>
    {/if}
    <div class="z-fill" data-tauri-drag-region></div>
    {#if waiting.length}
      <button class="z-btn pending-input" aria-haspopup={waiting.length>1?'menu':undefined} aria-label={'Review pending requests ('+waiting.length+')'}
        onclick={e=>waiting.length===1?void reviewRequest(waiting[0]):requestAnchor=requestAnchor?undefined:e.currentTarget}>
        <MessageSquareText size={15}/>{waiting.length} {waiting.length===1?'request':'requests'}
      </button>
      {#if requestAnchor}
        <Flyout anchor={requestAnchor} label="Pending requests" width={295} close={()=>requestAnchor=undefined}>
          {#each waiting as r (r.requestId)}
            <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>reviewRequest(r)}>
              <span class="z-fill z-clip">{r.title}</span>
              <small>{r.method.includes('command')?'Command':r.method.includes('fileChange')?'Edit':r.method.includes('permissions')?'Access':'Input'}</small>
            </button>
          {/each}
        </Flyout>
      {/if}
    {/if}
    <button class={['studio-toggle','z-btn',{chosen:studio}]} title="Blender Studio" aria-label="Studio" aria-pressed={studio} onclick={()=>togglePanel('studio')}>
      <Box size={16}/>Studio
      {#if thread&&proposals.get(thread.id)?.length}<b>{proposals.get(thread.id)?.length}</b>{:else if thread&&studioOwner===thread.id}<i></i>{/if}
    </button>
    {#if thread}
      {#if thread.checkpointPending}
        <span class="state" role="status">Saving checkpoint…</span>
      {:else if (busy && !(thread.status==='waiting' && waiting.some(r=>r.threadId===thread?.id)))||review||thread.status==='failed'}
        <span class={['state',{hot:busy,'z-danger':review||thread.status==='failed'}]} role="status">{labels[thread.status]}</span>
      {/if}
      <div class="actions z-flex">
        {#key thread.id}
          <Orchestration {thread} threads={data.threads} openTask={id=>void open(id)}/>
          <Agents {thread}/>
        {/key}
        {#each panels.filter(p=>p.id!=='changes'&&p.id!=='studio') as p}
          <button class={['z-icon',{chosen:panel===p.id}]} title={p.name} aria-label={p.name} aria-pressed={panel===p.id} onclick={()=>togglePanel(p.id)}><p.icon size={16}/></button>
        {/each}
        <button class={['changes z-icon',{chosen:panel==='changes'}]} aria-label="Changes and files" title={panel==='changes'?'Hide changes':'Changes and files'} aria-pressed={panel==='changes'} onclick={()=>togglePanel('changes')}><PanelRight size={16}/></button>
      </div>
    {:else}
      <button class="scratch z-flex" onclick={()=>show('scratch')}><SquarePen size={15}/>Start a scratch task</button>
    {/if}
    {#if isTauri()}<WindowControls/>{/if}
  </header>

  {#if showNav}
    {#if narrow}<button class="scrim" aria-label="Hide navigation" onclick={toggleNav}></button>{/if}
    <div class={['sidebar',{overlay:narrow}]} bind:this={nav} inert={!!panel&&floating}>
      <Sidebar data={navigation} bind:prefs active={workspace.active} {action} {open} start={p=>void create(p)} {manage}/>
      <input class="resize nav-resize" aria-label="Sidebar width" title="Drag to resize · Double-click to reset"
        type="range" min="200" max={sidebarMax} value={sidebarWidth}
        oninput={e=>prefs.sidebarWidth=e.currentTarget.valueAsNumber}
        onpointerdown={e=>{e.preventDefault();e.currentTarget.setPointerCapture(e.pointerId)}}
        onpointermove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))draggingWidth=Math.round(e.clientX)}}
        onlostpointercapture={saveWidth} ondblclick={()=>prefs.sidebarWidth=260}/>
    </div>
  {/if}
  {#if studio}
    <section class="stage z-fill" aria-label="Blender Studio" inert={smallNav}>
      {#await import('./studio/Studio.svelte') then module}
        {#key thread?.id}
          <module.default {...props} project={project?.name} archived={!!thread?.archived}
            close={closePanel} choose={()=>composer.chooseProject()}
            createTask={createStudioTask}
            tasks={navigation.threads.filter(t=>t.id!==thread?.id && t.projectId===thread?.projectId && !t.archived && !t.placeholder)
              .map(({id,title})=>({id,title}))}
            owner={id=>studioOwner=id} follow={async id=>{await open(id);revealPanel('studio')}}
            proposals={proposals.get(props.threadId)??[]}
            remove={proposal=>{
              const q=proposals.get(proposal.threadId)
              if(q)proposals.set(proposal.threadId,q.filter(p=>p!==proposal))
            }}/>
        {/key}
      {:catch err}<p role="alert">{reason(err)}</p>{/await}
    </section>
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
    {#if studio}<div class="studio-agent z-flex"><img src={logo} width="17" alt=""/>Agent<span class="z-fill"></span><span class="z-clip">{project?.name??'New task'}</span></div>{/if}
    <div class={['body z-fill',{home,initializing,illustrated:!studio&&prefs.background==='observatory'}]}>
      {#if !studio&&!initializing}<Panorama scene={prefs.background} muted={!home}/>{/if}
      {#if studio&&home}
        <div class="studio-hint">
          <strong>{thread?'Work with your scene':'Choose a project to connect Blender'}</strong>
          <p>{thread?'Add a selection or viewport capture to your draft. Agents can suggest changes for review or edit directly when you enable live edits.':'The task that connects Blender controls sharing and live edits. Choose a project below or start a scratch task.'}</p>
          {#if !thread}<button class="z-btn" onclick={()=>show('scratch')}>Start a scratch task</button>{/if}
        </div>
      {/if}
      {#if !home && thread}
        {#key thread.id + ':' + historyEpoch}
          <Timeline rewind={(message,mode)=>{rewind={message,mode}}} {thread} {outgoing} {requestFocus} openBranch={child=>{workspace.append([child]);void open(child.id);void workspace.refresh()}} reviewTurn={id=>revealPanel('changes',id)} reviewFile={(path,line)=>revealPanel('changes',undefined,{path,line})} {notify} jump={workspace.jump} revision={workspace.revision} refresh={workspace.refresh}
            requests={data.requests.filter(r=>r.threadId===thread?.id)} preview={code=>{html={source:code};revealPanel('visual')}}/>
        {/key}
      {/if}
      <div class="bottom">
        {#if (review || resumable) && !thread?.archived}
          <div class="strip z-flex">
            <span class="z-fill">{review?'Turn interrupted':thread?.status==='failed'?'Turn failed':'Turn stopped'}</span>
            {#if review}
              <button class="z-btn" disabled={recovering} onclick={()=>recover('reconcile')}>Check with Codex</button>
              <button class="z-btn" disabled={recovering} onclick={()=>show('acknowledge')}>Record uncertainty…</button>
            {/if}
            <button class="z-btn" onclick={()=>revealPanel('changes')}>Inspect changes</button>
            {#if resumable}
              <button class="z-primary" disabled={recovering||thread?.checkpointPending}
                title="Continue in this conversation and verify prior work" onclick={()=>recover('resumeTurn')}>Resume turn</button>
            {/if}
          </div>
        {:else if thread?.archived}
          <div class="strip z-flex"><span class="z-fill">Archived task</span><button class="z-btn" onclick={e=>thread&&manage(thread,e.currentTarget)}>Manage</button></div>
        {/if}
        <Composer {branch} {home} identity={data} parentTitle={origin?.title} projects={data.projects} selectProject={p=>void create(p)} bind:this={composer} {thread} models={data.models} bind:favoriteModels={prefs.favoriteModels} queue={data.queue.filter(q=>q.threadId===thread?.id)}
          {notify} refresh={workspace.refresh} revision={workspace.revision} {ensure} choose={()=>void create()}
          draftState={(id,label)=>localDrafts.set(id,label)} accountReady={!!(data.connected&&data.account)}
          showPending={(id,message)=>{if(message)outbox.set(id,message);else outbox.delete(id)}}
          connect={()=>{show('settings');connectOnOpen=true}} suggest={prefs.promptSuggestions && !overlay && !rewind} sendKey={prefs.bindings.send} stopKey={prefs.bindings.stop}/>
      </div>
    </div>
  </main>
  {#if panel&&thread&&!studio}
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
          {#if panel==='activity'}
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
              <module.default {...props}/>
            {:catch error}<p role="alert">{reason(error)}</p>{/await}
          {/if}
        {/key}
      </div>
    </aside>
  {/if}
</div>
{#if rewind}
  <Rewind message={rewind.message} mode={rewind.mode} prepare={(id,editing)=>composer.prepareRewind(id,editing)}
    done={rewound} cancel={()=>{rewind=undefined}}/>
{/if}
{#if overlay==='search'}
  <Palette data={navigation} {commands} close={dismiss} {open} choose={id=>void create(data.projects.find(p=>p.id===id))}/>
{:else if overlay==='settings'}
  <Settings {data} {connectOnOpen} bind:prefs bind:loginId active={thread?.id} close={dismiss} refresh={workspace.refresh} {notify}/>
{:else if overlay==='manage'&&target&&anchor}
  {#key anchor}
    <Manage {target} {hideProject} {anchor} {point} {notify} close={dismiss} refresh={workspace.refresh} {remove}/>
  {/key}
{:else if overlay==='scratch'}
  <Modal title="Start a scratch task" close={()=>!creating&&dismiss()}>
    <p class="z-mute">Zero will create a folder in local app data. You can keep it as a project later.</p>
    <form class="z-flex" onsubmit={e=>{e.preventDefault();void create(undefined,undefined,scratch.trim())}}>
      <input data-focus class="z-field z-fill" aria-label="Scratch folder name" maxlength="100" placeholder="Folder name" bind:value={scratch}/>
      <button class="z-primary" disabled={creating||!scratch.trim()}>Create folder</button>
    </form>
    {#if dialogError}<p role="alert">{dialogError}</p>{/if}
  </Modal>
{:else if overlay==='close'}
  <Modal title={workRunning?'Tasks are still running':'Close Zero?'} close={()=>finish('cancel')}>
    {#if workRunning}<p>Keep Zero in the system tray to let tasks finish. Quitting will stop them.</p>{/if}
    {#if closingStudio}<p class="z-danger">Quitting disconnects Blender and discards unsaved headless edits. Save a copy in Studio first.</p>{/if}
    {#if unbound}<p class="z-danger">You have a draft without a folder. Closing will discard it. Cancel and choose a folder to save it.</p>{/if}
    {#if dialogError}<p role="alert">{dialogError}</p>{/if}
    <div class="z-flex">
      <button data-focus class="z-btn" disabled={closing} onclick={()=>finish('cancel')}>Cancel</button>
      <div class="z-fill"></div>
      <button class="z-btn z-danger" disabled={closing} onclick={()=>finish('quit')}>{workRunning?'Stop and quit':'Quit'}</button>
      {#if workRunning}<button class="z-primary" disabled={closing} onclick={()=>finish('tray')}>Keep running</button>{/if}
    </div>
  </Modal>
{:else if overlay==='acknowledge'}
  <Modal title="Record an uncertain result?" close={dismiss}>
    <p>Only continue after reviewing the task and files. Some operations may have completed. Zero cannot undo them or verify their outcome.</p>
    {#if dialogError}<p role="alert">{dialogError}</p>{/if}
    <div class="z-flex">
      <button class="z-btn" data-focus onclick={dismiss}>Cancel</button>
      <button class="z-btn" disabled={recovering} onclick={()=>{dismiss();revealPanel('changes')}}>Inspect changes</button>
      <button class="z-btn" disabled={recovering} onclick={()=>recover('acknowledge')}>Record uncertainty</button>
      {#if resumable}<button class="z-primary" disabled={recovering} onclick={()=>recover('resumeTurn',true)}>Record and resume</button>{/if}
    </div>
  </Modal>
{/if}
{#if toast}
  <div class="toast z-flex" role="status"><span class="z-fill">{toast}</span>
    {#if backup}
      <button class="z-btn" title={backup} onclick={()=>call('shell','reveal',{path:backup}).catch(e=>notify(reason(e)))}>Show backup</button>
    {/if}
    <button class="z-icon" aria-label="Dismiss" onclick={()=>toast=''}><X size={15}/></button></div>
{/if}
<style>
  .pending-input {color:var(--accent);background:var(--hover);white-space:nowrap;font-size:13px}
  .app {--bar:46px;display:flex; height:100%; isolation:isolate; padding:var(--bar) 6px 6px 0; background:var(--panel)}
  main,.body,aside {display:flex; flex-direction:column; min-height:0; background:var(--bg)}
  main {container-type:inline-size; --gutter:clamp(16px,3cqw,32px);margin-left:6px}
  .sidebar + main {margin-left:0}
  main,aside {border:1px solid var(--line); border-radius:11px; overflow:hidden;box-shadow:0 1px 2px #00000006}
  .body {position:relative;isolation:isolate}
  .sidebar {position:relative;width:var(--sidebar-width); flex:none; max-width:92vw}
  .resize.nav-resize {left:auto;right:-4px}
  .top {position:fixed;inset:0 0 auto;height:var(--bar);padding:0 8px;gap:3px;user-select:none;z-index:4}
  .brand {flex:none;gap:7px;padding-right:8px}
  .brand.expanded {width:calc(var(--sidebar-width) - 11px)}
  .brand strong {font:650 16px var(--display);letter-spacing:-.7px;margin-right:auto}
  .brand img {margin-left:3px}
  .thread-title {min-width:0;max-width:70%;font-size:13px;font-weight:550;border-radius:6px;padding:6px 9px;gap:6px}
  .thread-title :global(svg) {color:var(--muted)}
  button.thread-title:is(:hover,:global([aria-expanded=true])) {background:var(--hover)}
  .top > .z-fill {flex:1 0 32px;align-self:stretch}
  .scratch {padding:5px 7px; border-radius:6px; font-size:12px; color:var(--muted);white-space:nowrap}
  .scratch:hover {background:var(--hover); color:var(--text)}
  .origin {color:var(--muted); font-size:12px; align-self:flex-start; margin:6px 24px; max-width:calc(100% - 48px)}
  .origin:hover {color:var(--accent)}
  .actions {gap:1px;flex:none}
  .changes {margin-left:2px}
  .changes.chosen {background:var(--hover);color:var(--text)}
  .studio-toggle {margin-right:4px;font-size:12px;gap:6px;flex:none}
  .studio-toggle.chosen {border-color:var(--accent-soft)}
  .studio-toggle b {border-radius:6px;background:var(--action);color:white;padding:0 5px}
  .studio-toggle i {width:6px;height:6px;border-radius:50%;background:#34bb87}
  .stage {container-type:inline-size;display:flex;overflow:hidden;border:1px solid var(--line);border-radius:11px;margin-left:6px;background:var(--bg)}
  .studio main {flex:0 0 clamp(314px,30vw,540px);--reading:14px}
  .studio .body.home::before {display:none}
  .studio .body.home::after {order:1}
  .studio .bottom {order:2}
  .studio-agent {padding:0 15px;height:46px;border-bottom:1px solid var(--line);font-weight:580;font-size:13px;flex:none}
  .studio-agent .z-clip {color:var(--muted);font-weight:450;font-size:12px}
  .studio-hint {margin:22px 18px;font-size:14px}
  .studio-hint p {font-size:13px;line-height:1.6;color:var(--muted);margin-top:7px}
  .state {color:var(--muted); font-size:12px; white-space:nowrap; margin-right:11px}
  .state.z-danger {color:var(--danger)}
  .state.hot,.chosen {color:var(--accent)}
  .chosen {background:var(--accent-soft)}
  .bottom {padding:10px var(--gutter) 16px; flex:none; max-height:68vh; overflow-x:hidden; overflow-y:auto; overscroll-behavior:none}
  .home {overflow-x:hidden; overflow-y:auto; overscroll-behavior:none; --column:730px}
  .illustrated {
    --shade:linear-gradient(180deg,#0c123008 10%,#05071a12 23%,#040716a8 50%,#050612ef 100%);
    background:var(--shade),url('/observatory.webp') center top / cover no-repeat,var(--bg)
  }
  .illustrated:not(.home) {
    --shade:linear-gradient(#070911e8,#070911e8);
    color:var(--text);
  }
  .illustrated:not(.home) {--secondary:color-mix(in srgb,var(--text) 30%,var(--muted))}
  .illustrated:not(.home) :global(.timeline) {--muted:var(--secondary)}
  .home::before,.home::after {content:'';flex:1 0 32px}
  .home.illustrated::before {flex-grow:1.35}
  .home :global(textarea) {min-height:67px}
  .home .bottom {max-height:none;overflow:visible;animation:z-in .18s ease-out}
  /* A restored thread should never flash the bright empty workspace. */
  .body.initializing {background:var(--bg)}
  .initializing .bottom {opacity:0; animation:none; pointer-events:none}
  .home.illustrated :global(.context) {color:#fff; text-shadow:0 1px 3px #04071970}
  .illustrated :global(.context kbd) {color:white;background:#ffffff20}
  .illustrated :global(.context button.inline:is(:hover,[aria-expanded=true])) {background:#ffffff21;color:white}
  .illustrated :global(.box) {box-shadow:0 12px 34px #04071644,0 2px 4px #04071621}
  .illustrated :global(.warning) {background:var(--raised);border-radius:8px}
  .strip {max-width:var(--column); width:100%; margin:0 auto 10px; flex-wrap:wrap; padding:9px 12px; background:var(--panel); border-radius:10px; font-size:13px; overflow-wrap:anywhere}
  .scrim {position:fixed; inset:var(--bar) 0 0; z-index:2; background:#0e16152c; cursor:default}
  .overlay {position:fixed; inset:var(--bar) auto 0 0; z-index:3; box-shadow:var(--shadow); animation:z-in .14s ease-out}
  aside {position:relative; margin-left:5px; flex:none; min-width:min(340px,100vw); max-width:100vw; animation:z-slide .16s ease-out}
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
  @media (max-width:1000px) {
    .state{display:none}
    .actions,.top {gap:0}
  }
</style>
