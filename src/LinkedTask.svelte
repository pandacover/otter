<script lang="ts">
  import { permissionLabel } from './permissions'
  import { ChevronsUpDown, GitCompare, ArrowUpRight } from 'lucide-svelte'
  import { call } from './bridge'
  import { labels, reason, type Message, type Thread } from './session'
  let {
    child,
    waiting,
    open,
    inspect,
  }: {
    child: Thread
    waiting: boolean
    open: (id: string) => void
    inspect: (id: string) => void
  } = $props()
  const usage = $derived(child.usage as { total?: { totalTokens?: number } } | null)
  let expanded = $state(false)
  let failure = $state('')
  let loading = $state(false)
  let report = $state.raw<Message[]>([])
  const answer = $derived([...report].reverse().find((m) => m.role === 'assistant'))
  const commands = $derived(report.filter((m) => m.role === 'tool' && m.command))
  $effect(() => {
    if (!expanded) return
    const id = child.id
    const run = child.runId
    const status = child.status
    let stale = false
    loading = true
    failure = ''
    report = []
    void call<{ messages: Message[] }>('session', 'history', { threadId: id, limit: 12 })
      .then((page) => {
        if (!stale && child.status === status)
          report = page.messages.filter((m) => m.threadId === id && (!run || m.runId === run))
      })
      .catch((e) => {
        if (!stale) failure = reason(e)
      })
      .finally(() => {
        if (!stale) loading = false
      })
    return () => {
      stale = true
    }
  })
</script>
<section>
  <button class="z-row" aria-expanded={expanded} onclick={()=>expanded=!expanded}>
    <span class="z-fill">
      <strong>{child.title}</strong>
      <small>{permissionLabel(child)} · {waiting?'Needs input':labels[child.status]||'Ready'}</small>
      <small>{child.model||'Default model'} · {child.cwd}</small>
    </span>
    <ChevronsUpDown size={15}/>
  </button>
  {#if expanded}
    <div class="result">
      <small>Tokens used · {usage?.total?.totalTokens?.toLocaleString()??'Unavailable'}</small>
      {#if child.error}<p class="z-danger">{child.error}</p>{/if}
      {#if loading}<p>Reading recent activity…</p>{:else if failure}<p role="alert">{failure}</p>
      {:else}
        {#if answer}<p>{answer.text.slice(0,420)}{answer.text.length>420?'…':''}</p>{/if}
        {#each commands as m (m.id)}
          <div class="z-flex"><code class="z-clip z-fill" title={m.command??''}>{m.command}</code>
            <span class={{'z-danger':!!m.exitCode}}>{m.exitCode==null?'Exit unavailable':'Exit '+m.exitCode}</span>
          </div>
        {/each}
        <small>{commands.length?'Showing recent command results.':'No command evidence in the latest 12 messages.'}</small>
      {/if}
      <footer class="z-flex">
        <button class="z-btn" onclick={()=>open(child.id)}>Open task <ArrowUpRight size={14}/></button>
        <button class="z-btn" onclick={()=>inspect(child.id)}><GitCompare size={14}/>Changes</button>
      </footer>
    </div>
  {/if}
</section>
<style>
  section { border:1px solid var(--line); border-radius:9px; margin-bottom:7px }
  strong { font-weight:600 }
  small { display:block; font-size:12px; color:var(--muted); margin-top:3px }
  .result { border-top:1px solid var(--line); padding:9px }
  p { white-space:pre-wrap; line-height:1.55 }
  code { font:12px var(--display) }
  footer { margin-top:10px }
</style>
