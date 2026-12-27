<script lang="ts">
  import { untrack } from 'svelte'
  import {
    Copy,
    Pencil,
    Archive,
    ArchiveRestore,
    EyeOff,
    Pin,
    PinOff,
    Trash2,
    FolderOpen,
    FolderSearch,
    FolderCheck,
  } from 'lucide-svelte'
  import { call } from './bridge'
  import Flyout from './Flyout.svelte'
  import Modal from './Modal.svelte'
  import { reason, isBusy, type Project, type Thread } from './session'
  let {
    target, anchor, point, hideProject,
    close,
    refresh,
    remove,
    notify,
  }: {
    target: Thread | Project
    hideProject?: (id:string) => void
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
  let value = $state(untrack(() => name)),
    renaming = $state(false),
    deleting = $state(false),
    removeCheckpoints = $state(true),
    newPath = $state(''),
    busy = $state(false),
    error = $state('')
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
{#if deleting || newPath}
  <Modal title={deleting?'Delete local history?':'Change project location?'} close={()=>!busy&&close()}>
  {#if deleting}
    <p>Delete “{name}”, including its saved conversation, drafts and queue, from this device? This cannot be undone.</p>
    <label class="z-flex"><input type="checkbox" bind:checked={removeCheckpoints}/>Also delete Zero’s file checkpoints</label>
    <p class="z-mute">Workspace files, Git and Codex history will remain. {removeCheckpoints?'Copies shared by other tasks are kept.':'Plain text file copies remain until you clean up checkpoints in Settings → Storage.'}</p>
    <div class="z-flex"><button class="z-btn" data-focus onclick={close}>Cancel</button>
      <button class="z-btn z-danger" disabled={busy} onclick={()=>run(async()=>{const threadId=target.id
        await remove(threadId)
        if(removeCheckpoints) {
          try { await call('git','purgeDeleted',{threadId,confirmed:true}) }
          catch(e) { notify('History deleted. Clean up checkpoints in Settings → Storage. '+reason(e)) }
        }
        close()})}>Delete history</button>
    </div>
  {:else if newPath}
    <p>Update this project's tasks to use the new folder? Separate worktrees keep their own paths.</p>
    <p class="z-mute">From {target.cwd}</p><p class="z-mute">To {newPath}</p>
    <div class="z-flex"><button class="z-btn" onclick={close}>Cancel</button>
      <button class="z-primary" disabled={busy} onclick={()=>run(()=>save({cwd:newPath}))}>Change location</button></div>
  {/if}
  {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
  </Modal>
{:else if renaming}
  <Flyout {anchor} {point} label="Rename" form width={330} {close}>
    <form class="z-flex" onsubmit={e=>{
      e.preventDefault()
      if (value.trim() && value.trim()!==name) void run(()=>save(thread?{title:value.trim()}:{name:value.trim()}))
    }}>
      <input class="z-field z-fill" data-focus aria-label="Name" maxlength="256" bind:value/>
      <button class="z-primary" disabled={busy||!value.trim()||value.trim()===name}>Rename</button>
    </form>
    {#if error}<p role="alert">{error}</p>{/if}
  </Flyout>
{:else}
  <Flyout {anchor} {point} label={thread?'Thread actions':'Project actions'} {close}>
    <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>renaming=true}><Pencil size={15}/>Rename…</button>
    <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(()=>save({pinned:!target.pinned}))}>
      {#if target.pinned}<PinOff size={15}/>Unpin{:else}<Pin size={15}/>Pin{/if}
    </button>
    <hr class="z-rule"/>
    {#if project && hideProject}
      <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>{hideProject?.(target.id);close()}}><EyeOff size={15}/>Hide project</button>
    {/if}
    {#if thread}
      {#each [{label:'Zero thread ID',id:thread.id},{label:'Codex thread ID',id:thread.nativeId}] as item}
        {#if item.id}
          <button role="menuitem" tabindex="-1" class="z-row" aria-label={'Copy '+(item.label === 'Zero thread ID' ? 'thread ID' : item.label)} title={item.id} disabled={busy} onclick={()=>run(()=>copyId(item.id!,item.label))}>
            <Copy size={15}/>Copy {item.label}
          </button>
        {/if}
      {/each}
    {/if}
    <button role="menuitem" tabindex="-1" class="z-row" title={target.cwd} disabled={busy} onclick={()=>run(async()=>{
      await call('shell','reveal',{path:target.cwd})
      close()
    })}><FolderOpen size={15}/>Show in Explorer</button>
    <hr class="z-rule"/>
    {#if thread}
      <button role="menuitem" tabindex="-1" class="z-row" title={!thread.archived && (isBusy(thread.status)||thread.status==='needsReview'||thread.goal?.status==='active') ? 'Finish the task or resolve its outcome before archiving' : 'Archiving pauses the queue'}
        disabled={busy||(!thread.archived&&(isBusy(thread.status)||thread.status==='needsReview'||thread.goal?.status==='active'))} onclick={()=>run(()=>save({archived:!thread?.archived}))}>
        {#if thread.archived}<ArchiveRestore size={16}/>Restore to sidebar{:else}<Archive size={16}/>Archive{/if}
      </button>
      <hr class="z-rule"/>
      <button role="menuitem" tabindex="-1" class="z-row z-danger" disabled={busy||isBusy(thread.status)||thread.status==='needsReview'} onclick={()=>deleting=true}><Trash2 size={16}/>Delete local history…</button>
    {:else if project?.scratch}
      <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(()=>save({scratch:false}))}><FolderCheck size={16}/>Keep as project in current folder</button>
    {:else}
      <button role="menuitem" tabindex="-1" class="z-row" disabled={busy} onclick={()=>run(async()=>{newPath=await call<string|null>('shell','folder')||''})}><FolderSearch size={16}/>Locate moved folder…</button>
    {/if}
  {#if error}<p role="alert">{error}</p>{/if}
  </Flyout>
{/if}
<style>p {overflow-wrap:anywhere}</style>
