<script lang="ts">
  import Picker from './Picker.svelte'
  import ModelPicker from './composer/ModelPicker.svelte'
  import { convertFileSrc, isTauri } from '@tauri-apps/api/core'
  import Video from 'lucide-svelte/icons/video'
  import { isVideo, speedOptions, standardTier } from './session'
  import { permissionMode } from './permissions'
  import type { Identity, Message, Permission } from './session'
  import { onMount, tick, untrack } from 'svelte'
  import {
    Check, CornerUpRight, FileText, Folder, GitBranch, Image, ListPlus,
    LoaderCircle, Monitor, Paperclip, X,
  } from 'lucide-svelte'
  import { call } from './bridge'
  import { draftPreview, isBusy, matchKey, reason, type Model, type Project, type Queued, type Thread } from './session'
  import Library from './composer/Library.svelte'
  import Modal from './Modal.svelte'
  import { SvelteMap } from 'svelte/reactivity'
  import { Drafts, Draft, maxAttachments, maxPromptLength } from './composer/drafts.svelte'

  interface Props {
    suggest?: boolean
    showPending?: (id:string, message?:Message)=>void
    identity?: Pick<Identity, 'permissionBlocks'> & { permissionDefaults?: Record<string,Permission> }
    parentTitle?: string
    followUpBehavior?: 'steer'|'queue'
    home?: boolean
    draftState?: (id:string, label:string)=>void
    projects?: Project[]
    selectProject?: (project:Project)=>void
    branch?: string
    thread?: Thread
    models: Model[]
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
  let { thread, suggest, identity, followUpBehavior = 'steer', home, draftState, showPending, projects = [], selectProject, branch, models, queue, notify, refresh, choose, ensure, accountReady, connect, sendKey, stopKey }: Props = $props()
  const drafts = new Drafts((s) => notify(s))
  const edits = new SvelteMap<string, {item:Queued, draft:Draft, resume:boolean}>()
  const editing = $derived(thread && edits.get(thread.id))
  const draft = $derived(editing?.draft ?? drafts.get(thread))
  function editQueued(item: Queued, resume: boolean) {
    if (!thread || thread.id!==item.threadId) return
    const editor = new Draft({...thread, id:'', draft:item.text, attachments:item.attachments}, notify)
    edits.set(thread.id,{item, draft:editor, resume})
    void tick().then(focus)
  }
  async function finishEdit(edit: NonNullable<typeof editing>) {
    const threadId = edit.item.threadId
    edits.delete(threadId)
    if (thread?.id === threadId) void tick().then(focus)
    try {
      if (edit.resume) await call('session','queue',{threadId, op:'resume'})
    } catch (e) { notify(reason(e)) }
    await refresh()
  }
  function cancelEdit() {
    if (editing && !draft.sending) void finishEdit(editing)
  }
  const busy = $derived(!!thread && isBusy(thread.status))
  const stopping = $derived(draft.stopping || thread?.status === 'stopping')
  const steerTurn = $derived(thread?.status === 'running' ? thread.turnId ?? undefined : undefined)
  const hasContent = $derived(!!draft.text.trim() || !!draft.attachments.length)
  let modifier = $state(false)
  const modKey = typeof navigator !== 'undefined' && navigator.platform?.includes('Mac') ? '⌘' : 'Ctrl'
  const alternateKey = $derived(sendKey==='Enter' ? modKey+'+Enter' : modKey+'+Shift+Enter')
  function delivery(alternate: boolean) {
    if (!busy || editing) return 'send'
    if (!steerTurn) return 'queue'
    return (followUpBehavior === 'steer') !== alternate ? 'steer' : 'queue'
  }
  const action = $derived(delivery(modifier))
  const label = $derived(editing ? 'Update queued message' : action==='queue' ? 'Queue message' : action==='steer' ? 'Steer message' : 'Submit message')
  const tooltip = $derived(!steerTurn || editing ? label :
    'Click to '+followUpBehavior+', '+modKey+'-click or '+alternateKey+' to '+delivery(true))
  const locked = $derived(draft.sending || draft.updating)
  const permissionProblem = $derived(thread && !editing && identity?.permissionBlocks?.[permissionMode(thread)])
  const settings = $derived(draft.selection ?? editing?.item ?? thread)
  const model = $derived(settings?.model ? models.find(m => m.model === settings?.model) : models.find(m => m.isDefault) ?? models[0])
  const speeds = $derived(speedOptions(model))
  const serviceTier = $derived(settings?.serviceTier ?? standardTier)
  const speed = $derived(speeds.find(s => s.value === serviceTier))
  const efforts = $derived(model?.supportedReasoningEfforts ?? [])
  const effort = $derived(settings?.effort || model?.defaultReasoningEffort || '')
  const selectedEffort = $derived(efforts.find(e => e.reasoningEffort === effort))
  const problem = $derived(!accountReady || !thread ? '' :
    permissionProblem ? permissionProblem :
    !models.length ? 'No Codex models available.' :
    !model ? 'The saved model is unavailable. Choose another model.' :
    !speed ? 'The saved speed is unavailable. Choose a supported speed.' :
    effort && efforts.length && !selectedEffort ? 'Choose a supported reasoning effort.' : '')
  const overLimit = $derived(draft.text.length > maxPromptLength)
  const blocked = $derived(locked || !!draft.attaching || !hasContent || overLimit || stopping ||
    thread?.status === 'needsReview' || !!thread?.archived)
  let picker = $state<ModelPicker>()
  let library = $state<Library>()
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
  let preview = $state<{ path: string; content: Promise<{ data?: string; text?: string; video?: string }> }>()

  let playbackError = $state(false)
  async function thumbnail(path: string) {
    const { data } = await call<{data?:string}>('session','previewAttachment',{path})
    return data && /^data:image\/(png|jpeg|webp|gif);base64,/.test(data) ? data : undefined
  }

  function previewFile(path: string) {
    playbackError = false
    preview = { path, content: call('session', 'previewAttachment', { path }) }
  }

  let foreground = $state(false)
  let composing = $state(false)
  onMount(() => {
    const update = () => foreground = document.hasFocus() && !document.hidden
    update()
    window.addEventListener('keydown', shortcut, true)
    window.addEventListener('focus', update)
    window.addEventListener('blur', update)
    document.addEventListener('visibilitychange', update)
    return () => {
      window.removeEventListener('keydown', shortcut, true)
      window.removeEventListener('focus', update)
      window.removeEventListener('blur', update)
      document.removeEventListener('visibilitychange', update)
    }
  })
  const suggestionRun = $derived(suggest && foreground && accountReady && !problem && !locked &&
    !draft.pending && !draft.attaching && !draft.attachments.length && !queue.length &&
    !editing && !preview && !composing && !thread?.archived &&
    thread?.status==='completed' && thread.turnId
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
      target.suggestion = ''
      target.suggestionRun = runId
      pending = true
      void call<string|null>('session','suggest',payload).then(text => {
        if (pending && requestedRun===runId && draft===target && typeof text==='string') target.suggestion = text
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
  const ghost = $derived(requestedRun && draft.suggestionRun===requestedRun ? draft.suggestion : '')
  function acceptSuggestion() {
    if (!ghost) return
    const text = ghost
    draft.change(text)
    focus()
    void tick().then(() => input?.setSelectionRange(text.length,text.length))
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
    target.suggestion = ''
    target.suggestionRun = target.error = ''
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
    if (paths.length + target.attachments.length + target.attaching > maxAttachments)
      return notify('Attach up to 100 files per message.')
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
    if (items.length + target.attachments.length + target.attaching > maxAttachments) return notify('Attach up to 100 files per message.')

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
      // Native paths stream through Rust, byte-only clipboard items use data URLs.
      if (!video && item.type !== 'image/png') {
        notify('Use Attach files to select ' + item.name + ' from disk.')
        continue
      }
      if (item.size > (video ? 32 : 10) * 1024 * 1024) {
        notify(video ? 'Use Attach files for video clips over 32 MiB.' : 'Pasted image exceeds 10 MiB.')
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

  async function configure(options: {model?: string; effort?: string | null; serviceTier?: string; permission?: Permission}) {
    const target = draft
    if (!thread || thread.archived || locked) return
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

  async function goal(op:'set'|'resume'|'clear'|'pause'|'get', objective?:string, submitted=false) {
    if (!thread || locked || editing || thread.archived) return
    const target = draft
    if (submitted && target.attachments.length) return notify('Remove attachments before using /goal.')
    if (!accountReady) return connect()
    target.sending = true
    try {
      await target.writes.flush()
      await call('session','goal',{threadId:target.id,op,objective})
      if (submitted) {
        target.change('',[])
        await target.writes.flush()
      }
      await refresh()
    } catch (e) { notify(reason(e)) }
    finally { target.sending=false }
  }
  export async function submit(alternate = false) {
    const target = draft
    const mode = delivery(alternate)
    if (blocked || (mode !== 'steer' && problem)) return
    if (editing && thread) {
      const edit = editing
      const {item} = edit
      target.sending = true
      try {
        await call('session','queue',{threadId:item.threadId, id:item.id, op:'replace',
          originalText:item.text, originalAttachments:[...item.attachments],
          text:target.text, attachments:[...target.attachments], model:model?.model, effort:effort||undefined, serviceTier})
        await finishEdit(edit)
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
    const command = /^\/goal(?:\s+([\s\S]*))?$/.exec(target.text.trim())
    if (command && mode==='send') {
      const arg = command[1]?.trim()
      if (!arg) return goal('get',undefined,true)
      if (arg==='clear'||arg==='resume'||arg==='pause') return goal(arg,undefined,true)
      return goal('set',arg,true)
    }
    const request = {
      operationId: crypto.randomUUID(), threadId: thread.id, mode,
      permission: permissionMode(thread), plan: !!thread.plan,
      turnId: mode === 'steer' ? steerTurn : undefined, text: target.text, attachments: [...target.attachments],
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
  function shortcut(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || composing || preview || document.querySelector('dialog[open]')) return
    const mod = event.ctrlKey || event.metaKey
    modifier = mod
    if (!mod || event.altKey) return
    const key = event.key.toLowerCase()
    if (event.target instanceof Element && event.target !== input &&
        event.target.closest('input,textarea,[contenteditable=true]') &&
        !(event.target.closest('[data-model-picker-content]') && event.shiftKey && ['m','a','e'].includes(key))) return
    if (event.target instanceof Element && event.target.closest('[data-stash-drawer]') && key!=='s') return
    let run: (() => unknown) | undefined
    if (!event.shiftKey && key==='s' && thread) run = () => library?.stash()
    else if (event.shiftKey && key==='m') run = () => picker?.expand()
    else if (event.shiftKey && key==='a') run = () => picker?.expand('permissions')
    else if (event.shiftKey && key==='e') run = () => picker?.expand('effort')
    else if (event.shiftKey && (event.code==='Period'||event.code==='Comma'))
      run = () => picker?.step(event.code==='Period' ? 1 : -1)
    else if (event.key==='Enter' && queue.length && !editing && (event.shiftKey || event.target!==input || !hasContent) &&
             !(event.target===input && hasContent && sendKey!=='Enter')) run = () => library?.sendNow()
    if (!run) return
    event.preventDefault()
    event.stopPropagation()
    if (!event.repeat) void run()
  }

  function keydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || composing || event.keyCode===229) return
    const mod = event.ctrlKey || event.metaKey
    let run: (() => unknown) | undefined
    if (event.altKey && !mod && !event.shiftKey && event.key==='ArrowUp' && queue.length && !editing)
      run = () => library?.edit(queue[queue.length-1])
    else if (!event.altKey && !mod && !event.shiftKey && event.key==='Escape') {
      if (ghost) run = () => draft.suggestion = ''
      else if (editing) run = cancelEdit
      else if (busy && !hasContent) run = stop
    } else if (!event.altKey && !mod && !event.shiftKey && ghost && event.key==='Tab') run = acceptSuggestion
    else if (busy && !event.altKey && mod && event.key==='Enter' && event.shiftKey===(sendKey!=='Enter'))
      run = () => submit(true)
    else if (matchKey(event, sendKey)) run = () => submit()
    if (!run) return
    event.preventDefault()
    event.stopPropagation()
    if (!event.repeat) void run()
  }
  function remove(path: string) {
    draft.change(draft.text, draft.attachments.filter(p => p !== path))
  }
  function filename(path: string) {
    const trimmed = path.replace(/[\\/]+$/, '')
    return /^[a-z]:$/i.test(trimmed) ? path : trimmed.split(/[\\/]/).pop() || path
  }
  $effect(() => {
    const current = draft
    preview = undefined
    return () => {
      untrack(() => {
        if (current.writes.dirty) void current.writes.flush().catch(e => notify(reason(e)))
      })
    }
  })
</script>

<svelte:window onkeyup={e => modifier = e.ctrlKey || e.metaKey} onblur={()=>modifier=false}/>

<div class="composer" data-slot="composer-shell">
  {#if thread}
    {#if thread.goal}
      <div class="goal z-flex">
        <div class="z-fill"><strong>Goal</strong> · {thread.goal.status}
          <div aria-label="Goal objective">{thread.goal.objective}</div>
        </div>
        {#if thread.goal.status==='paused'}
          <button class="z-btn" disabled={locked||busy} onclick={()=>goal('resume')}>Resume</button>
        {/if}
        {#if !busy}<button class="z-btn" disabled={locked} onclick={()=>goal('clear')}>Clear</button>{/if}
      </div>
    {/if}
    {#key thread.id}
      <Library bind:this={library} threadId={thread.id} turnId={steerTurn} archived={thread.archived}
        {draft} {queue} {editQueued} {cancelEdit} editingId={editing?.item.id} {focus} {refresh} {notify}/>
    {/key}
  {/if}
  {#if draft.error && !draft.pending}
    <div class="warning" role="alert">
      <span class="z-fill">Unsaved draft · {draft.error}</span>
      <button class="z-btn" onclick={() => draft.writes.flush().catch(e => notify(reason(e)))}>Retry saving</button>
    </div>
  {:else if problem}
    <div class="warning" role="alert">
      <span class="z-fill">{problem}</span>
      {#if !models.length}<button class="z-btn" onclick={connect}>Reconnect</button>{/if}
    </div>
  {/if}
  <div class="box" data-chat-composer-main-surface="true">
    <div class="body" data-chat-composer-body="true">
      {#if !draft.pending && (draft.attachments.length || draft.attaching)}
        <div class="files">
          {#each draft.attachments as path (path)}
            {const image = $derived(/\.(jpe?g|png|webp|gif)$/i.test(path))}
            <div class={['file',{tile:image || isVideo(path)}]} title={path}>
              <button class="preview" aria-label={'Preview ' + filename(path)} onclick={() => previewFile(path)}>
                {#if image && isTauri()}
                  {#await thumbnail(path)}
                    <Image size={16}/>
                  {:then url}
                    {#if url}<img src={url} alt={filename(path)}/>{:else}<Image size={16}/>{/if}
                  {:catch}
                    <Image size={16}/>
                  {/await}
                {:else}
                  {#if isVideo(path)}<Video size={16}/>{:else if image}<Image size={16}/>{:else}<FileText size={16}/>{/if}
                  <span class="z-clip">{filename(path)}</span>
                {/if}
              </button>
              <button class="remove" aria-label={'Remove ' + filename(path)} disabled={draft.sending} onclick={() => remove(path)}><X size={14}/></button>
            </div>
          {/each}
          {#if draft.attaching}<span class="file" role="status">Attaching files…</span>{/if}
        </div>
      {/if}
      <div class="entry">
        {#if ghost}
          <div class="ghost" dir="auto"><span id={suggestionId}>{ghost}</span><button class="accept" tabindex="-1"
            aria-label="Use suggested prompt" title={ghost} onpointerdown={e=>e.preventDefault()} onclick={acceptSuggestion}><kbd>⇥ Tab</kbd></button></div>
        {/if}
        <textarea bind:this={input} rows="2" data-testid="composer-editor"
          aria-label={thread ? 'Message '+thread.title : 'Message'}
          aria-describedby={ghost ? suggestionId : undefined}
          placeholder={ghost ? '' : !thread && selectProject ? 'Choose a project above to start a thread' :
            !accountReady ? 'Enable a provider in Settings to send a message' : 'Ask anything. @ files, $ skills, / commands'}
          value={draft.pending ? draft.followup : draft.text}
          readonly={draft.sending && !draft.pending}
          oncompositionstart={()=>composing=true}
          oncompositionend={()=>composing=false}
          oninput={e => {
            const value=e.currentTarget.value
            if(draft.pending) draft.followup=value
            else draft.change(value)
          }}
          onkeydown={keydown} onpaste={paste}
        ></textarea>
      </div>
    </div>
    {#if overLimit}<div role="alert" class="warning">Message too long. Remove {(draft.text.length-maxPromptLength).toLocaleString()} characters to stay within 120,000.</div>{/if}
    <div class="toolbar" data-chat-composer-footer="true">
      <button class="attach" aria-label="Attach files" title="Attach files · Up to 100 files, 10 MiB per image, 80 MiB of images total, 2 GiB per local file"
        disabled={draft.sending || draft.attachments.length + draft.attaching >= maxAttachments}
        onpointerdown={e=>e.preventDefault()} onclick={pick}>
        <Paperclip size={16}/>
      </button>
      <div class="controls">
        {#if thread}
          {#key draft}
            <ModelPicker bind:this={picker} {thread} {models} {model} {effort} {identity} {configure} {locked} {serviceTier}
              defaultMode={identity?.permissionDefaults?.[thread.projectId] ?? identity?.permissionDefaults?.[''] ?? 'edits'}
              saved={settings?.model ?? ''} disabled={draft.sending || thread.archived}
              taskLocked={busy || !!thread.checkpointPending || !!editing || thread.archived}/>
          {/key}
        {/if}
      </div>
      {#if busy && !editing && !hasContent}
        <button class="stop" aria-label={stopping ? 'Stopping' : 'Stop generation'} title={stopping ? 'Stopping…' : 'Interrupt (' + stopKey + ')'}
          disabled={stopping} onclick={stop}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
            <rect x="2" y="2" width="8" height="8" rx="1.5"/>
          </svg>
        </button>
      {:else if !editing && !accountReady && !busy}
        <button class="connect" onclick={connect}>Connect Codex</button>
      {:else}
        <button class="send" disabled={blocked || (action!=='steer' && !!problem)}
          aria-label={draft.sending ? editing ? 'Updating queued message' : 'Submitting message' : label}
          aria-busy={draft.sending} title={tooltip}
          onpointerenter={e=>modifier=e.ctrlKey || e.metaKey}
          onpointerdown={e=>{e.preventDefault();modifier=e.ctrlKey || e.metaKey}}
          onclick={e=>submit(e.ctrlKey || e.metaKey)}>
          {#if draft.sending}<LoaderCircle size={16} class="spin"/>
          {:else if editing}<Check size={16}/>
          {:else if action==='queue'}<ListPlus size={16}/>
          {:else if action==='steer'}<CornerUpRight size={16}/>
          {:else}
            <svg width="14" height="14" viewBox="0 0 14 14" fill="none" aria-hidden="true">
              <path d="M7 11.5V2.5M7 2.5L3 6.5M7 2.5L11 6.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
            </svg>
          {/if}
        </button>
      {/if}
    </div>
  </div>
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
    {#if home}<span class="machine z-flex" title={thread?.cwd || 'This computer'}><Monitor size={14}/>Local</span>{/if}
    {#if thread}
      {#if branch}<span class="branch z-flex" title={branch}><GitBranch size={13}/><span class="z-clip">{branch}</span></span>{/if}
    {/if}
  </div>
</div>
{#if preview}
  <Modal title={filename(preview.path) || 'Attachment'} width={720} close={() => preview = undefined}>
    {#await preview.content}
      <span role="status">Opening attachment…</span>
    {:then content}
      {#if content.video && content.video===preview.path && isVideo(content.video)}
        {#if playbackError}
          <p role="status">This video format can’t play here. The file is still attached.</p>
        {:else}
          <!-- svelte-ignore a11y_media_has_caption (Local user file without a supplied caption track.) -->
          <video controls preload="metadata" src={convertFileSrc(content.video)} onerror={()=>playbackError=true}></video>
        {/if}
      {:else if content.data && /^data:image\/(png|jpeg|webp|gif);base64,/.test(content.data)}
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
  .goal {font-size:13px;gap:8px;color:var(--muted);padding:10px 14px;overflow-wrap:anywhere}
  .goal strong,.goal [aria-label] {color:var(--text)}
  .goal [aria-label] {max-height:6em;overflow:auto}
  .composer { width:100%; max-width:var(--chat-content-max-width,46rem); margin-inline:auto; container-type:inline-size; isolation:isolate; --chat-composer-glass-surface:var(--card,var(--raised)); --chat-composer-outline:rgb(0 0 0 / 8%) }
  .box { position:relative; z-index:1; border-radius:16px; padding:1px; background:color-mix(in srgb,var(--chat-composer-glass-surface) var(--glass-opacity,80%),transparent); box-shadow:var(--shadow-composer,0 1px 2px rgb(0 0 0 / 5%)); backdrop-filter:blur(var(--glass-blur,12px)) saturate(var(--glass-saturation,1.14)) }
  .box::after { content:''; position:absolute; inset:0; pointer-events:none; border-radius:inherit; border:1px solid var(--chat-composer-outline) }
  :global(.dark) .composer,:global([data-theme=dark]) .composer { --chat-composer-glass-surface:var(--surface-raised,var(--raised)); --chat-composer-outline:rgb(255 255 255 / 5%) }
  :global(.dark) .box,:global([data-theme=dark]) .box { box-shadow:inset 0 1px rgb(255 255 255 / 3%) }
  .warning,.toolbar,.controls,.context,.folder,.file,.file button,.toolbar>button { display:flex; align-items:center; min-width:0; gap:8px }
  .warning { color:var(--danger); overflow-wrap:anywhere; font-size:13px; padding:6px 12px; max-height:14vh; overflow:auto }
  .body { padding:16px 16px 8px }
  .entry { display:grid; grid-template-columns:minmax(0,1fr); position:relative; font-family:var(--font-composer,var(--font-sans,inherit)); font-size:var(--font-size-prompt,14px); line-height:1.625 }
  textarea,.ghost { grid-area:1/1; white-space:pre-wrap; overflow-wrap:break-word; font:inherit; max-height:208px }
  textarea { margin:-4px; padding:4px; min-width:0; width:calc(100% + 8px); position:relative; border:0; outline:none; resize:none; background:none; field-sizing:content; min-height:calc(2lh + 8px); min-height:round(up,calc(2lh + 8px),1px); color:var(--text) }
  textarea::placeholder,.ghost { color:var(--placeholder,var(--muted)); opacity:1 }
  .ghost { position:relative; pointer-events:none; user-select:none; overflow:hidden; z-index:1 }
  .accept { pointer-events:auto; position:relative; margin-inline-start:8px; top:-1px; display:inline-flex }
  kbd { padding:1px 4px; border:1px solid var(--line); border-radius:4px; font-size:11px; line-height:14px; color:var(--muted) }
  .accept:hover kbd { color:var(--text) }
  .files { display:flex; flex-wrap:wrap; gap:8px; max-height:24vh; overflow:auto; margin-bottom:12px }
  .file { min-width:0; width:100%; font-size:14px; padding:4px 0 }
  .file .preview { flex:1; text-align:left }
  .file .preview:hover { text-decoration:underline }
  .file :global(svg) { flex:none }
  .file.tile { position:relative; flex:none; width:64px; height:64px; padding:0; overflow:hidden; border-radius:8px; border:1px solid var(--line); background:var(--panel) }
  .tile .preview { flex-direction:column; justify-content:center; height:100%; gap:4px; cursor:zoom-in; font-size:10px }
  .tile .preview span { max-width:100% }
  .tile img { width:100%; height:100%; object-fit:cover }
  .file .remove { width:24px; height:24px; justify-content:center; border-radius:6px }
  .tile .remove { position:absolute; top:4px; right:4px; background:var(--raised) }
  img,video { display:block; max-width:100%; max-height:70vh; margin:auto; object-fit:contain }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; font:13px/1.55 var(--display); max-height:64vh; overflow:auto; padding:12px; background:var(--panel); border-radius:9px }
  .toolbar { padding:0 8px 8px; flex-wrap:nowrap }
  .controls { flex:1; gap:2px; justify-content:flex-end }
  .toolbar>button { justify-content:center; flex:none; width:32px; height:32px; border-radius:50% }
  .toolbar .attach { width:28px; height:28px; border-radius:var(--control-radius,8px) }
  .attach :global(svg) { transform:translateY(1px) }
  .attach:hover,.folder:hover,.file .remove:hover { color:var(--text); background:var(--hover) }
  .send,.connect { background:var(--message-action,var(--action)); color:var(--message-action-foreground,white); transition:background-color .15s,transform .15s; box-shadow:0 1px 2px #0001,inset 0 1px #fff1 }
  .send:enabled:hover { background:var(--message-action-hover,var(--action)); transform:scale(1.05) }
  .send:disabled { opacity:1; color:var(--muted); background:color-mix(in srgb,var(--text) 12%,transparent); box-shadow:none }
  .stop { color:white; background:color-mix(in srgb,var(--danger) 90%,transparent); transition:background-color .15s }
  .stop:enabled:hover { background:var(--danger) }
  .toolbar .connect { width:auto; padding-inline:12px; border-radius:16px; font-size:13px }
  .context { padding:8px 8px 0; overflow-x:clip; color:var(--muted); font-size:12px }
  .folder { gap:6px; padding:5px 7px; border-radius:var(--control-radius,8px); max-width:52% }
  .project { min-width:0; max-width:55% }
  .machine,.branch { gap:6px; white-space:nowrap }
  .branch { min-width:0; margin-left:auto }
  .composer :global(.spin) { animation:rotate .8s linear infinite }
  @keyframes rotate { to { transform:rotate(360deg) } }
  @media (width < 640px) {
    .body { padding-top:14px }
    .toolbar .send { width:36px; height:36px }
  }
  @media (width < 640px) and (pointer:coarse) { .entry { font-size:var(--font-size-prompt-touch,16px) } }
</style>
