<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import AlertTriangle from 'lucide-svelte/icons/triangle-alert'
  import ArrowDown from 'lucide-svelte/icons/arrow-down'
  import RefreshCcw from 'lucide-svelte/icons/refresh-ccw'
  import { call, on } from './bridge'
  import { labels, reason, type Message, type PendingRequest, type SessionEvent, type Thread, type RewindMode } from './session'
  import { elapsed, groupMessages, groupSteps, merge, pageSize, positions, toolFailed, toolHeadline, toolRunning, toolSummary, workTitle, type Anchor, type Page } from './timeline/history'
  import { ChevronRight, CodeXml, Hammer } from 'lucide-svelte'
  import { workspaceLine, workspacePath } from './timeline/files'
  import FileMenu from './FileMenu.svelte'
  import Item, { clock, toolIcon } from './timeline/Item.svelte'
  import Approval from './timeline/Approval.svelte'

  let { thread, outgoing, openBranch, rewind, requestFocus, notify, jump, revision, preview, refresh, requests, reviewFile, reviewTurn }: {
    outgoing?: Message
    reviewTurn?: (id: number) => void
    reviewFile?: (path:string,line?:number)=>void
    thread: Thread
    notify: (s: string) => void
    openBranch?: (t:Thread)=>void
    rewind?: (message:Message,mode:RewindMode)=>void
    requestFocus?: {id:string}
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
  const provisional = $derived(outgoing && !messages.some(m=>m.operationId===outgoing?.operationId) ? outgoing : undefined)
  type Summary = {expired?:boolean; id:number; runId:string; count?:number; limited?:boolean; complete:boolean}
  let summaries = $state.raw<Summary[]>([])
  const folder = $derived(thread.cwd)
  const taskStatus = $derived(thread.status)
  const run = $derived(thread.runId)
  const saving = $derived(!!thread.checkpointPending)
  const hasReview = $derived(!!reviewTurn)
  let summaryFolder = untrack(() => thread.cwd)
  $effect(() => {
    const cwd = folder
    if (summaryFolder !== cwd) {
      summaryFolder = cwd
      summaries = []
    }
    // A new run can start and finish between two snapshots.
    const status = taskStatus
    void run
    if (!hasReview || status === 'idle' || saving) return
    let current = true
    // Keep previous review rows mounted while the new summary is in flight.
    void call<Summary[]>('git', 'summaries', { threadId:id, cwd }).then(rows => {
      if (current && Array.isArray(rows)) summaries = rows
    }).catch(() => {}) // Checkpoints are optional in plain folders.
    return () => { current = false }
  })
  let lastSeq = $state(0)
  const newer = $derived((messages.at(-1)?.seq ?? 0) < lastSeq)
  let earlier = $state(false)
  let following = $state(true)
  let loading = $state(false)
  let paging = $state<Load>()
  let showLoading = $state(false)
  $effect(() => {
    if (!loading || paging === 'fill') {
      showLoading = false
      return
    }
    // Fast local reads shouldn't flash a loading banner.
    const timer = setTimeout(() => showLoading = true, 180)
    return () => clearTimeout(timer)
  })
  let failure = $state('')
  let failedPage = $state<Load>()
  let previousTop = 0
  let highlighted = $state<number>()
  const groups = $derived(groupMessages(messages, thread, newer))
  const active = $derived(!newer && taskStatus === 'running' && !provisional)
  const start = $derived(active && run ? messages.find(m => m.runId === run && m.runStarted != null)?.runStarted : undefined)
  const liveRow = $derived(active && run ? groups.find(g => g.first.runId === run && g.first.role !== 'user') : undefined)
  let now = $state(Date.now())
  $effect(() => {
    if (start == null) return
    now = Date.now()
    const timer = setInterval(() => now = Date.now(), 1000)
    return () => clearInterval(timer)
  })
  let expanded = $state<Record<string, boolean>>({})
  // Reveal a search hit before the next tick positions its row. Remember
  // manual expansion across streaming updates and history refreshes.
  const selectedGroup = $derived(highlighted == null ? undefined :
    groups.find(group => group.work?.some(m => m.seq === highlighted)))
  const selectedFold = $derived(selectedGroup?.key)
  const selectedBatch = $derived(selectedGroup?.work && !selectedGroup.liveTools
    ? groupSteps(selectedGroup.work).find(step => step.calls?.some(m => m.seq === highlighted))?.key
    : undefined)
  $effect.pre(() => {
    void jump?.nonce
    if (selectedFold) expanded[selectedFold] = true
    if (selectedBatch) expanded[selectedBatch] = true
  })
  let mounted = $state(false)
  let disposed = false
  let focusedRequest: {id:string} | undefined
  let generation = 0
  let branching = $state(false)
  async function branchAt(message:Message,action:RewindMode|'fork') {
    if (branching) return
    if (action !== 'fork') return rewind?.(message, action)
    branching = true
    try {
      const child = await call<Thread>('session','branchAt',{threadId:id,messageId:message.id,edit:false})
      if (!disposed) openBranch?.(child)
      else refresh()
    } catch (e) { notify(reason(e)) }
    finally { branching = false }
  }
  $effect(() => {
    const request = requestFocus
    if (!request || focusedRequest===request || loading || !mounted) return
    untrack(() => {
      const block = Array.from(column.querySelectorAll<HTMLElement>('[data-request]')).find(el=>el.dataset.request===request.id)
      if (!block) return
      focusedRequest = request
      following = false
      block.scrollIntoView({block:'center'})
      block.querySelector<HTMLElement>('input, button:not(:disabled)')?.focus({preventScroll:true})
    })
  })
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
    if (following) {
      // Leave the compositor alone when an output delta didn't add a line.
      const height = viewport.scrollHeight
      if (height - viewport.clientHeight - viewport.scrollTop > 1) viewport.scrollTop = height
    }
    else if (target) {
      let node = viewport.querySelector<HTMLElement>(`[data-seq="${target.seq}"]`)
      node = node?.closest('details.commands:not([open])') ?? node
      if (!node) node = Array.from(column.querySelectorAll<HTMLElement>('[data-fold-end]'))
        .find(el => Number(el.dataset.seq) <= target.seq && Number(el.dataset.foldEnd) >= target.seq) ?? null
      if (node) viewport.scrollTop += node.getBoundingClientRect().top - viewport.getBoundingClientRect().top - target.offset
    }
    previousTop = viewport.scrollTop
  }

  function scrolled() {
    if (loading) return
    const bottom = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight
    const delta = viewport.scrollTop - previousTop
    previousTop = viewport.scrollTop
    following = !newer && bottom < 12
    clearTimeout(remember)
    if (following) positions.delete(id)
    else remember = window.setTimeout(() => {
      const saved = anchor()
      if (saved) positions.set(id, saved)
    }, 100)
    if (failure || !viewport.clientHeight) return
    const margin = Math.min(720,viewport.clientHeight)
    if (earlier && delta<0 && viewport.scrollTop<=margin) void load('older')
    else if (earlier && delta<0 && viewport.scrollTop<=3*margin) warmOlder()
    else if (newer && delta>0 && bottom<=margin) void load('newer')
  }

  let filledTo: number | undefined
  function fillViewport() {
    if (!mounted || disposed || loading || failure || !earlier || !viewport.clientHeight || !following) return
    const first = messages[0]?.seq
    if (first>1 && first!==filledTo && viewport.scrollHeight<=viewport.clientHeight) {
      filledTo = first
      void load('fill')
    }
  }

  // A single collapsed turn can fill the bounded message window without
  // producing a scrollbar. Allow deliberate paging past that window.
  function pageShortView(direction: number) {
    if (loading || failure || !(direction<0 ? earlier : newer) || !viewport.clientHeight || viewport.scrollHeight>viewport.clientHeight) return
    if (direction<0 && earlier) void load('older')
    else if (direction>0 && newer) void load('newer')
  }
  type Load = 'latest' | 'anchor' | 'older' | 'newer' | 'fill'
  function history(params: Record<string, number>, timeline = false) {
    return call<Page>('session', 'history', { threadId: id, limit: pageSize, compactTools:true, timeline, ...params })
  }

  // One page of lookahead per mounted conversation. A failed speculative
  // read never shows an error until an explicit retry also fails.
  let warm: { before: number; page: Promise<Page | undefined> } | undefined
  function warmOlder() {
    const before = messages[0]?.seq
    if (!earlier || !before || warm?.before === before || loading || disposed || failure) return
    warm = { before, page: history({before},true).catch(()=>undefined) }
  }
  async function olderPage(before:number) {
    const cached = warm?.before === before ? warm.page : undefined
    warm = undefined
    return (cached && await cached) || history({before},true)
  }

  async function load(mode: Load, target?: Anchor) {
    const token = ++generation
    loading = true
    paging = mode
    failure = ''
    const before = messages[0]?.seq
    const end = messages.at(-1)?.seq ?? 0
    const backward = mode === 'older' || mode === 'fill'
    if (!backward) warm = undefined
    try {
      const [page, latest] = await Promise.all([
        backward ? olderPage(before) : history(mode === 'newer' ? { before: end + pageSize + 1 } :
          target ? { around: target.seq } :
          // Refresh the mounted tail in one pass. Reloading only 50 items
          // would briefly discard the history used to fill a collapsed view.
          { limit: Math.max(pageSize, messages.filter(m=>m.role!=='tool' || m.runStatus!=='completed').length) }, mode === 'latest'),
        target ? history({ limit: 1 }) : undefined
      ])
      if (disposed || generation !== token) return
      const prev = target ?? anchor()
      if (mode === 'latest') following = true
      if (target || mode === 'older') following = false
      const extending = mode === 'older' || mode === 'newer' || mode === 'fill'
      const pivot = mode === 'older' ? before - 1 : mode === 'newer' ? end + 1 : target?.seq ?? 'last'
      const next = merge(id, extending ? messages : [], page.messages, pivot)
      lastSeq = Math.max(lastSeq, latest?.messages.at(-1)?.seq ?? 0, next.at(-1)?.seq ?? 0)
      earlier = mode === 'newer' ? earlier || next[0]?.seq > before :
        (mode !== 'older' || next[0]?.seq < before) && (page.hasMore || next[0]?.seq > 1)
      if (mode !== 'fill') filledTo = undefined
      // Don't let automatic backfill trim a final answer or a streamed item.
      if (mode === 'fill' && (next[0]?.seq >= before || next.at(-1)?.seq !== end)) return
      messages = next
      await tick()
      if (disposed || generation !== token) return
      place(prev)
      if (target && !messages.some(m => m.seq === target.seq)) notify('This message is no longer available.')
    } catch (err) {
      if (!disposed && generation === token) { failure = reason(err); failedPage = mode }
    } finally {
      if (!disposed && generation === token) {
        loading = false
        paging = undefined
        if (incoming.size) flush()
        fillViewport()
        if (viewport.clientHeight && viewport.scrollHeight>viewport.clientHeight && mode !== 'anchor') warmOlder()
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
    // ResizeObserver follows only actual layout changes. Text and tool
    // fragments arriving inside a closed row need no synchronous layout.
  }

  function receive(event: SessionEvent & { message?: Message }) {
    const item = event.message
    if (disposed || event.kind !== 'message' || item?.threadId !== id || event.seq <= lastEvent) return
    lastEvent = event.seq
    if (warm && item.seq < warm.before) warm = undefined
    incoming.set(item.id, item)
    if (!animation) animation = requestAnimationFrame(flush)
  }

  function reload() {
    const position = anchor()
    void load(position ? 'anchor' : 'latest', position)
  }
  function retry() {
    if (failedPage === 'older' || failedPage === 'newer' || failedPage === 'fill') void load(failedPage)
    else reload()
  }
  $effect(() => {
    if (!outgoing || !mounted) return
    untrack(() => {
      following = true
      highlighted = undefined
      positions.delete(id)
      if (newer || paging==='older' || paging==='anchor') void load('latest')
      else void tick().then(()=>place())
    })
  })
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
    const pageKey = (event:KeyboardEvent) => {
      if (event.target !== viewport || event.defaultPrevented) return
      if (event.key === 'PageUp') pageShortView(-1)
      if (event.key === 'PageDown') pageShortView(1)
    }
    viewport.addEventListener('keydown', pageKey)
    const resize = new ResizeObserver(() => {
      if (!loading && following) place()
      fillViewport()
    })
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
      warm = undefined
      cancelAnimationFrame(animation)
      resize.disconnect()
      viewport.removeEventListener('keydown', pageKey)
      unsubscribe?.()
    }
  })

  let filePath = $state('')
  let fileLine = $state<number>()
  let fileAnchor = $state<HTMLElement>()
  function file(href: string, anchor: HTMLElement) {
    if (filePath && anchor===fileAnchor) { filePath=''; return }
    fileAnchor = anchor
    fileLine = workspaceLine(href)
    filePath = workspacePath(thread.cwd, href) ?? ''
    if (!filePath) notify('This link is invalid or outside the task folder. ' + href)
  }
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
  <div class={['viewport',{following}]} role="region" aria-label="Conversation" aria-busy={loading} tabindex="0" bind:this={viewport} onscroll={scrolled}
    onwheel={e=>{if (!e.ctrlKey && e.target instanceof Element && !e.target.closest('pre,textarea,[role="dialog"]')) pageShortView(e.deltaY)}}>
    <div class="column" bind:this={column}>
      {#if failure && failedPage==='older'}{@render loadError()}{/if}
      {#snippet working()}
        <div class="duration" role="status">Working{start == null ? '…' : ' for ' + elapsed(now - start)}</div>
      {/snippet}
      {#snippet stepItem(message: Message)}
        <Item {message} {file} {copy} {preview} pause={() => following = false} highlighted={highlighted === message.seq}/>
      {/snippet}
      {#snippet toolGroup(key: string, calls: Message[], live: boolean)}
        {const latest = $derived(calls[calls.length - 1])}
        {const summarize = $derived(calls.length > 1 && !calls.some(toolRunning))}
        {const Icon = $derived(summarize ? Hammer : toolIcon(latest))}
        {const at = $derived(calls[0].toolAt)}
        <details class="commands tools" data-seq={expanded[key] ? undefined : calls[0].seq}
          data-fold-end={latest.seq} bind:open={expanded[key]}>
          <summary class="z-flex" title={workTitle(calls)} onclick={() => { if (!live) following = false }}>
            <Icon size={17}/>
            <span class={['z-clip', {shimmer:toolRunning(latest)}]}>{summarize ? toolSummary(calls) : toolHeadline(latest)}</span>
            {#if !expanded[key] && calls.some(toolFailed)}<AlertTriangle size={13} aria-label="Includes failed or incomplete steps"/>{/if}
            {#if !summarize}<ChevronRight size={14} class="arrow"/>{/if}
            {#if at != null}<time>{clock.format(at)}</time>{/if}
          </summary>
          {#if expanded[key]}
            <div class="steps">
              {#each calls as message (message.id)}
                {@render stepItem(message)}
              {/each}
            </div>
          {/if}
        </details>
      {/snippet}
      {#each groups as group,i (group.key)}
        {const first = $derived(group.first)}
        {#if group === liveRow}{@render working()}{/if}
        {#if group.work && group.liveTools}
          {@render toolGroup(group.key, group.work, true)}
        {:else if group.work}
          <details class="commands" data-seq={expanded[group.key] ? undefined : first.seq}
            data-fold-end={group.work.at(-1)?.seq} bind:open={expanded[group.key]}>
            <summary class="duration z-flex" title={workTitle(group.work)} onclick={()=>following=false}>
              <span>{first.runStarted != null && first.runEnded != null
                ? 'Worked for ' + elapsed(first.runEnded - first.runStarted) : 'Work details'}</span>
              <ChevronRight size={14} class="arrow"/>
              {#if group.work.some(toolFailed)}<AlertTriangle size={13} aria-label="Includes failed or incomplete steps"/>{/if}
              {#if first.runStarted != null}<time>{clock.format(first.runStarted)}</time>{/if}
            </summary>
            {#if expanded[group.key]}
              {#each groupSteps(group.work) as step (step.key)}
                {#if step.calls}
                  {@render toolGroup(step.key, step.calls, false)}
                {:else}
                  {@render stepItem(step.first)}
                {/if}
              {/each}
            {/if}
          </details>
        {:else}
          <Item branchAt={openBranch ? branchAt : undefined} message={first} final={group.final} {file} {copy} {preview} pause={() => following = false} highlighted={highlighted === first.seq}/>
        {/if}
        {#if first.runId && (i+1 < groups.length ? groups[i+1].first.runId !== first.runId : !newer)}
          {const summary = $derived(summaries.find(s=>s.runId === first.runId))}
          {#if summary?.expired}
            <p class="z-mute expired">Checkpoint expired · Last eight kept per task and folder</p>
          {:else if summary && !(thread.checkpointPending && summary.runId===thread.runId) && (summary.count || summary.limited || (!summary.complete && (summary.runId!==thread.runId || !['starting','running','stopping','waiting'].includes(thread.status))))}
            <button class="review z-flex" onclick={()=>reviewTurn?.(summary.id)}>
              <CodeXml size={15}/>
              <span class="z-fill">{summary.complete ? summary.count+' '+(summary.count===1?'file':'files')+' changed during turn' : 'Compare starting files with current files'}{summary.limited?' · Limited coverage':''}</span>
              Review<ChevronRight size={14}/>
            </button>
          {/if}
        {/if}
      {/each}
      {#if failure && failedPage!=='older'}{@render loadError()}{/if}
      {#if provisional}
        <Item message={provisional} {file} {copy} {preview} pause={()=>following=false} highlighted={false}/>
      {/if}
      {#if thread.checkpointError}
        <div class="notice" role="alert">
          <strong>Checkpoint unavailable</strong>
          <div>{thread.checkpointError}</div>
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
      {:else if active && !liveRow}
        {@render working()}
      {:else if thread.status === 'starting' || thread.status === 'stopping'}
        <div class="progress z-mute" role="status">{labels[thread.status]}…</div>
      {/if}
      {#each pending as request (request.requestId)}
        <div class="pending" data-request={request.requestId}><Approval {request} {thread} {refresh}/></div>
      {/each}
    </div>
  </div>
  {#if showLoading && (paging==='older' || paging==='newer')}
    <span class={['page','z-mute',{below:paging==='newer'}]} role="status">{paging==='older'?'Loading earlier messages…':'Loading newer messages…'}</span>
  {:else if showLoading && !messages.length && !outgoing}
    <span class="page z-mute" role="status">Loading conversation…</span>
  {:else if (!following || newer) && !loading}
    <button class="latest z-btn" onclick={latest}>
      <ArrowDown size={14}/>{pending.length ? 'Review requests' : 'Jump to latest'}
    </button>
  {/if}
</div>

{#snippet loadError()}
  <div class="notice" role="alert">
    <strong>Couldn’t load history</strong>
    <div>{failure}</div>
    <button class="z-btn" onclick={retry}><RefreshCcw size={14}/>Retry</button>
  </div>
{/snippet}

{#if filePath && fileAnchor}
  <FileMenu cwd={thread.cwd} path={filePath} line={fileLine} anchor={fileAnchor} {notify}
    preview={reviewFile ? ()=>reviewFile?.(filePath,fileLine) : undefined} close={()=>filePath=''}/>
{/if}

<style>
  .expired {font-size:12px; padding:4px 0}
  .duration {margin-top:20px; padding:8px 0 10px; color:var(--muted); border-bottom:1px solid var(--line); line-height:1.4}
  .commands > summary {list-style:none; color:var(--muted); line-height:1.4; min-height:1.95em; gap:6px; cursor:pointer}
  .commands > summary:hover,.commands > summary:focus-visible {color:var(--text)}
  .commands > summary :global(svg) {flex:none}
  .commands[open] > summary :global(.arrow) {transform:rotate(90deg)}
  .tools > summary {gap:10px; padding-left:2px}
  .tools > summary :global(.arrow) {opacity:0}
  .tools > summary:is(:hover,:focus-visible) :global(.arrow) {opacity:1}
  .tools .steps {padding-inline:18px 8px}
  .commands > summary time {margin-left:auto; flex:none; font-size:12px; color:var(--muted); white-space:nowrap}
  .commands > summary:not(:hover,:focus-visible) time {display:none}
  @media (prefers-reduced-motion:no-preference) and (forced-colors:none) {
    .shimmer {background:linear-gradient(105deg,var(--muted) 36%,var(--text) 50%,var(--muted) 64%);
      background-clip:text; color:transparent; background-size:300% 100%; animation:shine 2.4s linear infinite}
  }
  @keyframes shine {from {background-position:100% 0} to {background-position:0 0}}
  .review {width:100%; text-align:left; font-size:13px; font-weight:500; margin:10px 0; padding:12px; border:1px solid var(--line); border-radius:11px}
  .review:hover {background:var(--hover)}
  .timeline { position:relative; min-width:0; flex:1; min-height:0; width:100%; }
  .viewport { height:100%; overflow-x:hidden; overflow-y:auto; overscroll-behavior:none; scrollbar-gutter:stable both-edges; padding:0 var(--gutter); outline-offset:-3px; }
  .viewport.following { overflow-anchor:none }
  .column { max-width:var(--column); margin:0 auto; padding:12px 0 32px; font-size:var(--reading); line-height:1.65; line-height:round(nearest,1.65em,1px); overflow-wrap:anywhere; }
  .page {position:absolute;top:8px;left:50%;transform:translateX(-50%);padding:4px 10px;border-radius:8px;background:var(--raised);pointer-events:none}
  .page.below {top:auto;bottom:8px}
  .latest { position:absolute; left:50%; transform:translateX(-50%); bottom:12px; box-shadow:0 3px 14px #0001; border-radius:18px; white-space:nowrap; padding:6px 13px; }
  .latest:enabled:hover { background:var(--panel); color:var(--accent) }
  .notice { background:color-mix(in srgb,var(--danger) 5%,var(--bg)); padding:14px 16px; border-radius:12px; font-size:14px; line-height:1.52; overflow-wrap:anywhere; margin:14px 0; }
  .notice strong { color:var(--danger) }
  .notice > :global(* + *) { margin-top:6px }
  .pending,.progress { margin-top:16px }
  .progress { font-size:13px }
</style>
