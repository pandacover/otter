<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { ArrowUp, Bookmark, ChevronDown, FileText, Pencil, Play, X } from 'lucide-svelte'
  import { call } from '../bridge'
  import { reason, type Queued } from '../session'
  import { maxAttachments, type Draft } from './drafts.svelte'

  interface Stash { id: string; text: string; attachments: string[] }
  let { threadId, turnId, archived, queue, draft, editingId, editQueued, cancelEdit, focus, refresh, notify }: {
    threadId: string
    turnId?: string
    archived: boolean
    queue: Queued[]
    draft: Draft
    editingId?: string
    editQueued: (item: Queued, resume: boolean) => void
    cancelEdit: () => void
    focus: () => void
    refresh: () => void | Promise<void>
    notify: (message: string) => void
  } = $props()

  let stashes = $state<Stash[]>([])
  let drawer = $state<HTMLElement>()
  let opened = $state(false)
  let active = $state(0)
  let expanded = $state(false)
  let pending = $state(false)
  let pulse = $state(0)
  let disposed = false
  let loaded: Promise<void>
  const paused = $derived(queue.some(q => q.paused))
  const visible = $derived(queue.length > 3 && !expanded ? queue.slice(0, 2) : queue)
  const disabled = $derived(pending || archived || !!editingId || draft.sending || !!draft.attaching)
  const snippet = (item: Stash) => item.text.trim().replace(/\s+/g, ' ') || item.attachments.map(filename).join(', ')
  const filename = (path: string) => path.split(/[\\/]/).pop() || path

  onMount(() => {
    loaded = call<Stash[]>('session', 'stashes', { threadId }).then(items => {
      if (!disposed && Array.isArray(items)) stashes = items
    }).catch(e => notify(reason(e)))
    return () => { disposed = true }
  })

  async function once(action: () => Promise<void>) {
    if (pending) return
    pending = true
    try { await action() }
    catch (e) { notify(reason(e)) }
    finally { pending = false }
  }

  function close() {
    opened = false
    if (!disposed) focus()
  }

  async function toggle() {
    if (opened) return close()
    opened = true
    active = 0
    await tick()
    drawer?.focus({ preventScroll: true })
  }

  async function remove(item: Stash) {
    await call('session', 'deleteStash', { threadId, id: item.id })
    stashes = stashes.filter(s => s.id !== item.id)
    if (!stashes.length) close()
    else active = Math.min(active, stashes.length - 1)
  }

  async function restore(item: Stash) {
    const target = draft
    const paths = [...new Set([...target.attachments, ...item.attachments])]
    if (paths.length > maxAttachments) throw Error('Attach up to 100 files per message.')
    const text = item.text ? [target.text.trimEnd(), item.text].filter(Boolean).join('\n\n') : target.text
    target.change(text, paths)
    // Consume only once the merged draft is durable.
    await target.writes.flush()
    await remove(item)
    close()
  }

  let restoreAfterSave = false
  export function stash() {
    if (pending && !draft.text.trim() && !draft.attachments.length && stashes.length===1) {
      // A second shortcut can arrive while the empty draft is still being saved.
      restoreAfterSave = true
      return
    }
    if (disabled) return
    const target = draft
    const text = target.text
    const attachments = [...target.attachments]
    return once(async () => {
      await loaded
      if (disposed || target !== draft || target.sending || target.attaching) return
      if (!text.trim() && !attachments.length) {
        if (stashes.length === 1) await restore(stashes[0])
        else await toggle()
        return
      }
      const item = await call<Stash>('session', 'stash', { threadId, text: text.trimEnd(), attachments })
      stashes.unshift(item)
      pulse++
      if (target.text === text && target.attachments.length === attachments.length &&
          attachments.every((path, i) => path === target.attachments[i])) {
        target.change('', [])
        try {
          await target.writes.flush()
          if (restoreAfterSave && target === draft && !disposed && !target.text && !target.attachments.length) await restore(item)
        } finally { restoreAfterSave = false }
      }
      close()
    })
  }

  export function edit(item?: Queued) {
    if (!item || disabled) return
    const resume = !paused
    return once(async () => {
      if (resume) await call('session', 'queue', { threadId, op: 'pause' })
      if (!disposed) {
        if (!visible.some(row => row.id === item.id)) expanded = true
        editQueued(item, resume)
      } else if (resume) await call('session', 'queue', { threadId, op: 'resume' })
      await refresh()
    })
  }

  function manage(op: 'resume' | 'remove', id?: string) {
    return once(async () => {
      await call('session', 'queue', { threadId, op, id })
      await refresh()
    })
  }

  export function sendNow(item = queue[0]) {
    if (!item || disabled) return
    if (!turnId) {
      if (paused && queue[0] === item) return manage('resume')
      return
    }
    return once(async () => {
      try { await call('session', 'send', { threadId, turnId, mode: 'steer', queueId: item.id }) }
      finally { await refresh() }
    })
  }

  function keys(event: KeyboardEvent) {
    if (!opened || event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey) return
    const mod = event.metaKey || event.ctrlKey
    const item = stashes[active]
    if (event.key === 'Escape' && !mod) close()
    else if (!mod && (event.key === 'ArrowDown' || event.key === 'ArrowUp') && item) {
      active = (active + stashes.length + (event.key === 'ArrowDown' ? 1 : -1)) % stashes.length
      void tick().then(() => drawer?.querySelector('.highlight')?.scrollIntoView?.({block:'nearest'}))
    } else if (item && mod && event.key === 'Backspace') {
      if (!event.repeat && !disabled) void once(() => remove(item))
    } else if (item && event.key === 'Enter' && !mod && !(event.target instanceof HTMLButtonElement)) {
      if (!event.repeat && !disabled) void once(() => restore(item))
    } else return
    event.stopPropagation()
    event.preventDefault()
  }
</script>

<svelte:window onkeydown={keys} onpointerdown={e => {
  if (opened && !drawer?.contains(e.target as Node)) opened = false
}} />

{#if queue.length}
  <section class="queue" aria-label="Queued messages">
    <ol>
      {#each visible as item, i (item.id)}
        <li aria-label={'Queued message ' + (i+1) + ' of ' + queue.length + ', not sent'}>
          <div class={['bubble', { editing: editingId === item.id }]}>
            {#if item.attachments.length}
              <div class="attachments">{#each item.attachments as path}<span title={path}>{filename(path)}</span>{/each}</div>
            {/if}
            {#if item.text}<p dir="auto">{item.text}</p>{/if}
          </div>
          <div class="actions">
            {#if editingId === item.id}
              <span>Editing in the composer</span>
              <button aria-label="Cancel editing queued message" disabled={draft.sending} onclick={cancelEdit}>Cancel</button>
            {:else}
              {#if turnId || (paused && !i)}
                <button disabled={disabled} title={turnId ? 'Send into the current turn' : 'Start a turn with this message'}
                  onpointerdown={e => e.preventDefault()} onclick={() => sendNow(item)}>
                  <ArrowUp size={14}/>Send now
                  {#if !i}<kbd>Ctrl</kbd><kbd>⇧</kbd><kbd>↵</kbd>{/if}
                </button>
              {/if}
              <button aria-label="Edit queued message" title={i === queue.length-1 ? 'Edit in the composer (Alt+↑)' : 'Edit in the composer'}
                disabled={disabled} onclick={() => edit(item)}><Pencil size={14}/></button>
              <button aria-label="Remove queued message" title="Remove from queue" disabled={disabled}
                onpointerdown={e => e.preventDefault()} onclick={() => manage('remove', item.id)}><X size={14}/></button>
            {/if}
          </div>
        </li>
      {/each}
    </ol>
    {#if queue.length > 3}
      <button class="show" aria-expanded={expanded} onpointerdown={e => e.preventDefault()} onclick={() => expanded = !expanded}>
        {expanded ? 'Show fewer' : 'Show all ' + queue.length + ' queued'}<ChevronDown size={14}/>
      </button>
    {/if}
    {#if paused && turnId && !editingId}
      <button class="show" disabled={disabled} onclick={() => manage('resume')}><Play size={12}/>Resume</button>
    {/if}
  </section>
{/if}

{#if opened}
  <section class="drawer" data-stash-drawer bind:this={drawer} tabindex="-1" aria-label="Stash">
    <button class="row" aria-label="Close stash" onclick={close}>
      <Bookmark size={14}/>Stash<span class="count">{stashes.length}</span><ChevronDown size={14}/>
    </button>
    <ul aria-label="Stashed prompts">
      {#each stashes as item, i (item.id)}
        <li class={['row', {highlight: i === active}]} onpointermove={() => active = i} onfocusin={() => active = i}>
          <FileText size={14}/>
          <button class="snippet" dir="auto" aria-label={'Restore stashed prompt: ' + snippet(item)}
            disabled={disabled} onclick={() => once(() => restore(item))}>{snippet(item)}</button>
          {#if item.attachments.length}<span>{item.attachments.length} files</span>{/if}
          <button aria-label="Delete stashed prompt" title="Delete stashed prompt (Ctrl+Backspace)"
            disabled={disabled} onclick={() => once(() => remove(item))}><X size={14}/></button>
        </li>
      {:else}
        <li class="row">Nothing stashed yet. Press Ctrl+S with a prompt in the composer to stash it.</li>
      {/each}
    </ul>
  </section>
{:else if stashes.length}
  <div class="badge">
    <button class="row" aria-label={'Stashed prompts: ' + stashes.length + '. Open stash.'}
      aria-expanded="false" disabled={disabled} onpointerdown={e => e.preventDefault()} onclick={toggle}>
      <Bookmark size={14}/>Stash
      {#key pulse}<span class={['count',{pulse: !!pulse}]}>{stashes.length}</span>{/key}
    </button>
  </div>
{/if}

<style>
  ol,ul,p { margin:0; padding:0; list-style:none }
  button,.actions,.attachments,.row { display:flex; align-items:center; gap:4px; min-width:0 }
  button { color:inherit; border-radius:var(--control-radius,8px); padding:0 6px; height:24px; font-weight:500 }
  button:enabled:hover,.highlight { background:var(--hover); color:var(--text) }
  .queue,ol,ol li,.bubble { display:flex; flex-direction:column; gap:8px; min-width:0 }
  .queue,ol,ol li { align-items:end }
  .queue { padding-bottom:16px; max-height:36dvh; overflow:auto; overscroll-behavior:contain }
  .queue,.drawer,.badge { color:var(--muted); font-size:12px; line-height:16px }
  ol,ol li { width:100% }
  ol { gap:12px }
  ol li { gap:4px }
  .bubble { font-size:14px; line-height:20px; max-width:80%; border:1px dashed color-mix(in srgb,var(--muted) 40%,transparent); border-radius:16px; padding:8px 12px; overflow-wrap:anywhere }
  .editing { border-color:color-mix(in srgb,var(--accent) 60%,transparent); color:var(--text) }
  .attachments { flex-wrap:wrap }
  p { white-space:pre-wrap }
  .actions,.show { gap:2px; padding-right:4px }
  .actions span { padding:0 4px; color:var(--text) }
  .actions button:has(:global(svg):only-child) { padding:0 5px }
  .show[aria-expanded=true] :global(svg) { transform:rotate(180deg) }
  kbd { font-size:11px;font-weight:500; color:var(--muted) }
  .badge,.drawer { background:var(--chat-composer-glass-surface,var(--raised)); border:1px solid var(--chat-composer-outline,var(--line)); border-radius:12px 12px 0 0; padding:5px 4px 21px; margin:0 22px -16px; min-width:0; outline:none }
  .badge { width:fit-content; margin-left:auto }
  .row { padding:0; gap:4px; min-height:24px; width:100%; text-align:start; font-weight:400 }
  .row :global(svg) { margin:0 5px; flex:none }
  .row button { padding:0; font-weight:400 }
  .count { min-width:24px; font-weight:500; font-variant-numeric:tabular-nums; text-align:center }
  .snippet { display:block; flex:1; white-space:nowrap; text-align:start; overflow:hidden; text-overflow:ellipsis; color:var(--text) }
  ul { max-height:min(24rem,40dvh); overflow-y:auto }
  @media (prefers-reduced-motion:no-preference) {
    .pulse { animation:pulse .48s ease-out }
    @keyframes pulse { from { transform:translateY(2px); opacity:0 } 45% { color:var(--text) } }
  }
  @media (pointer:coarse) { kbd { display:none } }
</style>
