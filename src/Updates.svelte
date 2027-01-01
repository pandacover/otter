<script lang="ts">
  import { onMount } from 'svelte'
  import { Check, Copy } from 'lucide-svelte'
  import { call, on } from './bridge'

  type Release = { current: string; available: string | null; notes: string }
  let { notify }: { notify: (text: string) => void } = $props()
  let current = $state('')
  let checked = $state<Release | null>(null)
  let busy = $state<'checking' | 'installing' | null>(null)
  let progress = $state(0)
  let error = $state('')
  let visible = false
  let copied = $state(false)
  let resetCopy: ReturnType<typeof setTimeout>

  async function copyVersion() {
    try {
      await navigator.clipboard.writeText(current)
      copied = true
      clearTimeout(resetCopy)
      resetCopy = setTimeout(() => copied = false, 2000)
    } catch {
      notify('Could not copy version')
    }
  }

  onMount(() => {
    visible = true
    void call<string>('updates', 'version').then(v => current = v).catch(() => {})
    const dispose = on<number>('updates', value => progress = value).catch(() => undefined)
    return () => {
      visible = false
      clearTimeout(resetCopy)
      void dispose.then(fn => fn?.())
    }
  })

  async function check() {
    if (busy) return
    busy = 'checking'
    error = ''
    checked = null
    try {
      checked = await call<Release>('updates', 'check')
      current = checked.current
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause)
    } finally {
      busy = null
    }
  }

  async function install() {
    if (busy || !checked?.available) return
    if (!window.confirm(`Install ${checked.available} and restart?`)) return
    busy = 'installing'
    progress = 0
    error = ''
    try {
      await call('updates', 'install', { version: checked.available })
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause)
      if (!visible) notify(error)
      busy = null
    }
  }
</script>

<div class="version">
  <div>
    <h3>Version
      {#if current}
        <button class="copy" title={copied ? 'Copied' : 'Copy version'}
          aria-label={copied ? 'Copied' : 'Copy version ' + current} onclick={copyVersion}>
          {current}
          {#if copied}<Check size={12}/>{:else}<Copy size={12}/>{/if}
        </button>
      {/if}
    </h3>
    <p role="status">{checked?.available ? 'Update available.' : 'Current version of the application.'}</p>
    {#if busy === 'installing'}
      <progress aria-label="Download progress" value={progress || undefined} max="100"></progress>
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
  </div>
  <button type="button" class="z-btn" disabled={!!busy} title={checked?.available || undefined}
    onclick={() => checked?.available ? install() : check()}>
    {#if busy === 'checking'}Checking…
    {:else if busy === 'installing'}{progress >= 100 ? 'Installing…' : 'Downloading…'}
    {:else if checked?.available}Install
    {:else if checked}Up to Date
    {:else}Check for Updates{/if}
  </button>
</div>

<style>
  .version {display:flex; flex-wrap:wrap; gap:12px 32px; align-items:center; justify-content:space-between; padding:12px 16px}
  h3 {display:flex; align-items:baseline; gap:8px; font-size:14px; font-weight:500; line-height:20px; margin:0}
  .copy {display:inline-flex; align-items:center; gap:8px; color:var(--muted); font:500 11px ui-monospace,monospace}
  .copy:hover {color:var(--text)}
  p {margin:4px 0 0; color:var(--muted); font-size:12px; line-height:18px; overflow-wrap:anywhere}
  p[role=alert] {color:var(--danger)}
  progress {display:block; width:100%; height:5px; margin-top:6px; accent-color:var(--accent)}
</style>
