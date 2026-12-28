<script lang="ts">
  import { onMount } from 'svelte'
  import { ArrowDown, ArrowUp, Pause, Pencil, Play, Trash2 } from 'lucide-svelte'
  import Flyout from '../Flyout.svelte'
  import { call } from '../bridge'
  import { speedOptions, standardTier, type Model, type Queued } from '../session'

  interface Stash { id: string; name: string; text: string; attachments: string[] }
  interface Props {
    anchor: HTMLElement
    view: 'queue' | 'stashes'
    threadId: string
    text: string
    attachments: string[]
    queue: Queued[]
    models: Model[]
    turnId?: string
    archived?: boolean
    editQueued: (item:Queued) => void
    apply: (text: string, paths: string[]) => void
    refresh: () => void
    close: () => void
  }
  let { anchor, view, threadId, text, attachments, queue, models, turnId, archived, editQueued, apply, refresh, close }: Props = $props()
  let stashes = $state<Stash[]>([])
  let pending = $state(false)
  let error = $state('')
  let name = $state('')
  let deleting = $state('')
  let disposed = false
  const hasDraft = $derived(!!text.trim() || attachments.length > 0)
  const paused = $derived(queue.some(q => q.paused))

  function speed(item:Queued) {
    const tier = item.serviceTier ?? standardTier
    return speedOptions(models.find(m => m.model === item.model)).find(s => s.value === tier)?.label ?? tier
  }

  async function once(action: () => Promise<void>) {
    if (pending) return
    pending = true
    error = ''
    try {
      await action()
    } catch (e) {
      error = String(e)
    } finally {
      pending = false
    }
  }

  async function loadStashes() {
    stashes = await call<Stash[]>('session', 'stashes', { threadId })
  }
  function save() {
    if (!name.trim() || !hasDraft) return
    void once(async () => {
      await call('session', 'stash', { threadId, name: name.trim(), text, attachments })
      if (disposed) return
      apply('', [])
      refresh()
      close()
    })
  }
  function remove(id: string) {
    void once(async () => {
      await call('session', 'deleteStash', { threadId, id })
      await loadStashes()
      refresh()
      deleting = ''
    })
  }
  function restore(item: Stash) {
    const paths = [...new Set([...attachments, ...item.attachments])]
    if (paths.length > 8) { error = 'Remove attachments first. A draft can have up to eight files.'; return }
    apply([text, item.text].filter(Boolean).join('\n\n'), paths)
    close()
  }
  function sendNow(item: Queued) {
    if (!turnId || archived) return
    void once(async () => {
      try {
        await call('session','send',{threadId, turnId, mode:'steer', queueId:item.id})
        if (!disposed) close()
      } finally { await refresh() }
    })
  }
  function edit(item: Queued) {
    void once(async () => {
      if (!paused) await call('session','queue',{threadId, op:'pause'})
      if (!disposed) editQueued(item)
      await refresh()
    })
  }
  function manage(op: 'pause' | 'resume' | 'up' | 'down' | 'remove', id?: string) {
    void once(async () => {
      await call('session', 'queue', { threadId, op, id })
      deleting = ''
      await refresh()
    })
  }
  onMount(() => {
    if (view === 'stashes') void once(loadStashes)
    return () => { disposed = true }
  })
</script>

<Flyout {anchor} form width={390} label={view === 'stashes' ? 'Draft stashes' : 'Message queue'} {close}>
  <strong>{view === 'stashes' ? 'Draft stashes' : 'Message queue'}</strong>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if view === 'stashes'}
    <p class="z-mute">Save this draft for later. Restoring a stash adds it to your current draft.</p>
    {#if hasDraft}
      <form class="z-flex" onsubmit={(event) => { event.preventDefault(); save() }}>
        <input data-focus class="z-field z-fill" aria-label="Stash name" placeholder="Name this draft" bind:value={name} maxlength="100" />
        <button class="z-primary" disabled={pending || !name.trim()}>Stash draft</button>
      </form>
    {/if}
    {#each stashes as item (item.id)}
      <div class="item">
        <div class="z-flex">
          <strong class="z-fill">{item.name}</strong>
          {#if deleting === item.id}
            <button class="z-btn" onclick={() => deleting = ''}>Cancel</button>
            <button class="z-btn z-danger" disabled={pending} onclick={() => remove(item.id)}>Discard</button>
          {:else}
            <button class="z-btn" disabled={pending} onclick={() => restore(item)}>Restore</button>
            <button class="z-icon" aria-label="Discard stash" onclick={() => deleting = item.id}><Trash2 size={15}/></button>
          {/if}
        </div>
        <div class="preview">{item.text}</div>
        {#if item.attachments.length}<div class="z-mute">{item.attachments.join(' · ')}</div>{/if}
      </div>
    {:else}
      <p class="z-mute">{pending ? 'Loading…' : 'No saved drafts in this thread.'}</p>
    {/each}
  {:else}
    <div class="z-flex">
      <p class="z-fill z-mute">
        {paused ? 'Paused. Resume to allow queued prompts to run.' : 'Messages run in order after a successful turn.'}
      </p>
      {#if queue.length}
        <button class="z-btn" disabled={pending || (archived && paused)} onclick={() => manage(paused ? 'resume' : 'pause')}>
          {#if paused}<Play size={14}/> Resume{:else}<Pause size={14}/> Pause{/if}
        </button>
      {/if}
    </div>
    {#each queue as item, i (item.id)}
      <div class="item">
        <div class="z-flex">
          <strong class="z-fill">{i + 1} / {queue.length} {item.model || ''} {item.effort || ''} · {speed(item)}</strong>
          {#if deleting === item.id}
            <button class="z-btn" onclick={() => deleting = ''}>Cancel</button>
            <button class="z-btn z-danger" disabled={pending} onclick={() => manage('remove', item.id)}>Remove</button>
          {:else}
            <button class="z-icon" aria-label="Move up" disabled={pending || !i} onclick={() => manage('up', item.id)}><ArrowUp size={15}/></button>
            <button class="z-icon" aria-label="Move down" disabled={pending || i + 1 === queue.length} onclick={() => manage('down', item.id)}><ArrowDown size={15}/></button>
            <button class="z-icon" aria-label="Edit in composer" title="Pause queue and edit in composer" disabled={pending||archived} onclick={()=>edit(item)}><Pencil size={15}/></button>
            <button class="z-icon" aria-label="Remove message" disabled={pending} onclick={() => deleting = item.id}><Trash2 size={15}/></button>
          {/if}
        </div>
        <div class="preview">{item.text}</div>
        {#if turnId && !archived && !deleting}
          <button class="z-btn" disabled={pending} title="Steer this turn using its current model, effort and speed" onclick={()=>sendNow(item)}>Send now</button>
          <small class="z-mute">Uses the running turn’s settings</small>
        {/if}
        {#if item.attachments.length}<div class="z-mute">{item.attachments.join(' · ')}</div>{/if}
      </div>
    {:else}
      <p class="z-mute">The queue is empty.</p>
    {/each}
  {/if}
</Flyout>

<style>
  form { margin:16px 0 }
  .item { border-top:1px solid var(--line); margin-top:12px; padding-top:12px; overflow-wrap:anywhere }
  .preview { white-space:pre-wrap; max-height:130px; overflow:auto; margin:4px 0 }
  strong { font-weight:600; font-size:13px }
  [role=alert] { color:var(--danger) }
</style>
