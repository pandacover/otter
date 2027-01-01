<script lang="ts">
  import { ChevronDown, TrendingUp } from 'lucide-svelte'

  let { usage, limits }: { usage?: unknown; limits?: unknown } = $props()
  type Tokens = { totalTokens?: number; inputTokens?: number; cachedInputTokens?: number; outputTokens?: number }
  type Report = Tokens & { total?: Tokens; last?: Tokens; modelContextWindow?: number }
  type Limit = { usedPercent?: number; resetsAt?: number; windowDurationMins?: number }
  type Quota = { primary?: Limit; secondary?: Limit; rateLimits?: Quota }

  const format = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1, useGrouping: false })
  function compact(value: number) {
    if (value < 1000) return format.format(Math.round(value))
    if (value < 10000) return format.format(Math.round(value / 100) / 10) + 'k'
    if (value < 999500) return format.format(Math.round(value / 1000)) + 'k'
    return format.format(Math.round(value / 100000) / 10) + 'm'
  }
  function breakdown(tokens?: Tokens) {
    const { inputTokens: input, cachedInputTokens: cached, outputTokens: output } = tokens ?? {}
    return [
      input == null ? null : 'Input: ' + input.toLocaleString() + (cached ? ', ' + cached.toLocaleString() + ' cached' : ''),
      output == null ? null : 'Output: ' + output.toLocaleString()
    ].filter(Boolean)
  }
  const report = $derived(usage as Report | undefined)
  const count = $derived(report?.last?.totalTokens)
  const max = $derived(report?.modelContextWindow)
  const clamp = (value: number) => Math.max(0, Math.min(100, value))
  const used = $derived(count != null && max && max > 0 ? Math.round(clamp(100 * count / max)) : null)
  const context = $derived([
    'Context: ' + (used == null ? (count?.toLocaleString() ?? '0') + ' tokens used' : used + '% used'),
    max ? count?.toLocaleString() + ' of ' + max.toLocaleString() + ' tokens' : null,
    ...breakdown(report?.last)
  ].filter(Boolean).join('\n'))
  const total = $derived(report?.total ?? report)
  const cumulative = $derived([total?.totalTokens?.toLocaleString() + ' tokens', ...breakdown(total)].join('\n'))

  const quota = $derived((limits as Quota)?.rateLimits ?? (limits as Quota | undefined))
  let now = $state(Date.now())
  $effect(() => {
    if (!quota?.primary?.resetsAt && !quota?.secondary?.resetsAt) return
    now = Date.now()
    const timer = setInterval(() => now = Date.now(), 60000)
    return () => clearInterval(timer)
  })
  function duration(ms: number) {
    const minutes = Math.ceil(ms / 60000)
    if (minutes < 60) return minutes + 'm'
    const hours = Math.floor(minutes / 60)
    if (hours < 24) return hours + 'h' + (minutes % 60 ? ' ' + minutes % 60 + 'm' : '')
    return Math.floor(hours / 24) + 'd' + (hours % 24 ? ' ' + hours % 24 + 'h' : '')
  }
  function reading(limit: Limit | undefined, index: number) {
    if (limit?.usedPercent == null || !Number.isFinite(limit.usedPercent)) return []
    const minutes = limit.windowDurationMins
    const weekly = minutes === 10080
    const label = weekly ? 'Weekly' : minutes === 1440 ? 'Daily' : minutes ? duration(minutes * 60000) : index ? 'Secondary' : 'Primary'
    const left = Math.round(100 - clamp(limit.usedPercent))
    const reset = limit.resetsAt ? limit.resetsAt * 1000 : null
    const remaining = reset && minutes && minutes > 0 ? clamp((reset - now) / (minutes * 600)) : null
    const tick = remaining == null ? null : Math.round(remaining)
    const gap = remaining == null ? 0 : limit.usedPercent + remaining - 100
    const ahead = gap > 5 && left > 0 && tick !== null && left < tick && tick < 100
    const pace = gap > 5 ? 'Ahead of pace' : gap < -5 ? 'Under pace' : 'On pace'
    const details = [
      label + ': ' + left + '% left',
      tick == null ? null : pace + ' · ' + tick + '% of the window left',
      reset && reset > now ? 'Resets in ' + duration(reset - now) + ' · ' + new Date(reset).toLocaleString() : null,
    ].filter(Boolean).join('\n')
    return [{ label, weekly, left, tick, ahead, details }]
  }
  const windows = $derived([quota?.primary, quota?.secondary].flatMap(reading))
  const weekly = $derived(windows.find(w => w.weekly))
  let expanded = $state<boolean>()
  const open = $derived(expanded ?? !weekly)
</script>

{#if count != null || total?.totalTokens != null || windows.length}
  <div class="usage">
    {#if count != null}
      <div class={['meter',{danger:used != null && used >= 90,warning:used != null && used >= 80}]} role="img" aria-label={context} title={context}>
        <span>Context</span>
        <span class={['track',{hidden:used==null}]}>
          {#if used}<span style:width={'max(' + used + '%, 6px)'}></span>{/if}
        </span>
        <b>{compact(count)}{max && max > 0 ? ' / ' + compact(max) : ''}</b>
      </div>
    {/if}
    {#if total?.totalTokens != null}
      <div class="meter" role="img" aria-label={'Thread tokens: ' + cumulative} title={cumulative}>
        <span>Thread tokens</span><span></span><b>{compact(total.totalTokens)}</b>
      </div>
    {/if}
    {#if windows.length}
      <button class="provider" aria-expanded={open} onclick={() => expanded = !open}>
        Codex
        {#if weekly && !open}<span>Weekly</span>{/if}
        <span class="z-fill"></span>
        {#if !open}
          {#each weekly ? [weekly] : windows as w}
            <b class={{danger:w.left<=10,warning:w.left<=20||w.ahead}} title={w.details}>{w.left}%</b>
          {/each}
          <span class="sr-only">Left</span>
        {/if}
        <ChevronDown size={14}/>
      </button>
      {#if open}
        <div class="limits">
          {#each windows as w}
            <div class={['limit',{danger:w.left <= 10,warning:w.left <= 20 || w.ahead}]} role="img" title={w.details} aria-label={w.details}>
              <span class="fill" style:width={w.left + '%'}></span>
              {#if w.tick != null}
                <span class="tick" style:left={'clamp(3px, ' + w.tick + '%, 100% - 4px)'}></span>
              {/if}
              {w.label}
              <b>{#if w.ahead}<TrendingUp size={12}/>{/if}{w.left}%</b>
            </div>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .usage {display:grid; grid-template-columns:auto minmax(3rem,1fr) auto; gap:4px 12px; font-size:12px; line-height:16px; color:var(--text)}
  .usage > * {grid-column:1/-1}
  .meter,.provider,.limit {align-items:center; border-radius:8px; padding:0 10px}
  .meter {display:grid; grid-template-columns:subgrid; min-height:24px; color:var(--muted)}
  .meter:hover,.provider:hover,.limit:hover {background:var(--hover)}
  .track {height:3px; border-radius:8px; background:color-mix(in srgb,var(--muted) 26%,transparent)}
  .track span {display:block; height:100%; border-radius:inherit; background:var(--tone,var(--muted))}
  .hidden {visibility:hidden}
  .provider,.limits,.limit,b {display:flex}
  .provider {min-height:28px; gap:6px; font-weight:500}
  .provider span {font-weight:400; color:var(--muted)}
  .provider[aria-expanded=false] :global(svg) {transform:rotate(-90deg)}
  .sr-only {position:absolute; width:1px; height:1px; overflow:hidden; clip-path:inset(50%)}
  .limits {flex-wrap:wrap; gap:6px; padding:0 10px 6px}
  .limit {position:relative; isolation:isolate; flex:1 1 45%; min-width:min(112px,100%); min-height:32px; padding:4px 8px; border-radius:6px; justify-content:space-between; background:color-mix(in srgb,var(--text) 5%,transparent)}
  .fill,.tick {position:absolute; z-index:-1; inset:0 auto 0 0}
  .fill {border-radius:inherit; background:var(--tone,var(--text)); opacity:.12}
  .tick {width:1px; border-block:5px solid var(--text); opacity:.5}
  b {align-items:center; gap:2px; justify-content:end; color:var(--tone,color-mix(in srgb,var(--text) 80%,transparent)); font-weight:500; font-variant-numeric:tabular-nums; white-space:nowrap}
  .warning {--tone:var(--warning,#c78824)}
  .danger {--tone:var(--danger)}
</style>
