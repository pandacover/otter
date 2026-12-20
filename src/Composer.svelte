<script lang="ts">
  import { tick, untrack } from 'svelte'
  import {
    ArrowUp, Bookmark, ChevronDown, FileText, Folder, Image, ListOrdered,
    LoaderCircle, Paperclip, ShieldCheck, Square, X,
  } from 'lucide-svelte'
  import { call } from './bridge'
  import { isBusy, matchKey, reason, type Model, type Queued, type Thread } from './session'
  import Library from './composer/Library.svelte'
  import Modal from './Modal.svelte'
  import { Drafts, type Draft } from './composer/drafts.svelte'

  interface Props {
    thread?: Thread
    models: Model[]
    queue: Queued[]
    notify: (s: string) => void
    refresh: () => void
    revision: number
    choose: () => void
    ensure: () => Promise<Thread>
    accountReady: boolean
    connect: () => void
    sendKey: string
    stopKey: string
  }
  let { thread, models, queue, notify, refresh, choose, ensure, accountReady, connect, sendKey, stopKey }: Props = $props()
  const drafts = new Drafts((s) => notify(s))
  const draft = $derived(drafts.get(thread))
  const busy = $derived(!!thread && isBusy(thread.status))
  const stopping = $derived(draft.stopping || thread?.status === 'stopping')
  const mode = $derived(draft.steering ? 'steer' : busy ? 'queue' : 'send')
  const staleTurn = $derived(mode === 'steer' && (!busy || thread?.turnId !== draft.steering))
  const locked = $derived(draft.sending || draft.updating)
  const model = $derived(draft.model ? models.find(m => m.model === draft.model) : models.find(m => m.isDefault) ?? models[0])
  const efforts = $derived(model?.supportedReasoningEfforts ?? [])
  const effort = $derived(draft.effort || model?.defaultReasoningEffort || '')
  const selectedEffort = $derived(efforts.find(e => e.reasoningEffort === effort))
  const problem = $derived(!accountReady || !thread || mode === 'steer' ? '' :
    !models.length ? 'No Codex models available.' :
    !model ? 'The saved model is unavailable. Choose another model.' :
    effort && efforts.length && !selectedEffort ? 'Choose a supported reasoning effort.' : '')
  const blocked = $derived(locked || !!draft.attaching || (!draft.text.trim() && !draft.attachments.length) || !!problem || staleTurn || stopping ||
    thread?.status === 'needsReview' || !!thread?.archived)
  const label = $derived(mode === 'steer' ? 'Steer current turn' : mode === 'queue' ? 'Queue message' : thread ? 'Send message' : 'Choose a workspace')
  let input: HTMLTextAreaElement
  let library = $state<'stashes' | 'queue'>()
  let libraryDraft = $state<Draft>()
  let preview = $state<{ path: string; content: Promise<{ data?: string; text?: string }> }>()

  function previewFile(path: string) {
    preview = { path, content: call('session', 'previewAttachment', { path }) }
  }

  function openLibrary(view: 'stashes' | 'queue') {
    libraryDraft = draft
    library = view
  }

  export function focus() { input?.focus({ preventScroll: true }) }
  export function flush() { return drafts.flush() }
  export function forget(id: string) { drafts.forget(id) }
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
  function paste(event: ClipboardEvent) {
    if (draft.sending) return
    const image = event.clipboardData?.files[0]
    if (!image) return
    event.preventDefault()
    if (image.type !== 'image/png' || image.size > 8 * 1024 * 1024) {
      notify('Paste a PNG up to 8 MiB or use Attach files.')
      return
    }
    const target = draft
    const reader = new FileReader()
    target.attaching++
    reader.onloadend = () => {
      target.attaching--
      if (typeof reader.result !== 'string') { notify('Could not read the pasted image.'); return }
      void target.add({ data: reader.result }).catch(e => notify(reason(e)))
    }
    reader.readAsDataURL(image)
  }

  async function configure(options: {model?: string; effort?: string | null; readOnly?: boolean}) {
    const target = draft
    if (!thread || busy || locked) return
    target.updating = true
    try {
      const saved = await call<Thread>('session', 'update', { threadId: target.id, ...options })
      target.model = saved.model || ''
      target.effort = saved.effort || ''
      target.readOnly = saved.readOnly
      refresh()
    } catch (e) { notify(reason(e)) }
    finally { target.updating = false }
  }

  function selectModel(id: string) {
    const choice = models.find(m => m.model === id)
    if (choice) void configure({ model: id, effort: choice.defaultReasoningEffort || null })
  }

  export async function submit() {
    const target = draft
    if (blocked) return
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
      turnId: target.steering || undefined, text: target.text, attachments: [...target.attachments],
      model: mode === 'steer' ? undefined : model?.model, effort: mode === 'steer' ? undefined : effort || undefined,
    }
    target.sending = true
    try {
      await target.writes.flush()
      await call('session', 'send', { ...request, revision: target.revision })
      target.steering = ''
      target.change('', [])
      try { await target.writes.flush() }
      catch { notify('Message accepted. The saved draft could not be cleared. Retry saving before closing.') }
    } catch (e) { notify(reason(e)) }
    finally {
      target.sending = false
      refresh()
    }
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

<div class="composer">
  {#if queue.length}
    <button class="queue" onclick={() => openLibrary('queue')}>
      <ListOrdered size={15}/>
      <strong>{queue.length} queued{queue.some(q => q.paused) ? ' · Paused' : ''}</strong>
      <span class="z-fill z-clip">{queue[0].text}</span>
      <span>Manage</span>
    </button>
  {/if}
  {#if draft.error}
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
  <div class="box">
    {#if draft.attachments.length || draft.attaching}
      <div class="files">
        {#each draft.attachments as path (path)}
          <span class="file" title={path}>
            <button class="preview" aria-label={'Preview ' + filename(path)} onclick={() => previewFile(path)}>
              {#if /\.(jpe?g|png|webp)$/i.test(path)}<Image size={15}/>{:else}<FileText size={15}/>{/if}
              <span class="z-clip">{filename(path)}</span>
            </button>
            <button aria-label={'Remove ' + filename(path)} disabled={draft.sending} onclick={() => remove(path)}><X size={13}/></button>
          </span>
        {/each}
        {#if draft.attaching}<span class="file" role="status">Checking files…</span>{/if}
      </div>
    {/if}
    <textarea
      bind:this={input}
      rows="2"
      aria-label="Message Codex"
      placeholder={busy ? 'Add a follow-up or steer this turn…' : 'Ask Codex to build, fix or explain…'}
      value={draft.text}
      readonly={draft.sending}
      oninput={e => draft.change(e.currentTarget.value)}
      onkeydown={keydown}
      onpaste={paste}
    ></textarea>
    <div class="toolbar">
      <button class="z-icon" aria-label="Attach files" title="Attach up to 8 files · PNG, JPEG, WebP up to 8 MiB or plain text up to 256 KiB" disabled={draft.sending || draft.attachments.length >= 8} onclick={pick}>
        <Paperclip size={17}/>
      </button>
      {#if thread}
        <button class="z-icon" disabled={draft.sending || !!draft.attaching} aria-label="Draft stashes" title="Draft stashes" onclick={() => openLibrary('stashes')}>
          <Bookmark size={16}/>
        </button>
      {/if}
      {#if models.length && thread}
        <label class="control model" title={model?.model || draft.model}>
          <span class="z-clip">{model?.displayName || draft.model || 'Model'}</span>
          <ChevronDown size={13}/>
          <select aria-label="Model" value={model?.model || ''} disabled={busy || locked} onchange={e => selectModel(e.currentTarget.value)}>
            {#if !model}<option value="" disabled>Choose model</option>{/if}
            {#each models as option (option.model)}
              <option value={option.model}>{option.displayName || option.model}</option>
            {/each}
          </select>
        </label>
        {#if efforts.length}
          <label class="control effort" title={selectedEffort?.description || 'Reasoning effort'}>
            <span class="z-clip">{effort || 'Effort'}</span>
            <ChevronDown size={13}/>
            <select aria-label="Reasoning effort" value={selectedEffort?.reasoningEffort || ''} disabled={busy || locked} onchange={e => configure({ effort: e.currentTarget.value })}>
              {#if !selectedEffort}<option value="" disabled>Choose effort</option>{/if}
              {#each efforts as option (option.reasoningEffort)}
                <option value={option.reasoningEffort}>{option.reasoningEffort} · {option.description}</option>
              {/each}
            </select>
          </label>
        {/if}
      {:else if accountReady}
        <span class="z-mute">Codex</span>
      {/if}
      <span class="spacer"></span>
      {#if busy}
        <label class="control mode" title={mode === 'queue' ? 'Run after this turn succeeds' : 'Send to this turn now'}>
          {mode === 'queue' ? 'Queue' : 'Steer'}<ChevronDown size={13}/>
          <select aria-label="Delivery" value={mode} disabled={locked || stopping} onchange={e => draft.steering = e.currentTarget.value === 'steer' ? thread?.turnId ?? '' : ''}>
            <option value="queue">Queue after success</option>
            <option value="steer" disabled={!thread?.turnId}>Steer current turn</option>
          </select>
        </label>
        <button class="stop" aria-label={stopping ? 'Stopping' : 'Stop run'} title={'Stop run · ' + stopKey} disabled={stopping} onclick={stop}>
          {#if stopping}<LoaderCircle size={16} class="spin"/>{:else}<Square size={13} fill="currentColor"/>{/if}
        </button>
      {/if}
      {#if !accountReady && !busy}
        <button class="connect" onclick={connect}>Connect Codex</button>
      {:else}
        <button class="send" disabled={blocked} aria-label={label} title={label + ' · ' + sendKey} onclick={submit}>
          {#if draft.sending}<LoaderCircle size={18} class="spin"/>{:else}<ArrowUp size={19} strokeWidth={2.2}/>{/if}
        </button>
      {/if}
    </div>
  </div>
  <div class="context">
    <button class="folder" onclick={choose} title={thread?.cwd || 'Choose a workspace'} aria-label={thread?.cwd || 'Open folder'}>
      <Folder size={14}/><span class="z-clip">{thread ? filename(thread.cwd) : 'Open folder'}</span>
      <ChevronDown size={12}/>
    </button>
    {#if thread}
      <label class="control scope" title={busy ? 'Permissions cannot change during a run' : 'Codex sandbox · additional access needs approval'}>
        <ShieldCheck size={14}/>{draft.readOnly ? 'Read only' : 'Workspace write'}
        <ChevronDown size={12}/>
        <select aria-label="Permission scope" value={draft.readOnly ? 'read' : 'write'} disabled={busy || locked} onchange={e => configure({ readOnly: e.currentTarget.value === 'read' })}>
          <option value="read">Read only</option>
          <option value="write">Workspace write</option>
        </select>
      </label>
    {:else}
      <span class="shortcut">New line <kbd>Shift + Enter</kbd></span>
    {/if}
  </div>
</div>
{#if library && thread && libraryDraft === draft}
  <Library view={library} threadId={thread.id} text={draft.text} attachments={draft.attachments} {queue} {apply} {refresh} close={() => library = undefined}/>
{/if}
{#if preview}
  <Modal title={filename(preview.path) || 'Attachment'} width={720} close={() => preview = undefined}>
    {#await preview.content}
      <span role="status">Opening attachment…</span>
    {:then content}
      {#if content.data && /^data:image\/(png|jpeg|webp);base64,/.test(content.data)}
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
  .composer { width:100%; max-width:var(--column); margin-inline:auto; container-type:inline-size; }
  .queue,.warning,.file,.control,.toolbar,.folder,.send,.connect,.stop,.context,.file button {
    display:flex; align-items:center; gap:6px; min-width:0;
  }
  .queue,.warning { width:100%; gap:10px; margin-bottom:7px; padding:6px 12px; font-size:13px; text-align:left; }
  .queue { border-radius:9px; background:var(--panel); color:var(--muted); }
  .queue :is(strong,span:last-child) { color:var(--text); font-weight:550; }
  .queue:is(:hover,:focus-visible) span:last-child { color:var(--accent); }
  .warning { color:var(--danger); overflow-wrap:anywhere; max-height:14vh; overflow:auto; }
  .box {
    border-radius:19px; background:var(--raised);
    border:1px solid color-mix(in srgb,var(--line) 94%,var(--text));
    box-shadow:0 2px 3px #15251e05,0 5px 22px -6px #16221e13;
    transition:border-color .17s,box-shadow .17s;
  }
  .box:focus-within {
    border-color:color-mix(in srgb,var(--accent) 51%,var(--line));
    box-shadow:0 0 0 3px color-mix(in srgb,var(--accent) 6%,transparent),0 5px 22px -6px #16221e13;
  }
  textarea {
    display:block; resize:none; border:0; padding:0 17px; margin:15px 0 10px;
    width:100%; background:none; font-size:var(--reading); line-height:1.53;
    outline:none; min-height:3.06em; max-height:24vh; field-sizing:content;
  }
  textarea::placeholder { color:var(--muted); opacity:.9; }
  .files { display:flex; flex-wrap:wrap; gap:6px; margin:13px 13px 0; max-height:12vh; overflow:auto; }
  .file { max-width: min(260px,100%); padding:4px; border:1px solid var(--line); font-size:12px; background:var(--panel); border-radius:9px; gap:2px; }
  .file button { width:22px; height:22px; justify-content:center; border-radius:5px; }
  .file :global(svg),.scope :global(svg),.control :global(svg),.file button { flex:none }
  .file .preview { width:auto; flex:1; padding-inline:5px }
  img { display:block; max-width:100%; max-height:70vh; margin:auto; object-fit:contain; }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; font:13px/1.55 var(--mono); max-height:64vh; overflow:auto; padding:12px; background:var(--panel); border-radius:9px; }
  .toolbar { padding:0 10px 10px; gap:2px; flex-wrap:wrap; }
  .spacer { flex:1 }
  .control,.folder { position:relative; border-radius:7px; padding:5px 7px; font-size:13px; font-weight:500; color:var(--muted); white-space:nowrap; }
  .control:has(:focus-visible) { outline:2px solid var(--accent); outline-offset:1px; }
  .control:hover:not(:has(:disabled)),.file button:hover,.folder:hover { color:var(--text); background:var(--hover); }
  .control:has(:disabled) :global(.lucide-chevron-down) { display:none }
  .model { color:var(--text); max-width:40%; margin-left:3px; }
  .effort { text-transform:capitalize; max-width:22%; }
  select { position:absolute; inset:0; width:100%; height:100%; opacity:0; cursor:pointer; }
  select:disabled { cursor:default; }
  option { color:var(--text); background:var(--raised); }
  .mode { color:var(--accent); }
  .send,.stop,.connect { background:var(--accent); color:var(--bg); border-radius:11px; margin-left:4px; width:34px; height:34px; justify-content:center; }
  .send:disabled { opacity:1; background:var(--panel); color:var(--muted); }
  .send:enabled:hover,.connect:hover { background:color-mix(in srgb,var(--accent) 85%,var(--text)); }
  .stop { color:var(--text); background:var(--panel); }
  .stop:enabled:hover { background:var(--hover); color:var(--danger); }
  .connect { width:auto; padding:0 13px; font-size:13px; font-weight:550; }
  .context { justify-content:space-between; gap:10px; margin:6px 2px 0; color:var(--muted); }
  .folder,.scope,.shortcut { font-size:12px; }
  .scope { flex:none; }
  .shortcut { white-space:nowrap; padding-right:7px; }
  kbd { padding-left:4px; }
  .composer :global(.spin) { animation:rotate .8s linear infinite; }
  @keyframes rotate { to { transform:rotate(360deg) } }
  @container (max-width:470px) {
    .toolbar { gap:1px; padding-inline:7px; }
    .control,.folder { padding-inline:5px; gap:4px; }
    .toolbar:has(.mode) .model { max-width:24%; }
    .toolbar:has(.mode) .effort { max-width:17%; }
    .context { gap:2px; }
    .model { margin-left:0; }
  }
  @container (max-width:330px) {
    .shortcut { display:none }
    .context { flex-wrap:wrap }
  }
</style>
