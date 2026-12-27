<script lang="ts">
  import { onMount } from 'svelte'
  import Modal from '../Modal.svelte'
  import { call } from '../bridge'
  import { reason, type Message, type RewindMode, type Thread } from '../session'

  type Preview = {
    token: string
    paths: string[]
    deleted?: string[]
    created?: string[]
    excluded: number
    turns: number
  }
  let { message, mode, prepare, done, cancel }: {
    message: Message
    mode: RewindMode
    prepare: (id:string, editing:boolean) => Promise<number>
    done: (saved: Thread & { recovery?: string }) => void
    cancel: () => void
  } = $props()
  const action = $derived(({edit:'Edit from here', editRevert:'Edit and revert from here', revert:'Revert to here'})[mode])
  const payload = $derived({threadId:message.threadId, messageId:message.id, mode})
  let preview = $state.raw<Preview>()
  const deleted = $derived(new Set(preview?.deleted))
  const created = $derived(new Set(preview?.created))
  let revision: number
  let applying = $state(false)
  let failure = $state('')

  onMount(async () => {
    try {
      revision = await prepare(message.threadId, mode !== 'revert')
      preview = await call<Preview>('session','rewind',{...payload, revision, preview:true})
    } catch (e) { failure = reason(e) }
  })

  async function apply() {
    if (applying || !preview || failure) return
    applying = true
    try {
      if (revision !== await prepare(message.threadId, mode !== 'revert')) throw new Error('Your draft changed. Close this dialog and review it again.')
      done(await call<Thread & { recovery?: string }>('session','rewind',{...payload, revision, token:preview.token}))
    } catch (e) {
      failure = reason(e)
      applying = false
    }
  }
</script>

<Modal title={action + '?'} close={() => {if (!applying) cancel()}}>
  <div class="review">
    <blockquote>{message.text || 'Message with attachments'}</blockquote>
    {#if failure}
      <p class="z-danger" role="alert">{failure}</p>
    {:else if !preview}
      <p class="z-mute" role="status">{mode === 'edit' ? 'Checking conversation…' : 'Checking files and checkpoints…'}</p>
    {:else}
      <p>{mode === 'revert'
        ? 'Keep this turn and its response.'
        : 'Return to before this turn and put the prompt and attachments back in the composer.'}
        {preview.turns === 1 ? 'One turn will be removed.' : preview.turns + ' turns will be removed.'}</p>
      {#if mode === 'edit'}
        <p class="z-mute">Your files will stay as they are.</p>
      {:else}
        {#if preview.paths.length}
          <strong>{preview.paths.length} {preview.paths.length === 1 ? 'file' : 'files'} to revert</strong>
          <ul>
            {#each preview.paths as path}
              <li><code>{path}</code><span class={deleted.has(path) ? 'z-danger' : 'z-mute'}>{deleted.has(path) ? 'Delete' : created.has(path) ? 'Recreate' : 'Restore'}</span></li>
            {/each}
          </ul>
          <p class="z-mute">Zero will save a backup before changing these files.</p>
        {:else}
          <p>No tracked file changes to restore.</p>
        {/if}
        {#if preview.excluded}
          <p class="z-danger">{preview.excluded} {preview.excluded === 1 ? 'path is' : 'paths are'} outside checkpoint coverage and will stay untouched.</p>
        {/if}
      {/if}
    {/if}
  </div>
  <footer class="z-flex">
    <button class="z-btn" data-focus disabled={applying} onclick={cancel}>{failure ? 'Close' : 'Cancel'}</button>
    {#if !failure}
      <button class="z-primary" disabled={!preview || applying} onclick={apply}>{applying ? 'Rewinding…' : action}</button>
    {/if}
  </footer>
</Modal>

<style>
  .review {display:grid;gap:12px;font-size:13px;line-height:1.55;overflow-wrap:anywhere}
  p, blockquote, ul {margin:0}
  blockquote {padding:9px 12px;border-radius:7px;background:var(--hover);white-space:pre-wrap;max-height:14vh;overflow:auto}
  ul {padding:0;max-height:28vh;overflow:auto}
  li {display:flex;gap:12px;justify-content:space-between;padding:6px 0;border-bottom:1px solid var(--line)}
  code {font-size:12px;min-width:0}
  footer {justify-content:flex-end;gap:8px;margin-top:22px}
</style>
