<script lang="ts">
  import { onMount } from 'svelte'
  import { ExternalLink, RefreshCw } from 'lucide-svelte'
  import Modal from './Modal.svelte'
  import Usage from './Usage.svelte'
  import Updates from './Updates.svelte'
  import { call } from './bridge'
  import {
    reason,
    shortcut,
    bindingError,
    keys,
    captions,
    type Action,
    type Preferences,
    type Snapshot,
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
  }: {
    data: Snapshot
    prefs: Preferences
    close: () => void
    refresh: () => Promise<void>
    notify: (s: string) => void
    loginId: string
    active?: string
    connectOnOpen?: boolean
  } = $props()
  const tabs = ['Codex', 'Workspace', 'Shortcuts', 'Storage', 'About']
  let page = $state('Codex'),
    busy = $state(''),
    error = $state(''),
    info = $state(''),
    bytes = $state<number>(),
    version = $state(''),
    recording = $state<Action>()
  let mounted = false
  onMount(() => {
    mounted = true
    if (connectOnOpen && !data.connected) void run('connect', connect)
    void call<string>('shell', 'version')
      .then((v) => (version = v))
      .catch(() => {})
    return () => {
      mounted = false
    }
  })
  async function run(label: string, job: () => Promise<unknown>, message = '') {
    if (busy) return
    busy = label
    error = ''
    info = ''
    try {
      await job()
      info = message
    } catch (e) {
      error = reason(e)
      if (!mounted) notify(error)
    } finally {
      busy = ''
    }
  }
  async function storage() {
    bytes = (await call<{ bytes: number }>('session', 'storage')).bytes
  }
  function tab(name: string) {
    if (busy) return
    page = name
    error = ''
    info = ''
    recording = undefined
    if (name === 'Storage') void run('storage', storage)
  }
  async function connect() {
    await call('session', 'connect')
    await refresh()
    if (data.account) loginId = ''
  }
  async function login() {
    const reply = await call<{ loginId: string; authUrl: string }>('session', 'login')
    loginId = reply.loginId
    await call('shell', 'open', { path: reply.authUrl })
  }
  function record(event: KeyboardEvent, action: Action) {
    if (event.key === 'Tab') return
    event.stopPropagation()
    event.preventDefault()
    if (event.key === 'Escape') {
      recording = undefined
      error = ''
      return
    }
    const key = shortcut(event)
    if (!key) return
    error = bindingError(prefs.bindings, action, key)
    if (error) return
    prefs.bindings[action] = key
    recording = undefined
  }
</script>
<Modal title="Settings" {close} width={650}>
  <nav>{#each tabs as name}
    <button class={['z-row',{chosen:name===page}]} disabled={!!busy} onclick={()=>tab(name)}>{name}</button>
  {/each}</nav>
  <article>
    {#if page==='Codex'}
      <section>
        <div class="z-flex">
          <div class="z-fill"><b>{data.connected?data.account||'Signed out':'Connect to Codex'}</b>
            <div class="z-mute">{data.version?'Codex '+data.version:'Use your installed Codex CLI and existing sign-in.'}</div>
          </div>
          <button data-focus class="z-btn" disabled={!!busy} onclick={()=>run('connect',connect)}><RefreshCw size={14}/>{busy==='connect'?'Checking…':data.connected?'Refresh':'Connect'}</button>
        </div>
        {#if !data.connected}
          <button class="link" onclick={()=>run('help',()=>call('shell','open',{path:'https://developers.openai.com/codex/cli/'}))}>Install or update Codex <ExternalLink size={13}/></button>
        {:else if !data.account}
          {#if loginId}
            <p class="z-mute">Finish in your browser, then refresh your account here.</p>
            <button class="z-btn" disabled={!!busy} onclick={()=>run('cancel',async()=>{await call('session','cancelLogin',{loginId});loginId=''})}>Cancel sign-in</button>
          {:else}
            <button class="z-primary login" disabled={!!busy} onclick={()=>run('login',login)}>Sign in with ChatGPT <ExternalLink size={14}/></button>
          {/if}
        {/if}
      </section>
      <section>
        <b>Usage</b>
        <Usage usage={data.threads.find(t=>t.id===active)?.usage} limits={data.rateLimits}/>
      </section>
      <div class="z-flex">
        <div class="z-fill"><b>Parallel tasks</b><div class="z-mute">One writer per checkout.</div></div>
        <select aria-label="Parallel tasks" class="z-field" value={data.concurrency} disabled={!!busy} onchange={e=>{
          const limit=Number(e.currentTarget.value)
          e.currentTarget.value=String(data.concurrency)
          void run('concurrency',async()=>{await call('session','concurrency',{limit});await refresh()})
        }}>{#each [1,2,3,4,5] as n}<option value={n}>{n}</option>{/each}</select>
      </div>
    {:else if page==='Workspace'}
      <section><label class="z-flex">
        <b class="z-fill">Appearance</b><select class="z-field" bind:value={prefs.theme}>
          <option value="system">Use system</option><option value="light">Light</option><option value="dark">Dark</option>
        </select>
      </label></section>
      <section><label class="z-flex">
        <b class="z-fill">Reading size</b><input type="range" min="13" max="22" step="1" bind:value={prefs.size}/>{prefs.size}px
      </label>
      <p style:font-size={prefs.size+'px'}>The quick brown fox jumps over the lazy dog.</p></section>
      <label class="z-flex"><span class="z-fill"><b>Desktop notifications</b>
        <div class="z-mute">When Zero is in the background, show task updates without message content.</div></span>
        <input type="checkbox" checked={prefs.notifications} disabled={!!busy} onchange={e=>{
          const enabled=e.currentTarget.checked
          e.currentTarget.checked=prefs.notifications
          void run('notify',async()=>{await call('shell','notifications',{enabled});prefs.notifications=enabled})
        }}/>
      </label>
    {:else if page==='Shortcuts'}
      {#each (Object.keys(keys) as Action[]) as action}
        <div class="z-flex binding"><span class="z-fill">{captions[action]}</span>
          <button class="z-btn" onclick={()=>recording=action} onblur={()=>recording=undefined}
            onkeydown={event=>recording===action&&record(event,action)}>
            {recording===action?'Press shortcut…':prefs.bindings[action]}
          </button>
        </div>
      {/each}
      <button class="link" onclick={()=>{prefs.bindings={...keys};error=''}}>Restore defaults</button>
    {:else if page==='Storage'}
      <section><b>Local history · {bytes==null?'Unavailable':(bytes/1e6).toFixed(2)+' MB'}</b>
        <p class="z-mute">{data.projects.length} projects and {data.threads.length} tasks. Manage a task in the sidebar to preview and delete its local history. Codex history, Git and workspace files remain separate.</p>
        <p class="z-mute">Local history and attachment copies use your Windows account's file permissions. Zero does not encrypt them separately or keep disposable Codex logs.</p>
      </section>
      <section><b>Unused attachments</b>
        <p class="z-mute">Remove unreferenced pasted images and expired attachment metadata.</p>
        <button class="z-btn" disabled={!!busy} onclick={()=>run('cleanup',async()=>{await call('session','cleanup');await storage()},'Cleanup complete.')}>Clean up</button>
      </section>
      <button class="z-btn" disabled={!!busy} onclick={()=>run('index',()=>call('session','reindex'),'Search index rebuilt.')}>Rebuild search index</button>
    {:else}
      <Updates {notify}/>
      <hr class="z-rule"/>
      <b>Diagnostics</b><p class="z-mute">Review these details before sharing.</p>
      <pre>Zero {version||'unknown'} · Windows
Codex {data.version||'version unavailable'}
{data.connected?'Connected':'Offline'} · {data.models.length} models
{data.queue.length} queued · {data.requests.length} requests</pre>
    {/if}
    {#if error}<p role="alert" class="z-danger">{error}</p>{:else if info}<p role="status">{info}</p>{/if}
  </article>
</Modal>
<style>
  nav {display:flex; gap:3px; flex-wrap:wrap; border-bottom:1px solid var(--line); padding-bottom:10px}
  nav button {width:auto; color:var(--muted)}
  .chosen {background:var(--hover); color:var(--text); font-weight:550}
  article {height:min(420px,55vh); overflow:auto; padding:20px 6px 8px 3px; overflow-wrap:anywhere}
  section {padding-bottom:19px; border-bottom:1px solid var(--line); margin-bottom:18px}
  b {font-weight:600}
  .link {display:flex; gap:6px; align-items:center; color:var(--accent); font-size:13px; margin-top:12px}
  .link:hover {text-decoration:underline}
  .binding {margin:0 0 7px; font-size:13px}
  .login {margin-top:12px}
  input {accent-color:var(--accent)}
  input[type=checkbox] {width:17px; height:17px; flex:none}
  pre {font:13px/1.65 var(--mono); background:var(--panel); padding:14px; border-radius:10px; white-space:pre-wrap}
  [role=alert] {position:sticky; bottom:0; padding:8px 0; background:var(--raised)}
</style>
