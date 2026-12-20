<script lang="ts">
  import { untrack } from 'svelte'
  import {
    Archive,
    ArchiveRestore,
    Pin,
    PinOff,
    Trash2,
    FolderOpen,
    FolderSearch,
    FolderCheck,
  } from 'lucide-svelte'
  import { call } from './bridge'
  import Modal from './Modal.svelte'
  import { reason, isBusy, type Project, type Thread } from './session'
  let {
    target,
    close,
    refresh,
    remove,
  }: {
    target: Thread | Project
    close: () => void
    refresh: () => void
    remove: (id: string) => Promise<void>
  } = $props()
  const thread = $derived('projectId' in target ? target : null)
  const project = $derived('name' in target ? target : null)
  const name = $derived(thread?.title || project?.name || '')
  let value = $state(untrack(() => name)),
    deleting = $state(false),
    newPath = $state(''),
    busy = $state(false),
    error = $state('')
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
<Modal title={deleting?'Delete local history?':thread?'Manage task':'Manage project'} close={()=>!busy&&close()}>
  {#if deleting}
    <p>Delete “{name}”, including its saved conversation, drafts and queue, from this device? This cannot be undone.</p>
    <p class="z-mute">Workspace files, Git and Codex history are separate and will remain.</p>
    <div class="z-flex"><button class="z-btn" data-focus onclick={()=>deleting=false}>Cancel</button>
      <button class="z-btn z-danger" disabled={busy} onclick={()=>run(async()=>{await remove(target.id);close()})}>Delete history</button>
    </div>
  {:else if newPath}
    <p>Update this project's tasks to use the new folder? Separate worktrees keep their own paths.</p>
    <p class="z-mute">From {target.cwd}</p><p class="z-mute">To {newPath}</p>
    <div class="z-flex"><button class="z-btn" onclick={()=>newPath=''}>Cancel</button>
      <button class="z-primary" disabled={busy} onclick={()=>run(()=>save({cwd:newPath}))}>Change location</button></div>
  {:else}
    <form class="z-flex" onsubmit={e=>{e.preventDefault();void run(()=>save(thread?{title:value}:{name:value}))}}>
      <input class="z-field z-fill" data-focus aria-label="Name" maxlength="256" bind:value/>
      <button class="z-primary" disabled={busy||!value.trim()||value===name}>Rename</button>
    </form>
    <p class="z-mute">{target.cwd}</p>
    <button class="z-row" disabled={busy} onclick={()=>run(()=>call('shell','reveal',{path:target.cwd}))}><FolderOpen size={16}/>Show in Explorer</button>
    <button class="z-row" disabled={busy} onclick={()=>run(()=>save({pinned:!target.pinned}))}>
      {#if target.pinned}<PinOff size={16}/>Unpin{:else}<Pin size={16}/>Pin{/if}
    </button>
    {#if thread}
      <button class="z-row" disabled={busy} onclick={()=>run(()=>save({archived:!thread?.archived}))}>
        {#if thread.archived}<ArchiveRestore size={16}/>Restore to sidebar{:else}<Archive size={16}/>Archive{/if}
      </button>
      <hr class="z-rule"/>
      <button class="z-row z-danger" disabled={busy||isBusy(thread.status)||thread.status==='needsReview'} onclick={()=>deleting=true}><Trash2 size={16}/>Delete local history…</button>
    {:else if project?.scratch}
      <button class="z-row" disabled={busy} onclick={()=>run(()=>save({scratch:false}))}><FolderCheck size={16}/>Keep as project in current folder</button>
    {:else}
      <button class="z-row" disabled={busy} onclick={()=>run(async()=>{newPath=await call<string|null>('shell','folder')||''})}><FolderSearch size={16}/>Locate moved folder…</button>
    {/if}
  {/if}
  {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
</Modal>
<style>p {overflow-wrap:anywhere}</style>
