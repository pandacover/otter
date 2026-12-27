<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { Copy, Minus, Square, X } from 'lucide-svelte'

  const appWindow = getCurrentWindow()
  let maximized = $state(false)
  async function syncSize() {
    maximized = await appWindow.isMaximized()
  }
  onMount(() => { void syncSize() })
</script>

<svelte:window onresize={syncSize}/>
<div class="controls">
  <button aria-label="Minimize" onclick={()=>appWindow.minimize()}><Minus size={14}/></button>
  <button aria-label={maximized?'Restore':'Maximize'} onclick={()=>appWindow.toggleMaximize()}>
    {#if maximized}<Copy size={13}/>{:else}<Square size={12}/>{/if}
  </button>
  <button class="close" aria-label="Close window" onclick={()=>appWindow.close()}><X size={16}/></button>
</div>

<style>
  .controls {display:flex;align-self:stretch;margin:0 -8px 0 9px}
  button {display:grid;place-items:center;width:46px;color:var(--text)}
  button:hover {background:var(--hover)}
  .close:hover {background:#c42b1c;color:white}
</style>
