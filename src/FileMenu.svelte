<script lang="ts">
  import { Copy, ExternalLink, Files, FolderOpen, FileText } from 'lucide-svelte'
  import { call } from './bridge'
  import { editor } from './editor.svelte'
  import { reason } from './session'
  import { fullPath } from './timeline/files'
  import Flyout from './Flyout.svelte'

  let {cwd,path,line,anchor,notify,preview,close}:{
    cwd:string
    path:string
    line?:number
    anchor:HTMLElement
    notify:(message:string)=>void
    preview?:()=>void
    close:()=>void
  } = $props()
  let error = $state('')
  let working = $state(false)
  const location = $derived(fullPath(cwd,path))
  async function run(action:'copyFile'|'copyPath'|'showFile'|'editFile') {
    if (working) return
    working = true
    error = ''
    try {
      if (action === 'copyPath') await navigator.clipboard.writeText(location)
      else if (action === 'editFile') await call('shell',action,{cwd,path,editor:editor.current.value,line})
      else await call('shell',action,{cwd,path})
      if (action === 'copyPath') notify('Full path copied')
      if (action === 'copyFile') notify('File copied. Paste it into Explorer or a chat that accepts files.')
      close()
    } catch (e) {
      error = reason(e)
    } finally {
      working = false
    }
  }
</script>

<Flyout {anchor} label="File actions" width={258} {close}>
  <div class="file-path z-clip" title={location}>{location}</div>
  <hr class="z-rule"/>
  {#if preview}
    <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>{preview?.();close()}}><FileText size={16}/>Preview file</button>
  {/if}
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('editFile')}><ExternalLink size={16}/>Open in {editor.current.label}{editor.current.value!=='notepad'&&line?' · line '+line:''}</button>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('copyFile')}><Files size={16}/>Copy file</button>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('showFile')}><FolderOpen size={16}/>Show in Explorer</button>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('copyPath')}><Copy size={16}/>Copy full path</button>
  {#if error}<p role="alert" class="z-danger">{error}</p>{/if}
</Flyout>

<style>
  .file-path {color:var(--muted);font-size:12px;padding:5px 9px;direction:rtl;text-align:left;unicode-bidi:plaintext}
</style>
