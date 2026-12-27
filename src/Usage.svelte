<script lang="ts">
  let { usage, limits }: { usage?: unknown; limits?: unknown } = $props()
  type Report = {
    total?: { totalTokens?: number; inputTokens?:number; cachedInputTokens?:number; outputTokens?:number }
    last?: { totalTokens?: number }
    modelContextWindow?: number
    totalTokens?: number
  }
  type Window = { usedPercent?: number; resetsAt?: number; windowDurationMins?: number }
  type Quota = { primary?: Window; secondary?: Window; rateLimits?: Quota }
  const tokens = $derived(usage as Report | undefined)
  const count = $derived(tokens?.total?.totalTokens ?? tokens?.totalTokens)
  const total = $derived(tokens?.total)
  const quota = $derived((limits as Quota)?.rateLimits || (limits as Quota))
</script>
<p>Thread tokens <b>{count?.toLocaleString()??'Unavailable'}</b></p>
{#if total?.inputTokens!=null && total.cachedInputTokens!=null}
  <p>Uncached input <b>{Math.max(0,total.inputTokens-total.cachedInputTokens).toLocaleString()}</b></p>
  <p>Cached input <b>{total.cachedInputTokens.toLocaleString()}</b></p>
{/if}
{#if total?.outputTokens!=null}<p>Output <b>{total.outputTokens.toLocaleString()}</b></p>{/if}
{#if tokens?.last?.totalTokens!=null}
  <p>Latest request <b>{tokens.last.totalTokens.toLocaleString()}{tokens.modelContextWindow?' / '+tokens.modelContextWindow.toLocaleString():''}</b></p>
{/if}
{#each [quota?.primary,quota?.secondary] as w,i}
  {#if w?.usedPercent!=null}
    <p>{w.windowDurationMins ? w.windowDurationMins/60+'h window':i?'Secondary limit':'Primary limit'} <b>{w.usedPercent}% used</b></p>
    <progress max="100" value={w.usedPercent}></progress>
    {#if w.resetsAt}<div class="z-mute">Resets {new Date(w.resetsAt*1000).toLocaleString()}</div>{/if}
  {/if}
{/each}
{#if quota?.primary?.usedPercent==null && quota?.secondary?.usedPercent==null}<p>Rate limits <b>Unavailable</b></p>{/if}
<style>
  p {display:flex; justify-content:space-between; margin:9px 0 5px; font-size:13px; gap:12px}
  b {font-weight:500; font-variant-numeric:tabular-nums}
  progress {display:block; width:100%; height:6px; accent-color:var(--accent); margin:3px 0 6px}
</style>
