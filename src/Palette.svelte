<script lang="ts">
  import { tick } from 'svelte'
  import { Search, CornerDownLeft, Folder, ArrowRight, MessageSquare } from 'lucide-svelte'
  import Modal from './Modal.svelte'
  import { call } from './bridge'
  import { reason, type Hit, type Snapshot } from './session'
  let {
    data,
    commands,
    close,
    choose,
    open,
  }: {
    data: Snapshot
    commands: { name: string; key?: string; run: () => void }[]
    close: () => void
    choose: (id: string) => void
    open: (id: string, seq?: number) => void
  } = $props()
  let input = $state(''),
    resolved = $state(''),
    hits = $state<Hit[]>([]),
    error = $state(''),
    selected = $state(0)
  let list: HTMLDivElement
  const query = $derived(input.trim())
  const entries = $derived([
    ...hits.map((h) => ({
      title: h.title,
      description: h.text || data.projects.find((p) => p.id === h.projectId)?.[h.threadId ? 'name' : 'cwd'],
      key: h.archived ? 'Archived' : '',
      icon: h.threadId ? MessageSquare : Folder,
      run: () => (h.threadId ? open(h.threadId, h.seq) : choose(h.projectId)),
    })),
    ...commands
      .filter((c) => c.name.toLowerCase().includes(query.toLowerCase()))
      .map((c) => ({
        title: c.name,
        description: '',
        key: c.key,
        icon: ArrowRight,
        run: c.run,
      })),
  ])
  $effect(() => {
    let stale = false
    const q = query
    selected = 0
    hits = []
    error = ''
    if (!q) {
      resolved = ''
      return
    }
    call<Hit[]>('session', 'search', { query: q })
      .then((result) => {
        if (!stale) {
          hits = result
          resolved = q
        }
      })
      .catch((err) => {
        if (!stale) {
          error = reason(err)
          resolved = q
        }
      })
    return () => {
      stale = true
    }
  })
  function pick(i: number) {
    const item = entries[i]
    if (!item || query !== resolved) return
    close()
    void tick().then(() => item.run())
  }
  function keydown(e: KeyboardEvent) {
    if (e.isComposing) return
    if (e.key === 'Enter') {
      e.preventDefault()
      pick(selected)
    }
    if (entries.length && ['ArrowUp', 'ArrowDown'].includes(e.key)) {
      e.preventDefault()
      selected = (selected + (e.key === 'ArrowUp' ? -1 : 1) + entries.length) % entries.length
      list.querySelectorAll('button')[selected]?.scrollIntoView({ block: 'nearest' })
    }
  }
</script>
<Modal title="Search and commands" {close} width={610} plain>
  <label class="z-flex">
    <Search size={19}/>
    <input data-testid="search-input" data-focus aria-label="Search projects, messages and commands" bind:value={input} onkeydown={keydown} placeholder="Search projects, messages and commands…" />
    <kbd>Esc</kbd>
  </label>
  <div bind:this={list} class="list" data-testid="search-results" data-query={resolved}>
    {#if error}<p class="z-danger">{error}</p>{/if}
    {#if !entries.length && query===resolved && !error}<p>No results for “{query}”</p>{/if}
    {#each entries as item,i}
      <button class={['z-row',{active:selected===i}]}  onclick={()=>pick(i)}>
        <item.icon size={16}/>
        <span class="z-fill z-clip">{item.title}
          {#if item.description}<small class="z-clip">{item.description}</small>{/if}
        </span>
        {#if item.key}<kbd>{item.key}</kbd>{/if}
        {#if selected===i}<CornerDownLeft size={14}/>{/if}
      </button>
    {/each}
  </div>
</Modal>
<style>
  label { color:var(--muted); border-bottom:1px solid var(--line); gap:12px; padding:16px 20px }
  input { border:0; background:transparent; outline:0; color:var(--text); flex:1; font-size:16px; min-width:0 }
  .list { padding:8px; max-height:min(60vh,440px); overflow:auto; }
  button { min-height:39px; gap:13px; font-size:14px }
  button.active { background:var(--accent-soft); color:var(--accent) }
  small { display:block; color:var(--muted); font-size:12px; }
  p { text-align:center; overflow-wrap:anywhere; }
</style>
