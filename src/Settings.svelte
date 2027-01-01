<script lang="ts">
  import { onMount, tick } from 'svelte'
  import {
    Bot, ChevronRight, ExternalLink, Info, Keyboard, Lock, MessagesSquare, Palette, PenLine,
    RefreshCw, RotateCcw, Search, Settings2, ShieldCheck, ShieldOff, X,
  } from 'lucide-svelte'
  import Picker from './Picker.svelte'
  import Updates from './Updates.svelte'
  import Usage from './Usage.svelte'
  import { call } from './bridge'
  import { permissionOptions } from './permissions'
  import {
    reason, shortcut, bindingError, keys, captions, defaults,
    type Action, type Permission, type Preferences, type Snapshot,
  } from './session'

  let {
    data,
    prefs = $bindable(),
    close,
    refresh,
    notify,
    loginId = $bindable(),
    active,
    connectOnOpen = false,
    usageOnOpen = false,
  }: {
    data: Snapshot
    prefs: Preferences
    close: () => void
    refresh: () => Promise<void>
    notify: (s: string) => void
    loginId: string
    active?: string
    connectOnOpen?: boolean
    usageOnOpen?: boolean
  } = $props()

  const pages = [
    { name:'General', icon:Settings2, group:'Preferences' },
    { name:'Appearance', icon:Palette, group:'Preferences' },
    { name:'Keybindings', icon:Keyboard, group:'Preferences' },
    { name:'Providers', icon:Bot, group:'Agents' },
    { name:'Threads', icon:MessagesSquare, group:'Agents' },
    { name:'About', icon:Info, group:'More' },
  ]
  const actions = (Object.keys(keys) as Action[]).sort((a,b) => captions[a].localeCompare(captions[b]))
  const entries = [
    ['General', 'tray', 'Keep running in system tray', 'close background'],
    ['General', 'notifications', 'Thread notifications', 'system alerts desktop'],
    ['Appearance', 'appearance', 'Color scheme', 'theme light dark system mode'],
    ['Appearance', 'density', 'Sidebar thread rows', 'density compact detailed'],
    ['Appearance', 'size', 'Text size', 'font typography messages'],
    ['Keybindings', 'shortcuts', 'Keybindings', 'keyboard shortcuts'],
    ...actions.map(action => ['Keybindings', 'key-'+action, captions[action], keys[action]]),
    ['Providers', 'codex', 'ChatGPT account', 'sign in login connect Codex'],
    ['Providers', 'usage', 'Usage', 'Codex ChatGPT tokens context limits'],
    ['Threads', 'permissions', 'Permissions', 'new thread default supervised auto accept edits full access'],
    ['Threads', 'follow-ups', 'Follow-up behavior', 'steer queue follow-up'],
    ['Threads', 'suggestions', 'Suggest next prompt', 'suggestions text generation predictions'],
    ['About', 'version', 'Version', 'app updates'],
  ]
  let dialog: HTMLDialogElement
  let search: HTMLInputElement
  let mounted = false
  let backdrop = false
  let page = $state('General')
  let query = $state('')
  let compactSearch = $state(false)
  let resultIndex = $state(0)
  let busy = $state('')
  let error = $state('')
  let project = $state('')
  let keyQuery = $state('')
  let recording = $state<Action>()
  let draft = $state('')
  let signInUrl = $state('')
  const results = $derived(entries.filter(entry => matches(entry.join(' '), query)))
  const filtered = $derived(actions.filter(action => matches(captions[action]+' '+prefs.bindings[action], keyQuery)))
  const choices = $derived(permissionOptions(data))
  const mode = $derived(data.permissionDefaults?.[project] ?? data.permissionDefaults?.[''] ?? 'edits')
  const selected = $derived(choices.find(option => option.value === mode) ?? choices[0])
  const modeIcons = { supervised:Lock, edits:PenLine, auto:ShieldCheck, full:ShieldOff }
  const ModeIcon = $derived(modeIcons[selected.value])
  const threadUsage = $derived(data.threads.find(t => t.id === active)?.usage)

  onMount(() => {
    mounted = true
    if (usageOnOpen) {
      page='Providers'
      void tick().then(()=>document.getElementById('usage')?.focus())
    } else if (connectOnOpen) {
      page = 'Providers'
      if (!data.connected) void run('connect', connect)
    }
    dialog.showModal()
    dialog.focus()
    return () => {
      mounted = false
      dialog.close()
    }
  })

  function matches(value: string, input: string) {
    const text = value.toLowerCase()
    return input.trim().toLowerCase().split(/\s+/).every(word => text.includes(word))
  }
  async function navigate(name: string, id?: string) {
    page = name
    query = keyQuery = error = ''
    recording = undefined
    compactSearch = false
    await tick()
    if (!id) return
    const row = document.getElementById(id)
    row?.focus({ preventScroll:true })
    row?.scrollIntoView({ block:'center' })
    row?.animate?.([{ backgroundColor:'var(--selected)' }, { backgroundColor:'transparent' }], 1200)
  }
  async function focusSearch() {
    compactSearch = window.innerWidth < 768
    await tick()
    search.focus()
    search.select()
  }
  function keydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing) return
    if (event.key === 'Escape' && (query || compactSearch)) {
      event.preventDefault()
      query = ''
      compactSearch = false
      dialog.focus()
    } else if (event.key === '/' && !event.ctrlKey && !event.altKey && !event.metaKey && !(event.target instanceof HTMLInputElement)) {
      event.preventDefault()
      void focusSearch()
    } else if (event.target === search && query.trim() && results.length) {
      if (event.key === 'Enter') {
        event.preventDefault()
        const [name,id] = results[resultIndex]
        void navigate(name,id)
      } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
        event.preventDefault()
        resultIndex = (resultIndex + (event.key === 'ArrowUp' ? -1 : 1) + results.length) % results.length
        document.getElementById('result-'+resultIndex)?.scrollIntoView({ block:'nearest' })
      }
    }
  }
  function navigateByKey(event: KeyboardEvent, index: number) {
    const next = { ArrowUp:index-1, ArrowDown:index+1, Home:0, End:pages.length-1 }[event.key]
    if (next == null) return
    event.preventDefault()
    document.getElementById('page-'+pages[(next+pages.length)%pages.length].name)?.focus()
  }
  async function run(label: string, job: () => Promise<unknown>) {
    if (busy) return
    busy = label
    error = ''
    const source = page
    try {
      await job()
    } catch (cause) {
      if (mounted && source === page) error = reason(cause)
      else notify(reason(cause))
    } finally {
      busy = ''
    }
  }
  function savePermission(permission: Permission | null) {
    void run('permission', async () => {
      await call('session','permissionDefault',{ projectId:project || undefined, permission })
      await refresh()
    })
  }
  function notifications(value: string) {
    const enabled = value === 'notifications'
    void run('notify', async () => {
      await call('shell','notifications',{ enabled })
      prefs.notifications = enabled
    })
  }
  async function connect() {
    await call('session','connect')
    await refresh()
    if (data.account) loginId = signInUrl = ''
  }
  async function login() {
    if (!data.connected) await connect()
    if (data.account) return
    const reply = await call<{ loginId:string; authUrl:string }>('session','login')
    loginId = reply.loginId
    signInUrl = reply.authUrl
    await call('shell','open',{ path:signInUrl })
  }
  function record(event: KeyboardEvent, action: Action) {
    if (event.key === 'Tab') return
    event.preventDefault()
    event.stopPropagation()
    if (event.key === 'Escape') {
      recording = undefined
      error = ''
      return
    }
    const key = shortcut(event)
    if (!key) return
    error = bindingError(prefs.bindings, action, key)
    draft = error ? '' : key
  }
  function saveKey(action: Action, key: string) {
    error = bindingError(prefs.bindings, action, key)
    if (error) return
    prefs.bindings = { ...prefs.bindings, [action]:key }
    recording = undefined
  }
</script>

{#snippet reset(label: string, action: () => void)}
  <button class="z-icon reset" aria-label={label} title={label} onclick={action} disabled={!!busy}><RotateCcw size={12}/></button>
{/snippet}

{#snippet wireframe(dark: boolean, split: boolean)}
  <span class={['wire',{dark,split}]}>
    <i class="sidebar"></i><i class="find"></i><i class="thread"></i>
    <i class="bubble"></i><i class="reply"></i>
    <i class="composer"></i>
    <i class="popup">
      {#each ['#34d399','var(--send)','#fbbf24'] as color}
        <i style:background={color}></i>
      {/each}
    </i>
  </span>
{/snippet}

<dialog bind:this={dialog} aria-label="Settings" data-app-modal onkeydown={keydown}
  oncancel={e => { e.preventDefault(); close() }}
  onpointerdown={e => backdrop = e.target === dialog}
  onpointerup={e => { if (backdrop && e.target === dialog) close(); backdrop = false }}>
  <div class="settings">
    <nav aria-label="Settings sections" class={{expanded:compactSearch}}>
      <button class="compact z-icon" aria-label="Search settings" onclick={focusSearch}><Search size={16}/></button>
      <div class="search">
        <Search size={16}/>
        <input type="text" bind:this={search} bind:value={query} oninput={() => resultIndex = 0}
          placeholder="Search" aria-label="Search settings" role="combobox" aria-autocomplete="list"
          aria-expanded={!!query.trim() && !!results.length} aria-controls={query.trim() ? 'results' : undefined}
          aria-activedescendant={query.trim() && results.length ? 'result-'+resultIndex : undefined}/>
        {#if query || compactSearch}
          <button class="z-icon reset" aria-label="Clear settings search" onclick={() => { query = ''; compactSearch = false }}>
            <X size={12}/>
          </button>
        {:else}<kbd>/</kbd>{/if}
      </div>
      {#if query.trim()}
        <div role="listbox" id="results" aria-label="Settings search results">
          {#each results as [name,id,title],i}
            <button class="result" role="option" tabindex="-1" id={'result-'+i} aria-selected={resultIndex === i}
              onmousemove={() => resultIndex = i} onclick={() => navigate(name,id)}>
              <span>{title}</span><small>{name}</small>
            </button>
          {/each}
        </div>
        {#if !results.length}<p role="status">No settings found</p>{/if}
      {:else}
        {#each ['Preferences','Agents','More'] as group}
          <div class="group" role="group" aria-label={group}>
            {#if group === 'Agents'}<h4>{group}</h4>{/if}
            {#each pages as item,i}
              {#if group === item.group}
                <button class="z-row" id={'page-'+item.name} aria-label={item.name} title={item.name}
                  aria-current={page === item.name ? 'page' : undefined}
                  onclick={() => navigate(item.name)} onkeydown={e => navigateByKey(e,i)}>
                  <item.icon size={16}/><span>{item.name}</span>
                </button>
              {/if}
            {/each}
          </div>
        {/each}
      {/if}
    </nav>
    <div class="pane">
      <header class="z-flex">
        <span>Settings</span><ChevronRight size={14}/><h1 class="z-fill">{page}</h1>
        <button class="z-icon" aria-label="Close" onclick={close}><X size={16}/></button>
      </header>
      {#key page}
        <div class="scroll">
          <div class="content">
            {#if page === 'General'}
              <section>
                <h2>System tray</h2>
          <div class="row" id="tray" tabindex="-1">
            <h3>Keep running in system tray</h3>
            <input type="checkbox" role="switch" aria-label="Keep running in system tray" bind:checked={prefs.keepRunningInTray}/>
          </div>
          <h2>Notifications</h2>
                <div class="card">
                  <div class="row" id="notifications" tabindex="-1">
                    <div>
                      <h3>Thread notifications</h3>
                      <p>System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while T3 Code is open.</p>
                    </div>
                    <div class="wide">
                      <Picker label="Thread notifications" disabled={!!busy} value={prefs.notifications ? 'notifications' : 'off'}
                        options={[{ value:'off', label:'Off' },{ value:'notifications', label:'Notifications only' }]}
                        onchange={notifications}/>
                    </div>
                  </div>
                </div>
              </section>
            {:else if page === 'Appearance'}
              <section id="appearance" tabindex="-1">
                <h2>Color scheme</h2>
                <div class="tiles" role="group" aria-label="Appearance mode">
                  {#each ['system','light','dark'] as mode}
                    <button aria-pressed={prefs.theme === mode} aria-label={mode === 'system' ? 'Follow the system appearance' : 'Use '+mode+' mode'}
                      onclick={() => prefs.theme = mode as Preferences['theme']}>
                      <span class="preview" aria-hidden="true">
                        {#if mode !== 'dark'}{@render wireframe(false, mode === 'system')}{/if}
                        {#if mode !== 'light'}{@render wireframe(true, mode === 'system')}{/if}
                      </span>
                      {mode === 'system' ? 'System' : mode === 'light' ? 'Light' : 'Dark'}
                    </button>
                  {/each}
                </div>
              </section>
              <section>
                <h2>Interface</h2>
                <div class="card">
                  <div class="row" id="density" tabindex="-1">
                    <div>
                      <h3>Sidebar thread rows
                        {#if prefs.density !== defaults.density}
                          {@render reset('Reset thread density to default', () => prefs.density = defaults.density)}
                        {/if}
                      </h3>
                      <p>Choose whether thread rows show a preview of the latest reply.</p>
                    </div>
                    <Picker label="Thread density" value={prefs.density} onchange={v => prefs.density = v}
                      options={[{value:'detailed',label:'Detailed'},{value:'compact',label:'Compact'}] as const}/>
                  </div>
                </div>
              </section>
              <section>
                <h2>Typography</h2>
                <div class="card">
                  <div class="row" id="size" tabindex="-1">
                    <h3>Text size
                      {#if prefs.size !== defaults.size}
                        {@render reset('Reset text size to default', () => prefs.size = defaults.size)}
                      {/if}
                    </h3>
                    <label class="z-flex">
                      <input type="range" min="13" max="22" step="1" aria-label="Text size" bind:value={prefs.size}/>
                      {prefs.size}px
                    </label>
                  </div>
                </div>
              </section>
            {:else if page === 'Keybindings'}
              <section id="shortcuts" tabindex="-1">
                <h2>Keybindings</h2>
                <label class="key-search z-field z-flex">
                  <Search size={16}/>
                  <input placeholder="Search keybindings" aria-label="Search keybindings" bind:value={keyQuery}
                    oninput={() => { recording = undefined; error = '' }}/>
                </label>
                <div class="card">
                  {#each filtered as action (action)}
                    {const custom = $derived(prefs.bindings[action] !== keys[action])}
                    <div class="row binding" tabindex="-1" id={'key-'+action}>
                      <h3>{captions[action]}{#if custom}<small>User</small>{/if}</h3>
                      <div class="z-flex">
                        {#if custom}
                          {@render reset('Reset to default', () => saveKey(action, keys[action]))}
                        {/if}
                        {#if recording === action}
                          <input class="z-field capture" readonly aria-label={'Keybinding for '+captions[action]} placeholder="Press shortcut"
                            value={draft} onkeydown={event => record(event,action)}/>
                          <button class="z-btn" onclick={() => { recording = undefined; error = '' }}>Cancel</button>
                          <button class="z-primary" disabled={!draft} onclick={() => saveKey(action,draft)}>Save</button>
                        {:else}
                          <button class="key" aria-label={'Edit shortcut for '+captions[action]+': '+prefs.bindings[action]}
                            onclick={async () => {
                              recording = action
                              draft = error = ''
                              await tick()
                              dialog.querySelector<HTMLInputElement>('.capture')?.focus()
                            }}>
                            {#each prefs.bindings[action].split('+') as key}<kbd>{key}</kbd>{/each}
                          </button>
                        {/if}
                      </div>
                    </div>
                  {:else}
                    <p class="empty">No keybindings match your search.</p>
                  {/each}
                </div>
              </section>
            {:else if page === 'Providers'}
              <section>
                <h2>Codex</h2>
                <div class="card">
                  <div class="row" id="codex" tabindex="-1">
                    <div>
                      <h3>ChatGPT account</h3>
                      <p role="status">
                        {#if data.connected && data.account}{data.account}
                        {:else if loginId}Waiting for you to finish in your browser…
                        {:else if busy === 'login'}Starting sign-in…
                        {:else if busy === 'connect'}Preparing sign-in…
                        {:else}Use your ChatGPT subscription.{/if}
                      </p>
                      {#if !data.connected && !busy}
                        <button class="download" onclick={() => run('help', () => call('shell','open',{ path:'https://developers.openai.com/codex/cli/' }))}>
                          Codex download <ExternalLink size={12}/>
                        </button>
                      {/if}
                    </div>
                    <div class="controls">
                      {#if data.connected && data.account}
                        <button class="z-btn" disabled={!!busy} onclick={() => run('connect', connect)}><RefreshCw size={14}/>Refresh</button>
                      {:else if loginId}
                        {#if signInUrl}
                          <button class="z-btn" disabled={!!busy} onclick={() => run('open',() => call('shell','open',{ path:signInUrl }))}>Open sign-in page</button>
                        {/if}
                        <button class="z-btn" disabled={!!busy} onclick={() => run('connect',connect)}>Retry connection</button>
                        <button class="z-btn" aria-label="Cancel sign-in" disabled={!!busy} onclick={() => run('cancel',async () => {
                          await call('session','cancelLogin',{ loginId })
                          loginId = signInUrl = ''
                        })}>Cancel</button>
                      {:else}
                        <button class="z-primary" disabled={!!busy} onclick={() => run('login',login)}>Continue with ChatGPT</button>
                      {/if}
                    </div>
                  </div>
                </div>
              </section>
              <section id="usage" tabindex="-1">
                <h2>Usage</h2>
                <div class="card usage">
                  {#if threadUsage || data.rateLimits}
                    <Usage usage={threadUsage} limits={data.rateLimits}/>
                  {:else}<p>Usage unavailable.</p>{/if}
                </div>
              </section>
            {:else if page === 'Threads'}
              <section>
                <div class="heading">
                  <h2>New threads</h2>
                  {#if data.projects.length}
                    <Picker label="Project" disabled={!!busy} value={project}
                      options={[{value:'',label:'All projects'}, ...data.projects.map(p => ({value:p.id,label:p.name,detail:p.cwd}))]}
                      onchange={v => project = v}/>
                  {/if}
                </div>
                <div class="card">
                  <div class="row" id="permissions" tabindex="-1">
                    <div>
                      <h3>Permissions
                        {#if data.permissionDefaults?.[project] != null}
                          {@render reset('Reset default permissions to default', () => savePermission(null))}
                        {/if}
                      </h3>
                      <p>{project ? 'Permissions for new threads in this project.' : 'Default permissions for new threads. Projects can override them.'}</p>
                    </div>
                    <Picker label="Default permissions" disabled={!!busy} value={selected.value} options={choices} onchange={savePermission}>
                      <ModeIcon size={14}/><span class="z-fill z-clip">{selected.label}</span>
                    </Picker>
                  </div>
                </div>
              </section>
              <section>
                <h2>Follow-ups</h2>
                <div class="card">
                  <div class="row" id="follow-ups" tabindex="-1">
                    <div>
                      <h3>Follow-up behavior
                        {#if prefs.followUpBehavior!==defaults.followUpBehavior}
                          {@render reset('Reset follow-up behavior to default',()=>prefs.followUpBehavior=defaults.followUpBehavior)}
                        {/if}
                      </h3>
                      <p>Queue follow-ups while the agent runs or steer the current run. Press {prefs.bindings.send==='Enter'?'Ctrl + Enter':'Ctrl + Shift + Enter'} to do the opposite for one message.</p>
                    </div>
                    <Picker label="Follow-up behavior" value={prefs.followUpBehavior} options={[{value:'queue',label:'Queue'},{value:'steer',label:'Steer'}]} onchange={v=>prefs.followUpBehavior=v==='queue'?'queue':'steer'}/>
                  </div>
                </div>
              </section>
              <section>
                <h2>Text generation</h2>
                <div class="card">
                  <div class="row" id="suggestions" tabindex="-1">
                    <div>
                      <h3>Suggest next prompt
                        {#if prefs.promptSuggestions !== defaults.promptSuggestions}
                          {@render reset('Reset suggest next prompt to default', () => prefs.promptSuggestions = defaults.promptSuggestions)}
                        {/if}
                      </h3>
                      <p>Show a predicted next message in the empty composer after a turn, for providers that support it. Tab uses it on web and desktop, Space on mobile. Each is an extra cached request on your plan. Open threads may need a restart to pick up a change.</p>
                    </div>
                    <input type="checkbox" role="switch" aria-label="Suggest next prompt" bind:checked={prefs.promptSuggestions}/>
                  </div>
                </div>
              </section>
            {:else}
              <section>
                <h2>App</h2>
                <div class="card" id="version" tabindex="-1"><Updates {notify}/></div>
              </section>
            {/if}
            {#if error}<p role="alert">{error}</p>{/if}
          </div>
        </div>
      {/key}
    </div>
  </div>
</dialog>

<style>
  dialog {
    --inset:80px;
    width:min(1280px,100vw - var(--inset)); height:min(960px,100dvh - var(--inset)); max-width:none; max-height:none;
    padding:0; overflow:hidden; border:1px solid var(--line); border-radius:16px; outline:none;
    background:var(--bg); color:var(--text); box-shadow:0 25px 50px -12px #0006; animation:appear .15s ease-out;
  }
  dialog::backdrop {background:#0005}
  @keyframes appear {from {opacity:0; scale:.985}}
  .settings {display:flex; height:100%; font-size:14px; line-height:20px}
  nav {width:240px; flex:none; overflow:auto; padding:8px; background:var(--panel); border-right:1px solid var(--line)}
  nav .z-row,.search,.result {display:flex; width:100%; min-height:32px; padding:6px 8px; gap:8px; align-items:center; font-size:14px; border-radius:6px}
  nav .z-row[aria-current],.result[aria-selected=true] {background:var(--selected); font-weight:500}
  .search,.key-search,small,nav p,h4,header {color:var(--muted)}
  .search {margin-bottom:8px}
  .search:hover,.search:focus-within,.key:hover {background:var(--hover)}
  .search input,.key-search input {border:none; background:none; outline:none; color:var(--text); padding:0; flex:1; min-width:0}
  .search input::placeholder,.key-search input::placeholder {color:var(--muted)}
  .result {align-items:start; flex-direction:column; gap:0; text-align:left; font-size:13px; line-height:18px}
  .compact {display:none}
  .group + .group {margin-top:16px}
  h4 {margin:0 0 4px; font-size:12px; line-height:16px; padding:0 8px; font-weight:500}
  .pane {flex:1; min-width:0; display:flex; flex-direction:column}
  header {padding:0 12px 0 20px; min-height:48px}
  h1,h2,h3,p {margin:0}
  h1,h3 {font-size:14px; font-weight:500; color:var(--text)}
  .scroll {flex:1; overflow:auto; scrollbar-gutter:stable both-edges}
  .content {display:flex; flex-direction:column; gap:32px; width:min(100%,56rem); margin:auto; padding:24px 24px 48px; overflow-wrap:anywhere}
  section {display:flex; flex-direction:column; gap:10px; min-width:0}
  .heading {display:flex; justify-content:space-between; gap:8px; align-items:center; flex-wrap:wrap}
  .heading :global(button[role=combobox]) {width:auto; max-width:100%}
  h2 {padding:0 16px; font-size:16px; font-weight:600; line-height:28px}
  h3 {display:flex; align-items:center; gap:6px; min-height:20px}
  p {color:var(--muted); font-size:12px; line-height:18px; text-wrap:pretty}
  h3 + p {margin-top:4px}
  .card {container-type:inline-size; border:1px solid color-mix(in srgb,var(--line) 60%,transparent); border-radius:12px; background:color-mix(in srgb,var(--raised) 40%,transparent); box-shadow:0 1px 2px #0000000d}
  .row {display:grid; grid-template-columns:minmax(0,1fr) auto; align-items:center; gap:32px; padding:12px 16px}
  .row + .row {border-top:1px solid color-mix(in srgb,var(--line) 50%,transparent)}
  .row :global(button[role=combobox]) {min-width:160px; width:100%; max-width:100%; min-height:28px; padding:4px 9px; font-size:13px}
  .wide {width:min(224px,100%)}
  .controls {display:flex; flex-wrap:wrap; gap:6px; justify-content:end}
  .download {display:inline-flex; align-items:center; gap:4px; color:var(--accent); margin-top:4px; font-size:12px}
  .download:hover {text-decoration:underline}
  .reset {width:20px; min-height:20px}
  .usage {padding:12px 16px}
  .binding small {border:1px solid var(--edge); border-radius:6px; font-size:11px; padding:0 5px; line-height:16px}
  .binding .z-flex {flex-wrap:wrap; gap:6px}
  .key {display:inline-flex; align-items:center; padding:5px 6px; gap:3px; border-radius:6px}
  .key-search {margin-bottom:12px}
  .capture {width:136px}
  .empty,nav p {text-align:center; padding:24px 8px}
  [role=alert] {position:sticky; bottom:0; padding:8px; color:var(--danger); background:var(--bg)}
  [tabindex="-1"]:focus {outline:none}
  input[type=range] {accent-color:var(--action); min-width:0}
  input[role=switch] {appearance:none; margin:0; cursor:pointer; width:32px; height:18px; padding:2px; background:var(--edge); border-radius:10px}
  input[role=switch]:checked {background:var(--action)}
  input[role=switch]::before {content:''; display:block; width:14px; height:14px; border-radius:50%; background:white; box-shadow:0 1px 2px #0003; transition:transform .15s}
  input[role=switch]:checked::before {transform:translateX(14px)}
  .tiles {display:grid; grid-template-columns:repeat(3,minmax(0,1fr)); gap:12px}
  .tiles button {display:flex; flex-direction:column; gap:6px; padding:8px; font-size:12px; line-height:16px; font-weight:500; color:var(--muted); background:color-mix(in srgb,var(--raised) 60%,transparent); border-radius:12px; border:1px solid var(--line)}
  .tiles button:hover {background:var(--hover)}
  .tiles button[aria-pressed=true] {border-color:transparent; box-shadow:inset 0 0 0 2px var(--accent); background:var(--selected); color:var(--text)}
  .preview {position:relative; height:140px; overflow:hidden; border:1px solid var(--line); border-radius:8px}
  .wire {--canvas:white; --side:#f4f4f5; --surface:#fff; --message:#e4e4e7; --send:#18181b; --stroke:#7f7f7f40; position:absolute; inset:0; background:var(--canvas)}
  .wire.dark {--canvas:#000; --side:#131313; --surface:#191919; --message:#232323; --send:#fafafa}
  .wire.split {clip-path:inset(0 calc(50% + 1px) 0 0)}
  .wire.dark.split {clip-path:inset(0 0 0 calc(50% + 1px))}
  .wire > i {position:absolute; border-radius:6px; background:var(--surface); box-shadow:inset 0 0 0 1px var(--stroke)}
  .wire .sidebar {inset:0 auto 0 0; width:22%; background:var(--side); border-radius:0; box-shadow:inset -1px 0 var(--stroke)}
  .wire .find {left:3%; top:8%; width:16%; height:8%}
  .wire .thread {left:3%; top:22%; width:16%; height:7%; background:var(--stroke); box-shadow:0 14px var(--message),0 28px var(--message)}
  .wire .bubble {right:28%; top:11%; width:24%; height:9%; background:var(--message); box-shadow:none}
  .wire .reply {left:27%; top:28%; width:34%; height:5%; background:var(--stroke); box-shadow:none}
  .wire .reply::after,.composer::before,.composer::after,.popup i::after {content:''; position:absolute; background:var(--stroke); border-radius:6px}
  .reply::after {top:200%; left:0; width:76%; height:100%}
  .composer {inset:auto 6% 8% 26%; height:15%}
  .composer::before {left:4px; width:34%; top:37%; height:26%}
  .composer::after {right:4px; height:58%; top:21%; aspect-ratio:1; background:var(--send)}
  .wire .popup {right:5%; top:8%; height:46%; width:20%; display:flex; flex-direction:column; justify-content:space-evenly; box-shadow:inset 0 0 0 1px var(--stroke),0 2px 5px #0002}
  .popup i {margin-left:11%; height:6%; aspect-ratio:1; border-radius:50%; opacity:.55}
  .popup i::after {left:30%; width:52%; height:6%}
  @container (width < 512px) {
    .row {grid-template-columns:minmax(0,1fr); gap:12px}
    .controls {justify-content:start}
  }
  @media (max-width:1023px) {dialog {--inset:48px}}
  @media (max-width:767px) {
    nav:not(.expanded) {width:56px}
    nav.expanded {position:absolute; inset:0; width:100%; z-index:2}
    nav:not(.expanded) :is(.search,h4,.z-row span) {display:none}
    nav:not(.expanded) .compact {display:flex; width:100%; margin-bottom:8px}
    nav:not(.expanded) .z-row {justify-content:center}
    .group + .group {border-top:1px solid var(--line); padding-top:16px}
    .content {padding:16px 8px 32px}
    .tiles {gap:6px}
    .tiles button {padding:5px}
    .preview {height:6rem}
  }
  @media (max-width:639px) {
    dialog {--inset:0px; border:0; border-radius:0}
    h2 {padding-inline:12px}
    .row {padding-inline:12px}
  }
</style>
