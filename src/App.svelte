<script lang="ts">
  import './zero.css'
  import { onMount, tick, untrack } from 'svelte'
  import {
    Activity,
    CalendarClock,
    ChevronRight,
    Ellipsis,
    Folder,
    FolderOpen,
    GitCompare,
    PanelLeft,
    PanelsTopLeft,
    Plus,
    RefreshCw,
    SquarePen,
    X,
  } from 'lucide-svelte'
  import { call, on } from './bridge'
  import {
    captions,
    isBusy,
    labels,
    matchKey,
    preferences,
    reason,
    type Action,
    type Project,
    type SessionEvent,
    type Thread,
  } from './session'
  import { Workspace } from './workspace.svelte'
  import Composer from './Composer.svelte'
  import Timeline from './Timeline.svelte'
  import Sidebar from './Sidebar.svelte'
  import Palette from './Palette.svelte'
  import Modal from './Modal.svelte'
  import Manage from './Manage.svelte'
  import Settings from './Settings.svelte'
  import Mark from './Mark.svelte'
  import ActivityPanel from './ActivityPanel.svelte'

  type Overlay = 'search' | 'settings' | 'choose' | 'scratch' | 'manage' | 'close' | 'acknowledge'
  type Panel = 'activity' | 'changes' | 'visual' | 'automation'
  type WindowEvent = { kind: 'focus' | 'close'; threadId?: string; busy?: boolean }
  const panels = [
    { id: 'activity', name: 'Activity', icon: Activity },
    { id: 'changes', name: 'Changes and files', icon: GitCompare },
    { id: 'visual', name: 'Visual workspace', icon: PanelsTopLeft },
    { id: 'automation', name: 'Automation', icon: CalendarClock },
  ] as const
  let prefs = $state(preferences())
  let overlay = $state<Overlay>(),
    panel = $state<Panel>(),
    target = $state<Thread | Project>()
  let width = $state(window.innerWidth),
    smallNav = $state(false),
    drawer = $state<HTMLElement>(),
    nav = $state<HTMLElement>()
  let dark = $state(window.matchMedia('(prefers-color-scheme: dark)').matches)
  let html = $state(''),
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
  let unbound = $state(false),
    workRunning = $state(false)
  const workspace = new Workspace(
    untrack(() => prefs),
    notify,
  )
  const data = $derived(workspace.data)
  const thread = $derived(workspace.thread)
  const project = $derived(data.projects.find((p) => p.id === thread?.projectId))
  const busy = $derived(!!thread && isBusy(thread.status))
  const narrow = $derived(width < 890)
  const showNav = $derived(narrow ? smallNav : prefs.sidebar)
  const floating = $derived(width - (showNav ? 258 : 0) < prefs.width + 480)
  const review = $derived(thread?.status === 'needsReview')
  const origin = $derived(data.threads.find((t) => t.id === thread?.parentId))
  const home = $derived(!thread || (thread.status === 'idle' && !workspace.jump))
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
          html = ''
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
    ...(thread
      ? panels.map((p) => ({
          name: p.name,
          key: p.id === 'activity' || p.id === 'changes' ? prefs.bindings[p.id] : undefined,
          run: () => togglePanel(p.id),
        }))
      : []),
    ...(thread ? [{ name: 'Manage task', run: () => thread && manage(thread) }] : []),
  ])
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
    overlay = view
    if (view === 'scratch') scratch = ''
  }
  function manage(t: Project | Thread) {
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
    } else prefs.sidebar = !prefs.sidebar
  }
  function closePanel() {
    panel = undefined
    html = ''
    const focus = previousFocus
    void tick().then(() => (focus?.isConnected ? focus.focus({ preventScroll: true }) : composer?.focus()))
  }
  function revealPanel(id: Panel) {
    if (!thread) {
      show('choose')
      return
    }
    if (!panel) previousFocus = document.activeElement as HTMLElement
    smallNav = false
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
      panel = undefined
      html = ''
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
    html = ''
    workspace.select()
    focusComposer()
  }
  async function start(p: Project) {
    const t = await call<Thread>('session', 'create', { projectId: p.id })
    if (!thread) composer.adopt(t)
    workspace.append([t])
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
  function choose() {
    show('choose')
  }
  async function ensure(): Promise<Thread> {
    if (thread) return thread
    choose()
    throw Error('Choose a folder or start a scratch task before sending.')
  }
  async function remove(id: string) {
    await composer.flush()
    await call('session', 'delete', { threadId: id })
    composer.forget(id)
    if (workspace.active === id) reset()
    await workspace.refresh()
  }
  async function recover(action: 'acknowledge' | 'reconcile') {
    if (!thread || recovering) return
    recovering = true
    try {
      await call('session', action, { threadId: thread.id })
      dismiss()
      workspace.revision++
      await workspace.refresh()
    } catch (e) {
      if (overlay) dialogError = reason(e)
      else report(e)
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
        const tasks = data.threads.filter((t) => !t.archived)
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
    const session = on<SessionEvent>('session', workspace.receive).catch(report)
    let disposed = false
    const loaded = session.then(async () => {
      if (!disposed) await workspace.refresh()
    })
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
      cancelAnimationFrame(frame)
      clearTimeout(timer)
      theme.removeEventListener('change', updateTheme)
      void shell.then((off) => off?.())
      void session.then((off) => off?.())
    }
  })
</script>

<svelte:window bind:innerWidth={width} onkeydown={keydown} onfocus={workspace.markRead}/>
<div class="app">
  {#if showNav}
    {#if narrow}<button class="scrim" aria-label="Hide navigation" onclick={toggleNav}></button>{/if}
    <div class={['sidebar',{overlay:narrow}]} bind:this={nav} inert={!!panel&&floating}>
      <Sidebar {data} bind:prefs active={workspace.active} {action} {open} start={p=>void create(p)} {manage} project={manage}/>
    </div>
  {/if}
  <main class="z-fill" inert={narrow&&smallNav||!!panel&&floating}>
    <header class="top z-flex">
      {#if !showNav}<button class="z-icon" aria-label="Show sidebar" onclick={toggleNav}><PanelLeft size={17}/></button>{/if}
      {#if thread}
        {#if project}<button class="project z-clip" title={project.cwd} onclick={()=>project&&manage(project)}>{project.name}</button><ChevronRight class="crumb" size={14}/>{/if}
        <button class="title z-clip" title={thread.title} onclick={()=>thread&&manage(thread)}>{thread.title}</button>
        <button class="z-icon" aria-label="Manage current task" onclick={()=>thread&&manage(thread)}><Ellipsis size={17}/></button>
        <div class="z-fill"></div>
        {#if thread.status!=='idle'}
          <span class={['state',{hot:busy,'z-danger':review||thread.status==='failed'}]} role="status">{labels[thread.status]}</span>
        {/if}
        <div class="actions z-flex">
          {#each panels as p}
            <button class={['z-icon',{chosen:panel===p.id}]}  title={p.name} aria-label={p.name} aria-pressed={panel===p.id} onclick={()=>togglePanel(p.id)}><p.icon size={17}/></button>
          {/each}
        </div>
      {:else}
        <span class="title">New task</span>
        <div class="z-fill"></div>
        <button class="scratch z-flex" onclick={()=>show('scratch')}><SquarePen size={15}/>Start a scratch task</button>
      {/if}
    </header>
    {#if workspace.failure}
      <div class="strip z-flex" role="alert"><span class="z-fill">{workspace.failure}</span><button class="z-btn" onclick={workspace.refresh}><RefreshCw size={14}/>Retry</button></div>
    {/if}
    {#if origin}
      <button class="origin z-clip" onclick={()=>origin&&open(origin.id)}
        title={thread?.forkTurnId?'Inherited Codex context through turn '+thread.forkTurnId:'Return to parent task'}>
        {thread?.forkTurnId?'Forked from':'Child of'} {origin.title}
      </button>
    {/if}
    <div class={['body z-fill',{home}]}>
      {#if home}
        <div class="welcome">
          <Mark/>
          <h1>{thread?'What’s the task?':'What should we work on?'}</h1>
          {#if thread}<button class="path z-clip" title="Show in Explorer" onclick={()=>call('shell','reveal',{path:thread?.cwd}).catch(report)}>{thread.cwd}</button>{/if}
        </div>
      {:else if thread}
        {#key thread.id}
          <Timeline {thread} {notify} jump={workspace.jump} revision={workspace.revision} refresh={workspace.refresh}
            requests={data.requests.filter(r=>r.threadId===thread?.id)} preview={code=>{html=code;revealPanel('visual')}}/>
        {/key}
      {/if}
      <div class="bottom">
        {#if review}
          <div class="strip z-flex">
            <button class="z-btn" disabled={recovering} onclick={()=>recover('reconcile')}>Check with Codex</button>
            <button class="z-btn" onclick={()=>revealPanel('changes')}>Inspect changes</button>
            <button class="z-btn" disabled={recovering} onclick={()=>show('acknowledge')}>Record uncertainty…</button>
          </div>
        {:else if thread?.archived}
          <div class="strip z-flex"><span class="z-fill">Archived task</span><button class="z-btn" onclick={()=>thread&&manage(thread)}>Manage</button></div>
        {/if}
        <Composer bind:this={composer} {thread} models={data.models} queue={data.queue.filter(q=>q.threadId===thread?.id)}
          {notify} refresh={workspace.refresh} revision={workspace.revision} {ensure} {choose} accountReady={!!(data.connected&&data.account)}
          connect={()=>{show('settings');connectOnOpen=true}} sendKey={prefs.bindings.send} stopKey={prefs.bindings.stop}/>
      </div>
    </div>
  </main>
  {#if panel&&thread}
    {#if floating}<button class="scrim" aria-label="Dismiss panel" onclick={closePanel}></button>{/if}
    <aside bind:this={drawer} aria-label={selected?.name} class={{overlay:floating}} style:width={prefs.width+'px'}>
      <input class="resize" aria-label="Panel width" type="range" min="340" max="760" step="8" bind:value={prefs.width}
        onpointerdown={e=>{ e.preventDefault();e.currentTarget.setPointerCapture(e.pointerId) }}
        onpointermove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))prefs.width=Math.max(340,Math.min(760,width-e.clientX))}}/>
      <div class="panel-title z-flex">
        <strong class="z-fill">{selected?.name}</strong>
        <button class="z-icon" aria-label="Close panel" onclick={closePanel}><X size={17}/></button>
      </div>
      <div class="content z-fill">
        {#key thread.id}
          {#if panel==='activity'}
            <ActivityPanel {thread} {data} {inspect} {open} {notify} refresh={workspace.refresh} compose={props.compose} showChanges={()=>revealPanel('changes')}/>
          {:else if panel==='changes'}
            {#await import('./GitPanel.svelte') then module}
              <module.default {...props} openWorkspace={path=>void create(undefined,path)}/>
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
{#if overlay==='search'}
  <Palette {data} {commands} close={dismiss} {open} choose={id=>void create(data.projects.find(p=>p.id===id))}/>
{:else if overlay==='settings'}
  <Settings {data} {connectOnOpen} bind:prefs bind:loginId active={thread?.id} close={dismiss} refresh={workspace.refresh} {notify}/>
{:else if overlay==='manage'&&target}
  <Manage {target} close={dismiss} refresh={workspace.refresh} {remove}/>
{:else if overlay==='choose'}
  <Modal title="Choose a workspace" close={()=>!creating&&dismiss()}>
    <button class="z-row" data-focus disabled={creating} onclick={()=>create()}><FolderOpen size={16}/>Open folder…</button>
    <button class="z-row" disabled={creating} onclick={()=>show('scratch')}><Plus size={16}/>Start a scratch task</button>
    {#if data.projects.length}<hr class="z-rule"/>{/if}
    {#each data.projects as p (p.id)}
      <button class="z-row" disabled={creating} onclick={()=>create(p)} title={p.cwd}>
        <Folder size={16}/><span class="z-clip">{p.name}<small class="z-mute z-clip">{p.cwd}</small></span>
      </button>
    {/each}
    {#if dialogError}<p role="alert">{dialogError}</p>{/if}
  </Modal>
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
    <div class="z-flex"><button class="z-btn" data-focus onclick={dismiss}>Cancel</button>
      <button class="z-primary" disabled={recovering} onclick={()=>recover('acknowledge')}>Record uncertainty</button></div>
  </Modal>
{/if}
{#if toast}
  <div class="toast z-flex" role="status"><span class="z-fill">{toast}</span>
    <button class="z-icon" aria-label="Dismiss" onclick={()=>toast=''}><X size={15}/></button></div>
{/if}
<style>
  .app {display:flex; height:100%; isolation:isolate}
  main,.body,aside {display:flex; flex-direction:column; min-height:0; background:var(--bg)}
  main {container-type:inline-size}
  .sidebar {width:254px; flex:none; max-width:92vw}
  .top {padding:0 18px; min-height:59px; gap:5px; user-select:none}
  .project,.title,.scratch,.path {padding:5px 7px; border-radius:7px; font-size:13px; color:var(--muted)}
  .project {max-width:26%}
  .title {font-size:14px; font-weight:600; letter-spacing:-.18px; color:var(--text); text-align:left}
  button:is(.project,.title,.scratch,.path):hover {background:var(--hover); color:var(--text)}
  .top :global(.crumb) {color:var(--muted); flex:none}
  .origin {color:var(--muted); font-size:12px; align-self:flex-start; margin:-8px 24px 6px; max-width:calc(100% - 48px)}
  .origin:hover {color:var(--accent)}
  .actions {gap:6px}
  .state {color:var(--muted); font-size:12px; white-space:nowrap; margin-right:11px}
  .state.z-danger {color:var(--danger)}
  .state.hot,.chosen {color:var(--accent)}
  .chosen {background:var(--accent-soft)}
  .bottom {padding:10px 24px 18px; flex:none; max-height:68vh; overflow:auto}
  .home {overflow:auto; padding-bottom:10vh}
  .home::before,.home::after {content:''; flex:1}
  .welcome {text-align:center; padding:12px 18px 19px; animation:z-in .22s ease-out}
  h1 {font:570 clamp(25px,4cqw,34px)/1.22 var(--display); letter-spacing:-.04em; margin:16px 0 0}
  .path {max-width:100%; margin-top:8px; font-size:13px}
  .home .bottom {max-height:none; overflow:visible}
  .strip {max-width:var(--column); width:100%; margin:0 auto 10px; flex-wrap:wrap; padding:9px 12px; background:var(--panel); border-radius:10px; font-size:13px; overflow-wrap:anywhere}
  .scrim {position:fixed; inset:0; z-index:2; background:#0e16152c; cursor:default}
  .overlay {position:fixed; inset:0 auto 0 0; z-index:3; box-shadow:var(--shadow); animation:z-in .14s ease-out}
  aside {position:relative; border-left:1px solid var(--line); flex:none; min-width:min(340px,100vw); max-width:100vw; animation:z-slide .16s ease-out}
  aside.overlay {left:auto; right:0; max-width:min(94vw,760px)}
  .panel-title {min-height:54px; justify-content:space-between; padding:0 12px 0 18px}
  .panel-title strong {font-weight:600; letter-spacing:-.2px}
  .content {min-height:0; overflow:hidden}
  .resize {position:absolute; inset:0 auto 0 -4px; z-index:2; appearance:none; width:8px; height:100%; margin:0; background:transparent; cursor:ew-resize; touch-action:none; opacity:0}
  .resize:is(:hover,:focus-visible,:active) {opacity:1; background:linear-gradient(90deg,transparent 3px,var(--accent) 3px 5px,transparent 5px)}
  .resize::-webkit-slider-thumb {appearance:none}
  .toast {position:fixed; left:50%; bottom:20px; transform:translateX(-50%); padding:6px 7px 6px 16px; max-width:min(92vw,660px); max-height:40vh; overflow:auto; border:1px solid var(--line); border-radius:12px; background:var(--raised); box-shadow:var(--shadow); z-index:10; font-size:13px; overflow-wrap:anywhere}
  small {display:block}
  p[role=alert] {color:var(--danger); overflow-wrap:anywhere}
  @container (max-width:620px) {
    .project,.top :global(.crumb) {display:none}
    .top {padding:0 10px; gap:3px}
    .bottom {padding-inline:14px}
    .actions {gap:0}
  }
  @container (max-width:405px){.state{display:none}.title{font-size:13px}}
  @media(max-height:580px){.home{padding-bottom:0}.welcome{padding-top:0;padding-bottom:8px}.top{min-height:47px}}
</style>
