<script lang="ts">
  import Picker from './Picker.svelte'
  import Flyout from './Flyout.svelte'
  import Gauge from 'lucide-svelte/icons/gauge'
  import ModelPicker from './composer/ModelPicker.svelte'
  import { convertFileSrc, isTauri } from '@tauri-apps/api/core'
  import Video from 'lucide-svelte/icons/video'
  import { isVideo, speedOptions, standardTier } from './session'
  import { permissionMode } from './permissions'
  import type { Identity, Message, Permission } from './session'
  import { onMount, tick, untrack } from 'svelte'
  import {
    ArrowUp, Bookmark, FileText, Folder, GitBranch, Image, ListOrdered,
    LoaderCircle, Plus, Monitor, Square, X,
  } from 'lucide-svelte'
  import { call } from './bridge'
  import { draftPreview, isBusy, matchKey, reason, type Model, type Project, type Queued, type Thread } from './session'
  import Library from './composer/Library.svelte'
  import Modal from './Modal.svelte'
  import { SvelteMap } from 'svelte/reactivity'
  import { Drafts, Draft } from './composer/drafts.svelte'

  interface Props {
    suggest?: boolean
    showPending?: (id:string, message?:Message)=>void
    identity?: Pick<Identity, 'permissionBlocks' | 'policyKnown' | 'planAvailable'>
    parentTitle?: string
    home?: boolean
    draftState?: (id:string, label:string)=>void
    projects?: Project[]
    selectProject?: (project:Project)=>void
    branch?: string
    thread?: Thread
    models: Model[]
    favoriteModels?: string[]
    queue: Queued[]
    notify: (s: string) => void
    refresh: () => void | Promise<void>
    revision: number
    choose: () => void
    ensure: () => Promise<Thread>
    accountReady: boolean
    connect: () => void
    sendKey: string
    stopKey: string
  }
  let { thread, suggest, identity, parentTitle, home, draftState, showPending, projects = [], selectProject, branch, models, favoriteModels = $bindable([]), queue, notify, refresh, choose, ensure, accountReady, connect, sendKey, stopKey }: Props = $props()
  const drafts = new Drafts((s) => notify(s))
  const edits = new SvelteMap<string, {item:Queued, draft:Draft}>()
  const editing = $derived(thread && edits.get(thread.id))
  const draft = $derived(editing?.draft ?? drafts.get(thread))
  function editQueued(item: Queued) {
    if (!thread || thread.id!==item.threadId) return
    const editor = new Draft({...thread, id:'', draft:item.text, attachments:item.attachments}, notify)
    edits.set(thread.id,{item, draft:editor})
    library = undefined
    void tick().then(focus)
  }
  const busy = $derived(!!thread && isBusy(thread.status))
  const stopping = $derived(draft.stopping || thread?.status === 'stopping')
  const mode = $derived(draft.steering ? 'steer' : busy ? 'queue' : 'send')
  const staleTurn = $derived(mode === 'steer' && (!busy || thread?.turnId !== draft.steering))
  const locked = $derived(draft.sending || draft.updating)
  const permissionLock = $derived(thread?.permissionLocked ? 'Read only inherited from ' + (parentTitle || 'the parent task') + '.' : undefined)
  const peers = $derived(thread?.writers ?? [])
  let peerList = $state<{anchor:HTMLElement;threadId:string}>()
  $effect(() => {
    if (peerList && (!peers.length || peerList.threadId !== thread?.id)) peerList = undefined
  })
  const permissionProblem = $derived(thread && !editing && (
    (permissionLock && !thread.readOnly ? permissionLock + ' Select Read only.' : '') ||
    identity?.permissionBlocks?.[permissionMode(thread)] ||
    (thread.plan && identity?.planAvailable === false ? 'Plan mode is unavailable. Refresh Codex or choose Build.' : '')
  ))
  const settings = $derived(draft.selection ?? editing?.item ?? thread)
  const model = $derived(settings?.model ? models.find(m => m.model === settings?.model) : models.find(m => m.isDefault) ?? models[0])
  const speeds = $derived(speedOptions(model))
  const serviceTier = $derived(settings?.serviceTier ?? standardTier)
  const speed = $derived(speeds.find(s => s.value === serviceTier))
  const efforts = $derived(model?.supportedReasoningEfforts ?? [])
  const effort = $derived(settings?.effort || model?.defaultReasoningEffort || '')
  const selectedEffort = $derived(efforts.find(e => e.reasoningEffort === effort))
  const problem = $derived(!accountReady || !thread || mode === 'steer' ? '' :
    permissionProblem ? permissionProblem :
    !models.length ? 'No Codex models available.' :
    !model ? 'The saved model is unavailable. Choose another model.' :
    !speed ? 'The saved speed is unavailable. Choose a supported speed.' :
    effort && efforts.length && !selectedEffort ? 'Choose a supported reasoning effort.' : '')
  const blocked = $derived(locked || !!draft.attaching || (!draft.text.trim() && !draft.attachments.length) || !!problem || staleTurn || stopping ||
    thread?.status === 'needsReview' || !!thread?.archived)
  const label = $derived(editing ? 'Save queued message' : mode === 'steer' ? 'Steer current turn' : mode === 'queue' ? 'Queue message' : thread ? 'Send message' : 'Choose a workspace')
  let input: HTMLTextAreaElement
  const suggestionId = $props.id()
  let projectPicker = $state<{expand:()=>void}>()
  export function chooseProject() { projectPicker?.expand() }
  $effect(() => {
    if (thread?.status==='idle' && !editing) {
      const label = draftPreview(draft.text,draft.attachments)
      draftState?.(thread.id, label || (draft.attaching ? 'Attaching files…' : draft.sending ? 'Sending…' : ''))
    }
  })
  let library = $state<'stashes' | 'queue'>()
  let libraryDraft = $state<Draft>()
  let preview = $state<{ path: string; content: Promise<{ data?: string; text?: string; video?: string }> }>()

  let playbackError = $state(false)
  function previewFile(path: string) {
    playbackError = false
    preview = { path, content: call('session', 'previewAttachment', { path }) }
  }

  let libraryAnchor = $state<HTMLElement>()
  let foreground = $state(false)
  let composing = $state(false)
  onMount(() => {
    const update = () => foreground = document.hasFocus() && !document.hidden
    update()
    window.addEventListener('focus', update)
    window.addEventListener('blur', update)
    document.addEventListener('visibilitychange', update)
    return () => {
      window.removeEventListener('focus', update)
      window.removeEventListener('blur', update)
      document.removeEventListener('visibilitychange', update)
    }
  })
  const suggestionRun = $derived(suggest && foreground && accountReady && !problem && !locked &&
    !draft.pending && !draft.attaching && !draft.attachments.length && !queue.length &&
    !editing && !library && !preview && !composing && !thread?.archived &&
    thread?.status==='completed' && thread.turnId && thread.goal?.status!=='active'
      ? thread.runId : undefined)
  // Dependencies here are stable across unrelated snapshots and checkpoint saves.
  const requestedRun = $derived(!draft.text ? suggestionRun : undefined)
  $effect(() => {
    const runId = requestedRun
    const target = draft
    if (!runId || !target.id || untrack(()=>target.suggestionRun) === runId) return
    let pending = false
    const payload = {threadId:target.id,runId}
    const timer = setTimeout(() => {
      target.saveSuggestion('')
      target.suggestionRun = runId
      pending = true
      void call<string|null>('session','suggest',payload).then(text => {
        if (pending && requestedRun===runId && draft===target && typeof text==='string') target.saveSuggestion(text)
      }).catch(() => {}).finally(() => pending = false)
    }, 320)
    return () => {
      clearTimeout(timer)
      if (pending) {
        pending = false
        target.suggestionRun = ''
        void call('session','cancelSuggestion',payload).catch(() => {})
      }
    }
  })
  const ghost = $derived(suggestionRun && draft.suggestionRun===suggestionRun &&
    draft.suggestion.startsWith(draft.text) && draft.suggestion.length>draft.text.length ? draft.suggestion : '')
  function acceptSuggestion() {
    if (!ghost) return
    const text = ghost
    draft.saveSuggestion('')
    draft.change(text)
    focus()
    void tick().then(() => input?.setSelectionRange(text.length,text.length))
  }
  function openLibrary(view: 'stashes' | 'queue', anchor: HTMLElement) {
    if (library === view) { library = undefined; return }
    libraryAnchor = anchor
    libraryDraft = draft
    library = view
  }

  export function focus() { input?.focus({ preventScroll: true }) }
  export function flush() { return drafts.flush() }
  export async function prepareRewind(id:string, editingPrompt:boolean) {
    const target = draft
    if (target.id !== id || editing || target.sending || target.updating || target.attaching)
      throw new Error('Finish the pending composer action first.')
    if (editingPrompt && (target.text || target.attachments.length))
      throw new Error('Stash or clear your current draft before editing a previous message.')
    await target.writes.flush()
    return target.revision
  }
  export function restoreDraft(saved:Thread) {
    const target = drafts.get(saved)
    target.revision = saved.revision
    target.selection = undefined
    target.saveSuggestion('')
    target.steering = target.suggestionRun = target.error = ''
    target.text = saved.draft
    target.attachments = [...saved.attachments]
  }
  export function forget(id: string) { edits.delete(id); drafts.forget(id) }
  export function adopt(created: Thread) { drafts.adopt(created) }
  export function hasUnboundDraft() {
    const pending = drafts.get()
    return !!(pending.text.trim() || pending.attachments.length || pending.attaching)
  }

  export function compose(text: string) {
    if (draft.sending) { notify('Wait for this message to be accepted first.'); return }
    draft.change([draft.text, text].filter(Boolean).join('\n\n'))
    void tick().then(() => {
      focus()
      input?.setSelectionRange(input.value.length, input.value.length)
    })
  }

  async function files(target: Draft, paths: string[]) {
    const failures: string[] = []
    for (const path of paths) {
      try { await target.add({ path }) }
      catch (e) { failures.push(reason(e)) }
    }
    if (failures.length) notify([...new Set(failures)].join(' '))
  }
  export async function attach(path: string) {
    if (draft.sending) throw new Error('Wait for this message to be accepted first.')
    return draft.add(path.startsWith('data:image/png;base64,') ? { data: path } : { path })
  }
  async function pick() {
    const target = draft
    target.attaching++
    let paths: string[]
    try {
      paths = await call<string[]>('shell', 'files')
    } catch (e) { notify(reason(e)); return }
    finally { target.attaching-- }
    await files(target, paths)
  }
  export function dropFiles(paths: string[]) {
    if (draft.sending) return notify('Wait for this message to be accepted first.')
    focus()
    return files(draft, paths)
  }

  async function paste(event: ClipboardEvent) {
    const data = event.clipboardData
    if (draft.sending || !data) return
    const items = Array.from(data.files)
    if (!items.length && !data.types?.includes('Files')) return
    event.preventDefault()
    const target = draft
    if (items.length + target.attachments.length + target.attaching > 8) return notify('Attach up to eight files per message.')

    if (event.isTrusted && isTauri() && (!items.length || items.some(f=>f.type!=='image/png'))) {
      target.attaching++
      let paths: string[]
      try { paths = await call<string[]>('shell','clipboardFiles') }
      catch (e) { notify(reason(e)); return }
      finally { target.attaching-- }
      if (paths.length) {
        if (items.length && (paths.length!==items.length || paths.some((path,i)=>filename(path)!==items[i].name))) {
          return notify('Clipboard changed. Copy the files and paste again.')
        }
        return files(target, paths)
      }
    }

    if (!items.length) return notify('Could not read the clipboard. Use Attach files.')
    for (const item of items) {
      const video = isVideo(item.name)
      if (!video && item.type!=='image/png') { notify('Paste a PNG or a video, or use Attach files.'); continue }
      if (item.size > (video ? 16 : 8) * 1024 * 1024) {
        notify(video ? 'Use Attach files for video clips over 16 MiB.' : 'Paste a PNG up to 8 MiB.')
        continue
      }
      try {
        target.attaching++
        const data = await new Promise<string>((resolve,reject)=>{
          const reader = new FileReader()
          reader.onloadend = () => typeof reader.result==='string' ? resolve(reader.result) : reject(Error('Could not read the pasted file.'))
          reader.readAsDataURL(item)
        }).finally(()=>target.attaching--)
        await target.add(video ? {data,videoName:item.name} : {data})
      } catch (e) { notify(reason(e)) }
    }
  }

  async function configure(options: {model?: string; effort?: string | null; serviceTier?: string; permission?: Permission; plan?: boolean}) {
    const target = draft
    if (!thread || thread.archived || locked || mode === 'steer') return
    // Keep the speed bound to the model the user saw, including a previously
    // implicit default. A new model never inherits the old model's paid speed.
    const selection = 'model' in options || 'effort' in options || 'serviceTier' in options ? {
      model: options.model ?? model?.model,
      effort: 'effort' in options ? options.effort : effort || null,
      serviceTier: options.serviceTier ?? (options.model && options.model !== model?.model ? standardTier : serviceTier),
    } : undefined
    if (busy || thread.checkpointPending || editing) {
      if (selection) target.selection = selection
      return
    }
    target.updating = true
    try {
      const saved = await call<Thread>('session', 'update', { threadId: target.id, ...options, ...selection })
      if (selection) target.selection = {model:saved.model, effort:saved.effort, serviceTier:saved.serviceTier}
      await refresh()
      if (selection && thread?.id === target.id && saved.model === thread.model && saved.effort === thread.effort &&
          (saved.serviceTier ?? standardTier) === (thread.serviceTier ?? standardTier)) target.selection = undefined
    } catch (e) { notify(reason(e)) }
    finally { target.updating = false }
  }

  export async function submit() {
    const target = draft
    if (blocked) return
    if (editing && thread) {
      const {item} = editing
      target.sending = true
      try {
        await call('session','queue',{threadId:item.threadId, id:item.id, op:'replace',
          originalText:item.text, originalAttachments:[...item.attachments],
          text:target.text, attachments:[...target.attachments], model:model?.model, effort:effort||undefined, serviceTier})
        edits.delete(item.threadId)
        notify('Message updated. Resume the queue when ready.')
        refresh()
      } catch (e) { notify(reason(e)) }
      finally { target.sending = false }
      return
    }
    if (!accountReady) { connect(); return }
    if (!thread) {
      // Never dispatch to an implicit folder. Show the resolved path first.
      target.sending = true
      try {
        const created = await ensure()
        if (!target.id) adopt(created)
        focus()
      } catch (e) { notify(reason(e)) }
      finally { target.sending = false }
      return
    }
    const request = {
      operationId: crypto.randomUUID(), threadId: thread.id, mode,
      permission: permissionMode(thread), plan: !!thread.plan,
      turnId: target.steering || undefined, text: target.text, attachments: [...target.attachments],
      ...(mode === 'steer' ? {} : { model:model?.model, effort:effort || undefined, serviceTier }),
    }
    target.sending = true
    target.pending = mode
    if (mode === 'send') showPending?.(target.id, {
      id:request.operationId, operationId:request.operationId, threadId:target.id, seq:0,
      role:'user', text:request.text, attachments:request.attachments,
    })
    // Keep the original draft durable until acceptance. Typing during setup
    // belongs to the next draft and must survive either outcome.
    target.delivery = (async () => {
      try {
        await target.writes.flush()
        await call('session', 'send', { ...request, revision: target.revision })
        if (request.mode !== 'steer') target.selection = undefined
        target.steering = ''
        target.change(target.followup, [])
      } catch (e) {
        if (target.followup) target.change([target.text,target.followup].filter(Boolean).join('\n\n'))
        notify(reason(e))
        return
      } finally {
        target.followup = ''
        target.pending = undefined
        // Keep the optimistic bubble in the conversation until the thread
        // snapshot catches up. Otherwise an idle draft can flash the home view.
        try {
          if (request.mode === 'send') await refresh()
          else void refresh()
        } finally {
          if (request.mode === 'send') showPending?.(target.id)
          target.sending = false
        }
      }
      try { await target.writes.flush() }
      catch { notify('Message accepted. The saved draft could not be updated. Retry saving before closing.') }
    })()
    await target.delivery
  }
  export async function stop() {
    if (!thread || !busy || stopping) return
    const target = draft
    target.stopping = true
    try {
      await call('session', 'stop', { threadId: thread.id, runId: thread.runId })
      await refresh()
    } catch (e) { notify(reason(e)) }
    finally { target.stopping = false }
  }
  function keydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || composing) return
    if (ghost && !event.shiftKey && !event.altKey && !event.metaKey && !event.ctrlKey) {
      if (event.key==='Escape') {
        event.preventDefault()
        draft.saveSuggestion('')
        return
      }
      if ((event.key==='Tab' || event.key==='ArrowRight') &&
          input.selectionStart===input.value.length && input.selectionEnd===input.value.length) {
        event.preventDefault()
        if (!event.repeat) acceptSuggestion()
        return
      }
    }
    if (!matchKey(event, sendKey)) return
    event.preventDefault()
    if (!event.repeat) void submit()
  }
  function remove(path: string) {
    draft.change(draft.text, draft.attachments.filter(p => p !== path))
  }
  function filename(path: string) {
    const trimmed = path.replace(/[\\/]+$/, '')
    return /^[a-z]:$/i.test(trimmed) ? path : trimmed.split(/[\\/]/).pop() || path
  }
  function apply(text: string, paths: string[]) {
    libraryDraft?.change(text, paths)
  }

  $effect(() => {
    const current = draft
    library = undefined
    preview = undefined
    return () => {
      untrack(() => {
        if (current.writes.dirty) void current.writes.flush().catch(e => notify(reason(e)))
      })
    }
  })
</script>

<div class={["composer",{home}]}>
  {#if editing}
    <div class="queue z-flex">
      <strong class="z-fill">Editing queued message · Paused</strong>
      <button class="z-btn" disabled={locked} onclick={()=>thread && edits.delete(thread.id)}>Cancel edit</button>
      <button class="z-primary" disabled={blocked} onclick={submit}>Save</button>
    </div>
  {:else if queue.length}
    <button class="queue" onclick={e => openLibrary('queue',e.currentTarget)}>
      <ListOrdered size={15}/>
      <strong>{queue.length} queued{queue.some(q => q.paused) ? ' · Paused' : ''}</strong>
      <span class="z-fill z-clip">{queue[0].text}</span>
      <span>Manage</span>
    </button>
  {/if}
  {#if draft.error && !draft.pending}
    <div class="warning" role="alert">
      <span class="z-fill">Unsaved draft · {draft.error}</span>
      <button class="z-btn" onclick={() => draft.writes.flush().catch(e => notify(reason(e)))}>Retry saving</button>
    </div>
  {:else if staleTurn}
    <div class="warning" role="alert">
      <span class="z-fill">The selected turn ended. Your draft is still here.</span>
      <button class="z-btn" onclick={() => draft.steering = ''}>{busy ? 'Switch to queue' : 'Use as new message'}</button>
    </div>
  {:else if problem}
    <div class="warning" role="alert">
      <span class="z-fill">{problem}</span>
      {#if !models.length}<button class="z-btn" onclick={connect}>Reconnect</button>{/if}
    </div>
  {/if}
  <div class="context">
    {#if home && selectProject}
      <div class="project">
        <Picker bind:this={projectPicker} label="Project" searchable={projects.length>5} variant="inline" value={thread?.projectId} title={thread?.cwd||'Choose a project'}
          options={[...projects.map(p=>({value:p.id,label:p.name,detail:p.cwd})),{value:'',label:'Open another folder…'}]}
          onchange={id=>{const p=projects.find(item=>item.id===id); if(p)selectProject?.(p);else choose()}}>
          <Folder size={14}/><span class="z-clip">{projects.find(p=>p.id===thread?.projectId)?.name || 'Choose project'}</span>
        </Picker>
      </div>
    {:else}
      <button class="folder" onclick={()=>thread?call('shell','reveal',{path:thread.cwd}).catch(e=>notify(reason(e))):choose()} title={thread?.cwd || 'Choose a workspace'} aria-label={thread?.cwd || 'Open folder'}>
        <Folder size={14}/><span class="z-clip">{thread ? filename(thread.cwd) : 'Open folder'}</span>
      </button>
    {/if}
    {#if peers.length}
      <button class="shared z-clip" aria-expanded={peerList?.threadId===thread?.id}
        title="Show tasks and reserved files" onclick={e=>{if (thread) peerList=peerList?.threadId===thread.id ? undefined : {anchor:e.currentTarget,threadId:thread.id}}}>
        <span class="z-clip">Sharing with {peers[0].title}</span>
        {#if peers.length>1}<span>+{peers.length-1}</span>{/if}
        {#if peers[0].paths.length}<span class="z-clip shared-path">{filename(peers[0].paths[0])}</span>{/if}
      </button>
      {#if peerList && peerList.threadId===thread?.id && peerList.anchor.isConnected}
        <Flyout anchor={peerList.anchor} form label="Shared checkout" close={()=>peerList=undefined} width={310}>
          <div class="peers">
            <strong>Sharing this checkout</strong>
            {#each peers as peer (peer.id)}
              <section>
                <span>{peer.title}</span>
                <div class="z-mute">{peer.commandActive ? 'Command running' : 'Task active'}</div>
                {#each peer.paths as path}
                  <code>{path}</code>
                {:else}
                  <div class="z-mute">No reserved files yet</div>
                {/each}
              </section>
            {/each}
            <div class="z-mute">You can send now. Native edits reserve files until the turn ends. Shell commands can still change shared files.</div>
          </div>
        </Flyout>
      {/if}
    {/if}
    {#if home}<span class="machine z-flex" title={thread?.cwd || 'This computer'}><Monitor size={14}/>Local</span>{/if}
    {#if thread}
      {#if branch}<span class="branch z-flex" title={branch}><GitBranch size={13}/><span class="z-clip">{branch}</span></span>{/if}
    {:else}
      <span class="shortcut">New line <kbd>Shift + Enter</kbd></span>
    {/if}
  </div>
  <div class="box">
    {#if !draft.pending && (draft.attachments.length || draft.attaching)}
      <div class="files">
        {#each draft.attachments as path (path)}
          <span class="file" title={path}>
            <button class="preview" aria-label={'Preview ' + filename(path)} onclick={() => previewFile(path)}>
              {#if isVideo(path)}<Video size={15}/>{:else if /\.(jpe?g|png|webp)$/i.test(path)}<Image size={15}/>{:else}<FileText size={15}/>{/if}
              <span class="z-clip">{filename(path)}</span>
            </button>
            <button aria-label={'Remove ' + filename(path)} disabled={draft.sending} onclick={() => remove(path)}><X size={13}/></button>
          </span>
        {/each}
        {#if draft.attaching}<span class="file" role="status">Checking files…</span>{/if}
      </div>
    {/if}
    <div class={['entry',{suggesting:!!ghost}]}>
    {#if ghost}
      <span hidden id={suggestionId}>Suggested follow-up. {ghost}. Press Tab to accept or Escape to dismiss.</span>
      <div class="ghost" aria-hidden="true"><span>{draft.text}</span>{ghost.slice(draft.text.length)}</div>
      <button class="accept" type="button" title={'Accept suggestion · ' + ghost}
        aria-label={'Accept suggestion: ' + ghost} onclick={acceptSuggestion}>Tab</button>
    {/if}
    <textarea
      bind:this={input}
      rows="2"
      aria-label="Message Codex"
      aria-describedby={ghost ? suggestionId : undefined}
      placeholder={ghost ? '' : draft.pending ? 'Write a follow-up…' : busy ? 'Add a follow-up or steer this turn…' : thread && thread.status !== 'idle' ? 'Ask a follow-up…' : 'Describe a task, paste an error, or ask a question…'}
      value={draft.pending ? draft.followup : draft.text}
      readonly={draft.sending && !draft.pending}
      oncompositionstart={()=>composing=true}
      oncompositionend={()=>composing=false}
      oninput={e => {
        const value=e.currentTarget.value
        if(draft.pending) draft.followup=value
        else draft.change(value)
      }}
      onkeydown={keydown}
      onpaste={paste}
    ></textarea>
    </div>
    <div class="toolbar">
      <button class="z-icon" aria-label="Attach files" title="Attach up to 8 files · MP4, MOV, M4V, WebM, MKV or AVI up to 256 MiB, PNG, JPEG, WebP up to 8 MiB or plain text up to 256 KiB" disabled={draft.sending || draft.attachments.length >= 8} onclick={pick}>
        <Plus size={18}/>
      </button>
      {#if thread}
        <button class="z-icon" disabled={draft.sending || !!draft.attaching} aria-label="Draft stashes" title="Draft stashes" onclick={e => openLibrary('stashes',e.currentTarget)}>
          <Bookmark size={16}/>
        </button>
      {/if}
      {#if thread}
        <div class="control model">
          {#key draft}
            <ModelPicker {thread} {models} {model} {effort} {identity} {permissionLock} {configure} {locked} bind:favoriteModels
              saved={settings?.model ?? ''} disabled={mode==='steer' || draft.sending || thread.archived} taskLocked={busy || !!thread.checkpointPending || !!editing || thread.archived}/>
          {/key}
        </div>
        {#if model && mode !== 'steer'}
          <div class={['control','speed',{custom:serviceTier!==standardTier}]}>
            {#key draft}
              <Picker label="Speed" variant="inline" value={serviceTier} options={speeds}
                title={!speed ? 'Choose a supported speed' : speeds.length===1 ? 'Only Standard speed is available for this model' : 'Speed · '+speed.label+' · '+speed.detail}
                disabled={locked || thread.archived || (speeds.length===1 && !!speed)}
                onchange={value=>void configure({serviceTier:value})}>
                <Gauge size={15}/><span class="z-clip">{speed?.label ?? 'Unavailable'}</span>
              </Picker>
            {/key}
          </div>
        {/if}
      {:else if accountReady}
        <span class="z-mute">Codex</span>
      {/if}
      <span class="spacer"></span>
      {#if draft.pending}
        <span class="z-mute" role="status">{draft.pending==='queue'?'Queueing…':draft.pending==='steer'?'Steering…':'Sending…'}</span>
      {/if}
      {#if busy}
        {#if !editing}<div class="control mode">
          <Picker label="Delivery" variant="inline" value={mode} disabled={locked || stopping}
            onchange={v => draft.steering = v === 'steer' ? thread?.turnId ?? '' : ''}
            options={[{value:'queue',label:'Queue after success'}, {value:'steer',label:'Steer current turn',disabled:!thread?.turnId}]}>
            {mode === 'queue' ? 'Queue' : 'Steer'}
          </Picker>
        </div>{/if}
        <button class="stop" aria-label={stopping ? 'Stopping' : 'Stop run'} title={'Stop run · ' + stopKey} disabled={stopping} onclick={stop}>
          {#if stopping}<LoaderCircle size={16} class="spin"/>{:else}<Square size={13} fill="currentColor"/>{/if}
        </button>
      {/if}
      {#if !editing && !accountReady && !busy}
        <button class="connect" onclick={connect}>Connect Codex</button>
      {:else if !editing}
        <button class="send" disabled={blocked} aria-label={label} title={label + ' · ' + sendKey} onclick={submit}>
          {#if draft.sending}<LoaderCircle size={18} class="spin"/>{:else}<ArrowUp size={19} strokeWidth={2.2}/>{/if}
        </button>
      {/if}
    </div>
  </div>

</div>
{#if library && libraryAnchor && thread && libraryDraft === draft}
  <Library anchor={libraryAnchor} view={library} threadId={thread.id} text={draft.text} attachments={draft.attachments} {queue} {models}
    {editQueued} turnId={thread.status==='running'?thread.turnId??undefined:undefined} archived={thread.archived} {apply} {refresh} close={() => library = undefined}/>
{/if}
{#if preview}
  <Modal title={filename(preview.path) || 'Attachment'} width={720} close={() => preview = undefined}>
    {#await preview.content}
      <span role="status">Opening attachment…</span>
    {:then content}
      {#if content.video && content.video===preview.path && isVideo(content.video)}
        {#if playbackError}
          <p role="status">This video format can’t play in Zero. The file is still attached.</p>
        {:else}
          <!-- svelte-ignore a11y_media_has_caption (Local user file without a supplied caption track.) -->
          <video controls preload="metadata" src={convertFileSrc(content.video)} onerror={()=>playbackError=true}></video>
        {/if}
      {:else if content.data && /^data:image\/(png|jpeg|webp);base64,/.test(content.data)}
        <img src={content.data} alt={filename(preview.path) || 'Attachment'} />
      {:else if content.text !== undefined}
        <pre>{content.text}</pre>
      {:else}
        <p role="alert">Preview unavailable. Reattach this file.</p>
      {/if}
    {:catch error}
      <p role="alert">{reason(error)}</p>
    {/await}
  </Modal>
{/if}

<style>
  .composer {width:100%; max-width:var(--column); margin-inline:auto; container-type:inline-size; }
  .queue,.warning,.file,.control,.toolbar,.folder,.send,.connect,.stop,.context,.file button {
    display:flex; align-items:center; gap:6px; min-width:0;
  }
  .queue,.warning { width:100%; gap:10px; margin-bottom:7px; padding:6px 12px; font-size:13px; text-align:left; }
  .queue { border-radius:9px; background:var(--panel); color:var(--muted); }
  .queue :is(strong,span:last-child) { color:var(--text); font-weight:550; }
  .queue:is(:hover,:focus-visible) span:last-child { color:var(--accent); }
  .warning { color:var(--danger); overflow-wrap:anywhere; max-height:14vh; overflow:auto; }
  .box {
    border-radius:10px; background:var(--raised);
    border:1px solid color-mix(in srgb,var(--line) 94%,var(--text));
    box-shadow:var(--lift),0 4px 14px #16172006;
    transition:border-color .17s,box-shadow .17s;
  }
  .box:focus-within {
    border-color:color-mix(in srgb,var(--accent) 30%,var(--edge));
    box-shadow:var(--lift),0 4px 16px #1617200a;
  }
  .entry { position:relative; margin:15px 0 10px }
  textarea,.ghost {
    display:block; resize:none; border:0; padding:0 17px; margin:0;
    width:100%; background:none; font:inherit; font-size:var(--reading); line-height:1.53;
    white-space:pre-wrap; overflow-wrap:break-word;
  }
  textarea {
    position:relative;
    outline:none; min-height:3.06em; max-height:24vh; field-sizing:content;
  }
  .suggesting textarea,.ghost {padding-right:60px}
  .ghost {position:absolute; inset:0; overflow:hidden; color:var(--muted); pointer-events:none; user-select:none;
    display:-webkit-box; -webkit-box-orient:vertical; -webkit-line-clamp:2; line-clamp:2}
  .ghost span {color:transparent}
  .accept {position:absolute; z-index:1; right:14px; top:1px; padding:1px 5px; border:1px solid var(--line);
    color:var(--muted); font:500 11px/16px var(--display); background:var(--raised); border-radius:5px; cursor:pointer}
  .accept:hover,.accept:focus-visible { color:var(--text); border-color:var(--accent) }
  textarea::placeholder { color:var(--muted); opacity:.9; }
  .files { display:flex; flex-wrap:wrap; gap:6px; margin:13px 13px 0; max-height:12vh; overflow:auto; }
  .file { max-width: min(260px,100%); padding:4px; border:1px solid var(--line); font-size:12px; background:var(--panel); border-radius:9px; gap:2px; }
  .file button { width:22px; height:22px; justify-content:center; border-radius:5px; }
  .file :global(svg),.control :global(svg),.file button { flex:none }
  .file .preview { width:auto; flex:1; padding-inline:5px }
  img,video { display:block; max-width:100%; max-height:70vh; margin:auto; object-fit:contain; }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; font:13px/1.55 var(--display); max-height:64vh; overflow:auto; padding:12px; background:var(--panel); border-radius:9px; }
  .toolbar { padding:0 8px 8px; gap:2px; flex-wrap:wrap; }
  .spacer { flex:1 }
  .control,.folder { position:relative; border-radius:7px; padding:5px 7px; font-size:13px; font-weight:500; color:var(--muted); white-space:nowrap; }
  .control { padding:0 }
  .file button:hover,.folder:hover { color:var(--text); background:var(--hover); }
  .mode:has(:disabled) :global(.lucide-chevron-down) { display:none }
  .model { color:var(--text); max-width:58%; margin-left:3px; }
  .speed {max-width:25%}
  .speed :global(.inline:disabled) {opacity:1}
  .speed :global(.inline:disabled .lucide-chevron-down) {display:none}
  .speed.custom,.mode { color:var(--accent); }
  .send,.stop,.connect { background:var(--action); color:white; border-radius:6px; margin-left:4px; width:29px; height:29px; justify-content:center; }
  .send {box-shadow:inset 0 0 0 1px #0002,0 1px 2px #0001}
  .send:disabled {opacity:.62}
  .send:enabled:hover,.connect:hover { background:color-mix(in srgb,var(--action) 90%,black); }
  .stop { color:var(--text); background:var(--panel); }
  .stop:enabled:hover { background:var(--hover); color:var(--danger); }
  .connect { width:auto; padding:0 13px; font-size:13px; font-weight:550; }
  .shared {display:flex;gap:5px;align-items:center;font-size:12px; min-width:0; flex:1 1 90px; text-align:left; padding:4px 6px; border-radius:5px;}
  .shared-path {flex:none;max-width:44%;padding-left:6px;border-left:1px solid var(--edge);color:var(--text)}
  .shared:hover,.shared[aria-expanded=true] {background:var(--hover);color:var(--text)}
  .peers {display:grid;gap:12px;font-size:13px;overflow-wrap:anywhere;line-height:1.45;color:var(--text)}
  .peers section {display:grid;gap:4px;border-top:1px solid var(--line);padding-top:10px}
  .peers code {font-size:12px;color:var(--muted);min-width:0}
  .context {gap:6px; margin:0 3px 5px; color:var(--muted); flex-wrap:wrap}
  .project {min-width:0; max-width:43%}
  .machine {font-weight:500; white-space:nowrap; flex:none; gap:6px}
  .home .context {font-size:13px}
  .home .branch {max-width:22%}
  .shortcut {margin-left:auto}
  .context :global(.inline) {color:inherit}
  .toolbar :global(.z-icon) {width:28px}
  .folder,.shortcut { font-size:12px; }
  .branch {font-size:12px; max-width:32%; gap:5px}
  @container (max-width:530px) { .machine {display:none} }
  @container (max-width:420px) { .branch {display:none} }
  .shortcut { white-space:nowrap; padding-right:7px; }
  kbd { padding-left:4px; }
  .composer :global(.spin) { animation:rotate .8s linear infinite; }
  @keyframes rotate { to { transform:rotate(360deg) } }
  @container (max-width:470px) {
    .toolbar { gap:1px; padding-inline:7px; }
    .control :global(.inline),.folder { padding-inline:5px; gap:4px; }
    .toolbar:has(.mode) .model { max-width:36%; }
    .speed :global(.lucide-chevron-down) {display:none}
    .speed {max-width:34%}
    .context { gap:2px; }
    .model { margin-left:0; }
  }
  @container (max-width:330px) {
    .shortcut { display:none }
    .context { flex-wrap:wrap }
  }
</style>
