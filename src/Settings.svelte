<script lang="ts">
  import Panorama from './Panorama.svelte'
  import Picker from './Picker.svelte'
  import { permissionOptions } from './permissions'
  import type { Permission } from './session'
  import { editor, editors, chooseEditor } from './editor.svelte'
  import { onMount } from 'svelte'
  import { ExternalLink, RefreshCw, Terminal, PanelsTopLeft, Keyboard, HardDrive, Info, X } from 'lucide-svelte'
  import Modal from './Modal.svelte'
  import Usage from './Usage.svelte'
  import Updates from './Updates.svelte'
  import { call } from './bridge'
  import {
    reason,
    shortcut,
    bindingError,
    backgrounds,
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
  const tabs = [
    {name:'Codex', icon:Terminal}, {name:'Workspace', icon:PanelsTopLeft},
    {name:'Shortcuts', icon:Keyboard}, {name:'Storage', icon:HardDrive}, {name:'About', icon:Info},
  ]
  function navigate(event: KeyboardEvent, index: number) {
    const next = { ArrowUp:index-1, ArrowDown:index+1, Home:0, End:tabs.length-1 }[event.key]
    if (next == null || busy) return
    event.preventDefault()
    const name = tabs[(next + tabs.length) % tabs.length].name
    document.getElementById('tab-'+name)?.focus()
    tab(name)
  }
  let page = $state('Codex'),
    busy = $state(''),
    error = $state(''),
    info = $state(''),
    bytes = $state<number>(),
    version = $state(''),
    recording = $state<Action>()
  let mounted = false
  let permissionProject = $state('')
  const defaults = $derived(data.permissionDefaults ?? {})
  const choices = $derived(permissionOptions(data))
  const globalMode = $derived(defaults[''] ?? 'edits')
  function saveDefault(permission:Permission|'inherit') {
    const projectId = permissionProject || undefined
    void run('permission', async () => {
      await call('session','permissionDefault',{projectId, permission:permission==='inherit' ? null : permission})
      await refresh()
    })
  }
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
  let snapshots = $state<{count:number; bytes:number; orphaned:number}>()
  let confirmCleanup = $state(false)
  async function storage() {
    confirmCleanup = false
    snapshots = await call('git', 'checkpointStorage')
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
<Modal title="Settings" {close} width={960} plain>
  <div class="settings">
    <div class="rail">
      <h2>Settings</h2>
      <div role="tablist" aria-label="Settings sections" aria-orientation="vertical">
        {#each tabs as item,i}
          <button type="button" role="tab" id={'tab-'+item.name} aria-selected={item.name===page}
            aria-controls="settings-page" tabindex={item.name===page?0:-1} aria-disabled={!!busy}
            class="z-row" onclick={()=>tab(item.name)} onkeydown={e=>navigate(e,i)}>
            <item.icon size={16}/>{item.name}
          </button>
        {/each}
      </div>
    </div>
    <div class="pane">
      <header class="z-flex">
        <h3 class="z-fill">{page}</h3>
        <button class="z-icon" aria-label="Close" onclick={close}><X size={17}/></button>
      </header>
      {#key page}
      <div class="details" id="settings-page" role="tabpanel" aria-labelledby={'tab-'+page} tabindex="0">
    {#if page==='Codex'}
      <section>
        <div class="z-flex">
          <div class="z-fill"><b>{data.connected?data.account||'Signed out':'Connect to Codex'}</b>
            <div class="z-mute">{data.version?'Codex '+data.version:'Use your installed Codex CLI.'}</div>
          </div>
          <button data-focus class="z-btn" disabled={!!busy} onclick={()=>run('connect',connect)}><RefreshCw size={14}/>{busy==='connect'?'Checking…':data.connected?'Refresh':'Connect'}</button>
        </div>
        <p class="z-mute">Zero keeps its own local Codex history and sign-in. Earlier conversations may still appear in the original Codex profile.</p>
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
        <b>New task permissions</b>
        <p class="z-mute">Applies to new tasks only. Projects can override the default.</p>
        <div class="permission-defaults">
          <Picker label="Apply permissions to" disabled={!!busy} value={permissionProject}
            options={[{value:'',label:'All projects'}, ...data.projects.map(p=>({value:p.id,label:p.name,detail:p.cwd}))]}
            onchange={v=>permissionProject=v}/>
          <Picker label="Default permission" disabled={!!busy}
            value={permissionProject ? defaults[permissionProject] ?? 'inherit' : globalMode}
            options={permissionProject ? [{value:'inherit' as const,label:'Use default',detail:choices.find(o=>o.value===globalMode)?.label},...choices] : choices}
            onchange={saveDefault}/>
        </div>
        {#if data.policyKnown===false}<p class="z-mute">Codex could not report managed restrictions. Zero verifies access before sending.</p>{/if}
      </section>
      <section>
        <b>Usage</b>
        <Usage usage={data.threads.find(t=>t.id===active)?.usage} limits={data.rateLimits}/>
      </section>
      <div class="z-flex">
        <div class="z-fill"><b>Parallel tasks</b><div class="z-mute">Tasks can share a checkout. Native edits reserve individual files.</div></div>
        <div class="limit">
          <Picker label="Parallel tasks" value={data.concurrency} disabled={!!busy}
            options={[1,2,3,4,5].map(n=>({value:n,label:String(n)}))}
            onchange={limit=>run('concurrency',async()=>{await call('session','concurrency',{limit});await refresh()})}/>
        </div>
      </div>
    {:else if page==='Workspace'}
      <section class="z-flex">
        <div class="z-fill"><b>Open files in</b>
          <div class="z-mute">VS Code, Cursor and Zed support line links. Choose an editor installed in its standard Windows folder.</div>
        </div>
        <Picker label="External editor" value={editor.current.value} options={editors}
          onchange={value=>run('editor',async()=>chooseEditor(value))}/>
      </section>
      <section class="z-flex">
        <b class="z-fill">Appearance</b>
        <div class="theme">
          <Picker label="Appearance" value={prefs.theme} onchange={v=>prefs.theme=v}
            options={[{value:'system',label:'Use system'}, {value:'light',label:'Light'}, {value:'dark',label:'Dark'}] as const}/>
        </div>
      </section>
      <section>
        <b>Empty chat background</b>
        <div class="backgrounds">
          {#each backgrounds as option}
            <button aria-pressed={prefs.background===option.id} onclick={()=>prefs.background=option.id}>
              <span class={{observatory:option.id==='observatory'}}><Panorama scene={option.id} thumbnail/></span>
              {option.name}
            </button>
          {/each}
        </div>
      </section>
      <section class="z-flex">
        <div class="z-fill"><b>Thread density</b><div class="z-mute">Detailed rows show a preview of the latest reply.</div></div>
        <Picker label="Thread density" value={prefs.density} variant="inline" onchange={v=>prefs.density=v}
          options={[{value:'detailed',label:'Detailed'},{value:'compact',label:'Compact'}] as const}/>
      </section>
      <section><label class="z-flex">
        <b class="z-fill">Reading size</b><input type="range" min="13" max="22" step="1" bind:value={prefs.size}/>{prefs.size}px
      </label>
      <p class="sample" style:font-size={prefs.size+'px'}>This is how messages will look in your conversations.</p></section>
      <label class="z-flex"><span class="z-fill"><b>Suggest a follow-up</b>
        <div class="z-mute">Show a draft after a reply. Press Tab to accept it. Clear your draft to see it again until the next turn. Suggestions use an extra Codex request.</div></span>
        <input type="checkbox" bind:checked={prefs.promptSuggestions}/>
      </label>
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
      <section><b>File checkpoints{snapshots?.bytes!=null?' · '+(snapshots.bytes/1e6).toFixed(2)+' MB of file data':''}</b>
        <p class="z-mute">Zero retains up to eight checkpoints per task and folder. File copies are stored as plain text. Cleanup keeps shared files and never changes your checkout or Git history.</p>
        {#if snapshots?.orphaned}
          <p>{snapshots.orphaned} {snapshots.orphaned===1?'checkpoint remains':'checkpoints remain'} from deleted tasks.</p>
          {#if confirmCleanup}
            <p>Permanently remove all checkpoints for deleted tasks?</p>
            <button class="z-btn" disabled={!!busy} onclick={()=>confirmCleanup=false}>Cancel</button>
            <button class="z-btn z-danger" disabled={!!busy} onclick={()=>run('purge',async()=>{await call('git','purgeDeleted',{confirmed:true});await storage()},'Removed unused checkpoints.')}>Remove permanently</button>
          {:else}
            <button class="z-btn" disabled={!!busy} onclick={()=>confirmCleanup=true}>Clean up checkpoints…</button>
          {/if}
        {:else if snapshots?.count!=null}<p class="z-mute">No checkpoints from deleted tasks.</p>{/if}
      </section>
      <section><b>Unused attachments</b>
        <p class="z-mute">Remove unused attachment copies older than 24 hours.</p>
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
      </div>
      {/key}
    </div>
  </div>
</Modal>
<style>
  .permission-defaults {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,175px),1fr));gap:8px}
  .backgrounds {display:grid;grid-template-columns:repeat(auto-fit,minmax(96px,1fr));gap:12px;margin-top:12px}
  .backgrounds [aria-pressed=true] {font-weight:600;color:var(--text)}
  .backgrounds button {font-size:12px;color:var(--muted)}
  .backgrounds span {display:grid;place-items:center;isolation:isolate;position:relative;overflow:hidden;width:100%;height:70px;border-radius:7px;border:1px solid var(--edge);margin-bottom:7px;background:var(--bg)}
  .backgrounds span.observatory {background:url('/observatory.webp') center/cover}
  .backgrounds span::after {content:'';width:64%;height:16px;border-radius:3px;background:var(--raised);border:1px solid var(--edge);box-shadow:var(--lift);margin-top:14px}
  .backgrounds [aria-pressed=true] span {outline:2px solid var(--accent);outline-offset:2px}
  .settings {display:grid; grid-template-columns:clamp(184px,23vw,222px) minmax(0,1fr); height:min(700px,100dvh - 52px); background:var(--bg)}
  .rail {background:var(--panel); border-right:1px solid var(--line); padding:0 13px 16px; overflow:auto}
  h2,h3 {font:550 20px var(--display); letter-spacing:-.5px; margin:0}
  h2 {display:flex; align-items:center; height:80px; padding-left:12px}
  [role=tablist] {display:grid; gap:4px}
  [role=tab] {color:var(--muted); padding:7px 10px; font-size:13px; gap:12px}
  [role=tab][aria-selected=true] {background:var(--selected); color:var(--text); font-weight:520}
  .pane {display:flex; flex-direction:column; min-height:0}
  header {padding:0 22px 0 36px; min-height:80px}
  .details {overflow:auto; padding:8px 36px 36px; overflow-wrap:anywhere; outline-offset:-3px}
  section,.details > .z-flex {padding:16px 18px;background:var(--raised);border:1px solid var(--line);border-radius:8px;margin-bottom:12px}
  .details > .binding {margin-bottom:0;border-radius:0;padding-block:9px}
  .details > .binding + .binding {border-top:0}
  b {font-weight:530}
  .details :global(.z-mute) {margin-top:3px}
  .z-flex {flex-wrap:wrap}
  .details .z-flex:not(.binding) {gap:14px}
  .limit {width:78px}
  .theme {width:min(156px,100%)}
  .sample {background:var(--panel); padding:18px; margin:15px 0 0; border-radius:10px}
  .details > :is(section,.z-flex):has(+ :is(section,.z-flex)) {margin-bottom:0;border-bottom-left-radius:0;border-bottom-right-radius:0}
  .details > :is(section,.z-flex) + :is(section,.z-flex) {border-top:0;border-top-left-radius:0;border-top-right-radius:0}
  .z-mute {margin-top:4px; line-height:1.58}
  .binding {border-bottom:1px solid var(--line); padding-block:6px; margin:0 0 7px; font-size:13px}
  @media(max-width:680px) {
    .backgrounds span {height:54px}
    .settings {grid-template-columns:130px minmax(0,1fr)}
    .rail {padding-inline:6px}
    [role=tab] {font-size:13px; padding:9px 8px; gap:6px}
    header {padding:0 8px 0 16px; min-height:64px}
    h2 {height:64px}
    h2,h3 {font-size:17px}
    .details {padding:8px 16px 20px}
    .details .z-flex {align-items:start; flex-direction:column}
    .details .z-fill {width:100%; flex:auto}
    input[type=range] {max-width:100%}
  }
  .link {display:flex; gap:6px; align-items:center; color:var(--accent); font-size:13px; margin-top:12px}
  .link:hover {text-decoration:underline}
  .login {margin-top:12px}
  input {accent-color:var(--accent)}
  input[type=checkbox] {appearance:none; width:34px; height:20px; border-radius:12px; background:var(--muted); padding:3px; flex:none; cursor:pointer}
  input[type=checkbox]:checked {background:var(--action)}
  input[type=checkbox]::before {content:''; display:block; width:14px; height:14px; border-radius:50%; background:white; transition:transform .15s}
  input[type=checkbox]:checked::before {transform:translateX(14px)}
  pre {font:13px/1.65 var(--display); background:var(--panel); padding:14px; border-radius:10px; white-space:pre-wrap}
  [role=alert] {position:sticky; bottom:0; padding:8px 0; background:var(--raised)}
</style>
