<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import { X } from 'lucide-svelte'
  let {
    title,
    close,
    children,
    width = 480,
    plain = false,
  }: {
    title: string
    close: () => void
    children: Snippet
    width?: number
    plain?: boolean
  } = $props()
  let dialog: HTMLDialogElement
  onMount(() => {
    dialog.showModal()
    dialog.querySelector<HTMLElement>('[data-focus]')?.focus()
    return () => dialog.close()
  })
</script>
<dialog bind:this={dialog} aria-label={title} style:width={width+'px'} oncancel={event=>{event.preventDefault(); close()}}
  onpointerdown={event=>{if(event.target===dialog)close()}}>
  <div class={{plain}}>
    {#if !plain}
      <header class="z-flex">
        <h2 class="z-fill">{title}</h2>
        <button class="z-icon" aria-label="Close" onclick={close}><X size={17}/></button>
      </header>
    {/if}
    {@render children()}
  </div>
</dialog>
<style>
  dialog { padding:0; border:1px solid var(--line); max-width:calc(100vw - 32px); max-height:calc(100dvh - 48px); border-radius:12px; background:var(--raised); box-shadow:var(--shadow); color:var(--text); overflow:auto; animation:z-in .16s ease-out; }
  dialog::backdrop { background:rgb(12 14 24 / .27); }
  div:not(.plain) { padding:18px 23px 23px }
  header { margin:0 -6px 16px 0 }
  h2 { font:600 19px var(--display); letter-spacing:-.5px; margin:0; overflow-wrap:anywhere }
</style>
