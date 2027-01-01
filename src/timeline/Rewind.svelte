<script lang="ts">
  import { onMount } from 'svelte'
  import Modal from '../Modal.svelte'
  import { call } from '../bridge'
  import { reason, type Message, type RewindMode, type Thread } from '../session'

  let { message, prepare, done, cancel }: {
    message: Message
    prepare: (id:string, editing:boolean) => Promise<number>
    done: (saved: Thread) => void
    cancel: () => void
  } = $props()
  let revision = $state<number>()
  let applying = $state(false)
  let failure = $state('')
  let restore = $state<string>()
  let unavailable = $state('')
  const payload = $derived({threadId:message.threadId,messageId:message.id})

  onMount(async () => {
    try {
      revision = await prepare(message.threadId, true)
      try {
        const preview = await call<{token:string}>('session','rewind',{...payload,mode:'editRevert',revision,preview:true})
        restore = preview.token
      } catch (error) { unavailable = reason(error) }
    } catch (error) { failure = reason(error) }
  })

  async function apply(mode:RewindMode) {
    if (applying || failure || revision===undefined) return
    applying = true
    try {
      if (revision !== await prepare(message.threadId,true)) throw new Error('Your draft changed. Close this dialog and try again.')
      const request = {...payload,revision,mode}
      const token = mode==='editRevert' ? restore : (await call<{token:string}>('session','rewind',{...request,preview:true})).token
      if(!token) throw new Error('This checkpoint is unavailable.')
      done(await call<Thread>('session','rewind',{...request,token}))
    } catch (error) {
      failure = reason(error)
      applying = false
    }
  }
</script>

<Modal title="Edit from here?" close={()=>{if (!applying) cancel()}}>
  <p>Rewind chat to before this message. Your prompt and attachments return to the composer. “Revert files too” also undoes your own edits.</p>
  {#if failure}<p role="alert" class="z-danger">{failure}</p>{/if}
  <footer class="z-flex">
    <button class="z-btn" data-focus disabled={applying} onclick={cancel}>Cancel</button>
    <button class="z-btn" disabled={applying||!restore||!!failure} title={unavailable} onclick={()=>apply('editRevert')}>Revert files too</button>
    <button class="z-primary" disabled={applying||revision===undefined||!!failure} onclick={()=>apply('edit')}>Revert and keep changes</button>
  </footer>
</Modal>

<style>
  p {color:var(--muted);font-size:14px;line-height:1.5;margin:0 0 16px}
  footer {justify-content:flex-end;gap:8px;flex-wrap:wrap}
</style>
