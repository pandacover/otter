<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import AlertTriangle from 'lucide-svelte/icons/triangle-alert'
  import ArrowDown from 'lucide-svelte/icons/arrow-down'
  import ChevronUp from 'lucide-svelte/icons/chevron-up'
  import RefreshCcw from 'lucide-svelte/icons/refresh-ccw'
  import { call, on } from './bridge'
  import { labels, reason, type Message, type PendingRequest, type SessionEvent, type Thread } from './session'
  import { merge, pageSize, positions, type Anchor, type Page } from './timeline/history'
  import Item from './timeline/Item.svelte'
  import Approval from './timeline/Approval.svelte'

  let { thread, notify, jump, revision, preview, refresh, requests }: {
    thread: Thread
    notify: (s: string) => void
    jump?: { seq: number; nonce: number }
    revision: number
    preview: (html: string) => void
    refresh: () => void
    requests: PendingRequest[]
  } = $props()
  // The parent keys this view by thread. Keep the IPC target immutable.
  const id = untrack(() => thread.id)
  const pending = $derived(requests.filter(r => r.threadId === id))
  let viewport: HTMLDivElement
  let column: HTMLDivElement
  let messages = $state.raw<Message[]>([])
  let lastSeq = $state(0)
  const newer = $derived((messages.at(-1)?.seq ?? 0) < lastSeq)
  let earlier = $state(false)
  let following = $state(true)
  let loading = $state(false)
  let failure = $state('')
  let highlighted = $state<number>()
  let mounted = $state(false)
  let disposed = false
  let generation = 0
  let animation = 0
  let remember = 0
  let lastNonce: number | undefined
  let lastRevision: number | undefined
  let lastEvent = -1
  const incoming = new Map<string, Message>()

  function anchor(): Anchor | undefined {
    if (!viewport?.isConnected || following) return
    const top = viewport.getBoundingClientRect().top
    for (const node of viewport.querySelectorAll<HTMLElement>('[data-seq]')) {
      const bounds = node.getBoundingClientRect()
      if (bounds.bottom > top) return { seq: Number(node.dataset.seq), offset: bounds.top - top }
    }
  }

  function place(target?: Anchor) {
    if (disposed) return
    if (following) viewport.scrollTop = viewport.scrollHeight
    else if (target) {
      const node = viewport.querySelector<HTMLElement>(`[data-seq="${target.seq}"]`)
      if (node) viewport.scrollTop += node.getBoundingClientRect().top - viewport.getBoundingClientRect().top - target.offset
    }
  }

  function scrolled() {
    if (loading) return
    const bottom = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight
    following = !newer && bottom < 12
    clearTimeout(remember)
    if (following) positions.delete(id)
    else remember = window.setTimeout(() => {
      const saved = anchor()
      if (saved) positions.set(id, saved)
    }, 100)
  }

  type Load = 'latest' | 'anchor' | 'older' | 'newer'
  function history(params: Record<string, number>) {
    return call<Page>('session', 'history', { threadId: id, limit: pageSize, ...params })
  }

  async function load(mode: Load, target?: Anchor) {
    const token = ++generation
    loading = true
    failure = ''
    const before = messages[0]?.seq
    const end = messages.at(-1)?.seq ?? 0
    try {
      const [page, latest] = await Promise.all([
        history(mode === 'older' ? { before } : mode === 'newer' ? { before: end + pageSize + 1 } :
          target ? { around: target.seq } : {}),
        target ? history({ limit: 1 }) : undefined
      ])
      if (disposed || generation !== token) return
      const prev = target ?? anchor()
      if (mode === 'latest') following = true
      if (target || mode === 'older') following = false
      const extending = mode === 'older' || mode === 'newer'
      const pivot = mode === 'older' ? before - 1 : mode === 'newer' ? end + 1 : target?.seq ?? 'last'
      const next = merge(id, extending ? messages : [], page.messages, pivot)
      lastSeq = Math.max(lastSeq, latest?.messages.at(-1)?.seq ?? 0, next.at(-1)?.seq ?? 0)
      earlier = mode === 'newer' ? earlier || next[0]?.seq > before : page.hasMore || next[0]?.seq > 1
      messages = next
      await tick()
      if (disposed || generation !== token) return
      place(prev)
      if (target && !messages.some(m => m.seq === target.seq)) notify('This message is no longer available.')
    } catch (err) {
      if (!disposed && generation === token) failure = reason(err)
    } finally {
      if (!disposed && generation === token) {
        loading = false
        if (incoming.size) flush()
      }
    }
  }

  function flush() {
    animation = 0
    if (loading || disposed || !incoming.size) return
    const batch = [...incoming.values()]
    incoming.clear()
    // New output must never evict the passage being read. Keep a cursor to the
    // unseen tail and only patch existing rows while viewing an older page.
    const end = messages.at(-1)?.seq ?? 0
    const start = messages[0]?.seq ?? 0
    const additions = batch.filter(m => m.seq >= start && (following || m.seq <= end))
    lastSeq = Math.max(lastSeq, ...batch.map(m => m.seq))
    if (!additions.length) return
    messages = merge(id, messages, additions, following ? 'last' : positions.get(id)?.seq ?? 'first')
    earlier ||= messages[0]?.seq > 1
    if (following) void tick().then(() => place())
  }

  function receive(event: SessionEvent & { message?: Message }) {
    const item = event.message
    if (disposed || event.kind !== 'message' || item?.threadId !== id || event.seq <= lastEvent) return
    lastEvent = event.seq
    incoming.set(item.id, item)
    if (!animation) animation = requestAnimationFrame(flush)
  }

  function reload() {
    const position = anchor()
    void load(position ? 'anchor' : 'latest', position)
  }
  $effect(() => {
    if (!mounted) return
    const target = jump
    const version = revision
    untrack(() => {
      const initial = lastRevision === undefined
      lastRevision = version
      if (target && lastNonce !== target.nonce) {
        lastNonce = target.nonce
        highlighted = target.seq
        void load('anchor', { seq: target.seq, offset: 40 })
      } else if (initial && positions.has(id)) {
        void load('anchor', positions.get(id))
      } else reload()
    })
  })

  onMount(() => {
    let unsubscribe: (() => void) | undefined
    const resize = new ResizeObserver(() => { if (!loading && following) place() })
    resize.observe(viewport)
    resize.observe(column)
    void on('session', receive).then(stop => {
      if (disposed) stop()
      else { unsubscribe = stop; mounted = true }
    }, err => {
      if (!disposed) {
        notify('Live output unavailable. ' + reason(err))
        mounted = true
      }
    })
    return () => {
      const saved = anchor()
      if (saved) positions.set(id, saved)
      else if (following) positions.delete(id)
      clearTimeout(remember)
      disposed = true
      cancelAnimationFrame(animation)
      resize.disconnect()
      unsubscribe?.()
    }
  })

  async function copy(text: string) {
    try { await navigator.clipboard.writeText(text); notify('Copied to clipboard') }
    catch { notify('Clipboard unavailable. Select the text and press Ctrl+C.') }
  }
  async function latest() {
    highlighted = undefined
    if (newer) await load('latest')
    else { following = true; place() }
    if (!disposed && pending.length) column.querySelector('section[aria-label]')?.scrollIntoView({ block: 'start' })
  }
</script>

<div class="timeline">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (This scrolling region must be reachable by keyboard.) -->
  <div class="viewport" role="region" aria-label="Conversation" aria-busy={loading} tabindex="0" bind:this={viewport} onscroll={scrolled}>
    <div class="column" bind:this={column}>
      {#if earlier}
        <button class="page z-btn" disabled={loading} onclick={() => load('older')}><ChevronUp size={14}/>Earlier messages</button>
      {/if}
      {#each messages as message (message.id)}
        <Item {message} {copy} {preview} pause={() => following = false} highlighted={highlighted === message.seq}/>
      {/each}
      {#if newer}
        <button class="page z-btn" disabled={loading} onclick={() => load('newer')}>Newer messages<ArrowDown size={14}/></button>
      {/if}
      {#if failure}
        <div class="notice" role="alert">
          <strong>Couldn’t load history</strong>
          <div>{failure}</div>
          <button class="z-btn" onclick={reload}><RefreshCcw size={14}/>Retry</button>
        </div>
      {/if}
      {#if thread.status === 'needsReview' || thread.error || thread.status === 'failed' || thread.status === 'partial'}
        <div class="notice" role="status">
          <strong class="z-flex"><AlertTriangle size={16}/>{labels[thread.status] || 'Task error'}</strong>
          {#if thread.error}<div>{thread.error}</div>{/if}
          {#if thread.status === 'needsReview'}
            <div>Zero couldn’t confirm the outcome. Files or external services may have changed. Inspect the last operation and review changes before continuing.</div>
          {/if}
        </div>
      {:else if thread.status === 'stopped'}
        <div class="progress z-mute">Stopped · Changes already made may remain</div>
      {:else if thread.status === 'running' || thread.status === 'starting' || thread.status === 'stopping'}
        <div class="progress z-mute" role="status">{thread.status === 'running' ? 'Working' : labels[thread.status]}…</div>
      {/if}
      {#each pending as request (request.requestId)}
        <div class="pending"><Approval {request} {thread} {refresh}/></div>
      {/each}
    </div>
  </div>
  {#if (!following || newer) && !loading}
    <button class="latest z-btn" onclick={latest}>
      <ArrowDown size={14}/>{pending.length ? 'Review requests' : 'Jump to latest'}
    </button>
  {/if}
</div>

<style>
  .timeline { position:relative; min-width:0; flex:1; min-height:0; width:100%; }
  .viewport { height:100%; overflow:auto; scrollbar-gutter:stable both-edges; overscroll-behavior:contain; padding:0 24px; outline-offset:-3px; }
  .column { max-width:var(--column); margin:0 auto; padding:14px 0 32px; font-size:var(--reading); line-height:1.65; }
  .page { margin:6px auto 15px; color:var(--muted); border:none; background:none; }
  .latest { position:absolute; left:50%; transform:translateX(-50%); bottom:12px; box-shadow:0 3px 14px #0001; border-radius:18px; white-space:nowrap; padding:6px 13px; }
  .latest:enabled:hover { background:var(--panel); color:var(--accent) }
  .notice { background:color-mix(in srgb,var(--danger) 5%,var(--bg)); padding:14px 16px; border-radius:12px; font-size:14px; line-height:1.52; overflow-wrap:anywhere; margin:14px 0; }
  .notice strong { color:var(--danger) }
  .notice > :global(* + *) { margin-top:6px }
  .pending,.progress { margin-top:16px }
  .progress { font-size:13px }
</style>
