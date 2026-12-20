<script lang="ts">
  import { onMount } from 'svelte'
  import { call, on } from './bridge'

  type Release = { current: string; available: string | null; notes: string }
  let { notify }: { notify: (text: string) => void } = $props()
  let current = $state('')
  let checked = $state<Release | null>(null)
  let busy = $state<'checking' | 'installing' | null>(null)
  let progress = $state(0)
  let error = $state('')
  let visible = false

  onMount(() => {
    visible = true
    void call<string>('updates', 'version').then(v => current = v).catch(() => {})
    const dispose = on<number>('updates', value => progress = value).catch(() => undefined)
    return () => {
      visible = false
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

<section aria-label="Software updates">
  <div class="row">
    <div>
      <strong>Software updates</strong>
      <div class="z-mute" role="status">
        {#if checked && !checked.available}
          Zero {current} is up to date.
        {:else}
          Zero {current} for Windows
        {/if}
      </div>
    </div>
    <button type="button" class="z-btn" disabled={!!busy} onclick={check}>
      {busy === 'checking' ? 'Checking…' : checked?.available ? 'Check again' : 'Check for updates'}
    </button>
  </div>
  {#if checked?.available}
    <div class="release">
      <strong>Zero {checked.available} is available</strong>
      {#if checked.notes}<p>{checked.notes}</p>{/if}
      <p>Zero will verify the download and restart. Finish any running tasks first.</p>
      {#if busy === 'installing'}
        <progress aria-label="Download progress" value={progress || undefined} max="100"></progress>
      {/if}
      <button type="button" class="z-primary" onclick={install} disabled={!!busy}>
        {#if busy === 'installing'}
          {progress === 100 ? 'Verifying…' : progress ? `Downloading ${progress}%` : 'Preparing update…'}
        {:else}
          Install and restart
        {/if}
      </button>
    </div>
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
</section>

<style>
  section { font-size: 14px; padding-block: 8px; }
  strong { font-weight: 600; }
  .row { display: flex; gap: 10px; align-items: center; justify-content: space-between; flex-wrap: wrap; }
  .release { margin-top: 12px; padding: 14px; background: var(--panel); border-radius: 10px; animation: z-in .14s ease-out; }
  p { margin: 6px 0 12px; font-size: 13px; line-height: 1.5; color: var(--muted); white-space: pre-wrap; overflow-wrap: anywhere; }
  p[role=alert] { margin-bottom: 0; color: var(--danger); }
  progress { display: block; width: 100%; height: 5px; margin-bottom: 10px; accent-color: var(--accent); }
</style>
