<script lang="ts">
  import { untrack } from 'svelte'
  import { ArrowLeft, Archive, ArchiveRestore, ChevronRight, Copy, Folder, Hash, MailOpen, Pencil, Pin, PinOff, Settings, Trash } from 'lucide-svelte'
  import { call } from './bridge'
  import Flyout from './Flyout.svelte'
  import Modal from './Modal.svelte'
  import { reason, isBusy, type Project, type Thread } from './session'
  let {
    target, anchor, point, start, markUnread, close, refresh, remove, notify,
  }: {
    target: Thread | Project
    start?: (p:Project) => void
    markUnread?: (id:string) => void
    anchor: HTMLElement
    point?: {x:number; y:number}
    close: () => void
    refresh: () => void
    notify: (message: string) => void
    remove: (id: string) => Promise<void>
  } = $props()
  const thread = $derived('projectId' in target ? target : null)
  const project = $derived('name' in target ? target : null)
  const name = $derived(thread?.title || project?.name || '')
  const sidebar = $derived(!!point || !!anchor.closest('nav'))
  let value = $state(untrack(() => name))
  let view = $state<'actions'|'rename'|'delete'|'copy'>('actions')
  let busy = $state(false)
  let error = $state('')
  async function copyId(id: string, label: string) {
    await navigator.clipboard.writeText(id)
    close()
    notify(label + ' copied')
  }
  async function save(params: Record<string, unknown>) {
    await call(
      'session',
      thread ? 'update' : 'updateProject',
      thread ? { threadId: thread.id, ...params } : { projectId: target.id, ...params },
    )
    refresh()
    close()
  }
  async function run(op: () => Promise<unknown>) {
    if (busy) return
    busy = true
    error = ''
    try {
      await op()
    } catch (err) {
      error = reason(err)
    } finally {
      busy = false
    }
  }
</script>

{#if view==='delete'}
  <Modal title={'Delete thread "'+name+'"?'} close={()=>!busy&&close()}>
    <p>This permanently clears conversation history for this thread.</p>
    {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
    <div class="z-flex confirm">
      <button class="z-btn" data-focus onclick={close} disabled={busy}>Cancel</button>
      <button class="z-btn z-danger" disabled={busy} onclick={()=>run(async()=>{await remove(target.id);close()})}>Delete</button>
    </div>
  </Modal>
{:else if view==='rename'}
  <Flyout {anchor} {point} label={thread?'Rename thread':'Project settings'} form width={310} {close}>
    <form class="z-flex" onsubmit={e=>{
      e.preventDefault()
      if (value.trim() && value.trim()!==name) void run(()=>save(thread?{title:value.trim()}:{name:value.trim()}))
      else if (value.trim()) close()
      else error=thread?'Thread title cannot be empty':'Project name cannot be empty'
    }}>
      <input class="z-field z-fill" data-focus aria-label={thread?'Thread title':'Project name'} maxlength="256" bind:value/>
      <button class="z-primary" disabled={busy||!value.trim()}>{thread?'Rename':'Save'}</button>
    </form>
    {#if project}<p class="z-mute">{project.cwd}</p>{/if}
    {#if error}<p role="alert">{error}</p>{/if}
  </Flyout>
{:else}
  {#key view}
    <Flyout {anchor} {point} label={view==='copy'?'Copy other':thread?'Thread actions':'Project actions'} {close}>
      {#if project}
        {#if start}<button role="menuitem" tabindex="-1" class="z-row" onclick={()=>{if(project){close();start?.(project)}}}>New thread</button>{/if}
        <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(()=>copyId(target.cwd,'Path'))}>Copy path</button>
        <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(()=>save({pinned:!target.pinned}))}>
          {#if target.pinned}<PinOff size={16}/>Unpin project{:else}<Pin size={16}/>Pin project{/if}
        </button>
        <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>view='rename'}><Settings size={16}/>Project settings</button>
      {:else if thread}
        {#if view==='copy'}
          <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>view='actions'}><ArrowLeft size={15}/>Copy other</button>
          <hr class="z-rule"/>
          <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(()=>copyId(target.id,'Thread ID'))}>{#if !sidebar}<Hash size={16}/>{/if}Thread ID</button>
          <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} title={target.cwd} onclick={()=>run(()=>copyId(target.cwd,'Path'))}>{#if !sidebar}<Folder size={16}/>{/if}Path</button>
        {:else}
          <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(()=>save({pinned:!target.pinned}))}>
            {#if target.pinned}{#if !sidebar}<PinOff size={16}/>{/if}{sidebar?'Unpin':'Unpin thread'}
            {:else}{#if !sidebar}<Pin size={16}/>{/if}{sidebar?'Pin':'Pin thread'}{/if}
          </button>
          {#if markUnread}
            <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>{markUnread?.(target.id);close()}}>{#if !sidebar}<MailOpen size={16}/>{/if}Mark unread</button>
          {/if}
          <hr class="z-rule"/>
          <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>view='rename'}>
            {#if !sidebar}<Pencil size={16}/>{/if}{sidebar?'Rename…':'Rename thread'}
          </button>
          <hr class="z-rule"/>
          <button role="menuitem" tabindex="-1" class="z-row" aria-haspopup="menu" onclick={()=>view='copy'} onkeydown={e=>{if(e.key==='ArrowRight')view='copy'}}>
            {#if !sidebar}<Copy size={16}/>{/if}<span class="z-fill">Copy other</span><ChevronRight size={14}/>
          </button>
          <hr class="z-rule"/>
          <button role="menuitem" tabindex="-1" class="z-row"
            disabled={busy||(!thread.archived&&(isBusy(thread.status)||thread.status==='needsReview'))}
            onclick={()=>run(()=>save({archived:!thread?.archived}))}>
            {#if thread.archived}{#if !sidebar}<ArchiveRestore size={16}/>{/if}Restore
            {:else}{#if !sidebar}<Archive size={16}/>{/if}{sidebar?'Archive':'Archive thread'}{/if}
          </button>
          <button role="menuitem" tabindex="-1" class="z-row z-danger" disabled={busy||isBusy(thread.status)||thread.status==='needsReview'} onclick={()=>view='delete'}>
            {#if !sidebar}<Trash size={16}/>{/if}{sidebar?'Delete…':'Delete'}
          </button>
        {/if}
      {/if}
      {#if error}<p role="alert">{error}</p>{/if}
    </Flyout>
  {/key}
{/if}
<style>
  p {overflow-wrap:anywhere}
  .confirm {justify-content:flex-end}
  .z-row {font-size:.875rem}
</style>
