<script lang="ts">
  import { ChevronRight, Copy, ExternalLink, Files, FolderOpen, FileText, AtSign, MessageSquarePlus } from 'lucide-svelte'
  import { call } from './bridge'
  import { editor, editors, clipboardPath } from './editor.svelte'
  import { reason } from './session'
  import Flyout from './Flyout.svelte'

  let {cwd,path,line,anchor,notify,preview,compose,close}:{
    cwd:string
    path:string
    line?:number
    anchor:HTMLElement
    notify:(message:string)=>void
    preview?:()=>void
    compose?:(text:string)=>void
    close:()=>void
  } = $props()
  let error = $state('')
  let working = $state(false)
  let picking = $state(false)
  function mention() {
    const label = (path.split('/').at(-1) ?? path).replace(/[\\[\]*_~&`<]/g, c =>
      c === '[' ? '&#91;' : c === ']' ? '&#93;' : '\\' + c)
    const href = encodeURI(path).replaceAll('(', '%28').replaceAll(')', '%29')
      .replaceAll('&', '%26').replaceAll('#', '%23').replaceAll('?', '%3F')
    return '[' + label + '](' + (/[/.]/.test(path) ? '' : './') + href + ')'
  }
  async function run(action:'copyFile'|'copyPath'|'copyMention'|'showFile'|'editFile', selected = editor.current) {
    if (working) return
    working = true
    error = ''
    try {
      if (action === 'copyPath') await navigator.clipboard.writeText(clipboardPath(cwd.replace(/[\\/]$/, '')+'/'+path,cwd))
      else if (action === 'copyMention') await navigator.clipboard.writeText(mention())
      else if (action === 'editFile') await call('shell',action,{cwd,path,editor:selected.value,line})
      else await call('shell',action,{cwd,path})
      close()
    } catch (e) {
      error = reason(e)
      notify(error)
    } finally {
      working = false
    }
  }
</script>

<Flyout {anchor} label="File actions" width={210} {close}>
  {#if preview}
    <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>{preview?.();close()}}><FileText size={14}/>Open preview</button>
  {/if}
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('editFile')}><ExternalLink size={14}/>Open in {editor.current.label}</button>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('showFile')}><FolderOpen size={14}/>Show in File Explorer</button>
  <button role="menuitem" tabindex="-1" class="z-row" aria-expanded={picking} onclick={()=>picking=!picking}><span class="z-fill">Open with</span><ChevronRight size={14}/></button>
  {#if picking}
    {#each editors as item}
      <button role="menuitem" tabindex="-1" class="z-row editor" disabled={working} onclick={()=>run('editFile', item)}>{item.label}</button>
    {/each}
  {/if}
  <hr class="z-rule"/>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('copyFile')}><Files size={14}/>Copy file</button>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('copyPath')}><Copy size={14}/>Copy path</button>
  <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>run('copyMention')}><AtSign size={14}/>Copy mention</button>
  {#if compose}
    <button role="menuitem" tabindex="-1" class="z-row" disabled={working} onclick={()=>{compose?.(mention());close()}}><MessageSquarePlus size={14}/>Add to chat</button>
  {/if}
</Flyout>

<style>
  .z-row {min-height:28px; padding:5px 8px; font-size:13px; gap:8px}
  .editor {padding-left:30px}
</style>
