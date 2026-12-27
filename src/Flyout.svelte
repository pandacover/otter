<script lang="ts">
  import { onMount, type Snippet } from 'svelte'

  let { anchor, label, close, children, point, form = false, flush = false, width = 228 }: {
    anchor: HTMLElement
    label: string
    close: () => void
    children: Snippet
    point?: {x:number; y:number}
    form?: boolean
    flush?: boolean
    width?: number
  } = $props()

  let popup: HTMLDivElement
  function items() {
    return Array.from(popup.querySelectorAll<HTMLElement>('[role=menuitem]:enabled'))
  }
  function keydown(e: KeyboardEvent) {
    if (e.isComposing) return
    if (e.key === 'Escape' || e.key === 'Tab' && !form) {
      e.stopPropagation()
      if (e.key === 'Escape') e.preventDefault()
      anchor.focus({preventScroll:true})
      close()
      return
    }
    if (form || !['ArrowDown','ArrowUp','Home','End'].includes(e.key)) return
    e.preventDefault()
    const rows = items()
    const i = rows.indexOf(document.activeElement as HTMLElement)
    const next = e.key==='Home' ? 0 : e.key==='End' ? rows.length-1 : i+(e.key==='ArrowDown'?1:-1)
    rows[(next+rows.length)%rows.length]?.focus()
  }

  onMount(() => {
    const trigger = anchor
    const isMenuTrigger = trigger.getAttribute('aria-haspopup')==='menu'
    if (isMenuTrigger) trigger.setAttribute('aria-expanded','true')
    if (popup.showPopover) {
      popup.popover = 'manual'
      popup.showPopover()
    }
    function position() {
      if (!trigger.isConnected) return close()
      const box = trigger.getBoundingClientRect()
      const left = point?.x ?? box.left
      const top = point?.y ?? box.top
      const below = (point?.y ?? box.bottom) + 5
      const w = popup.offsetWidth, h = popup.offsetHeight
      const x = left+w+8 <= innerWidth ? left : (point?.x ?? box.right)-w
      // The model picker's panes can change height. Keep its footer anchored.
      const down = innerHeight-below >= top || (!flush && below+h+8 <= innerHeight)
      if (flush) popup.style.setProperty('--available', Math.max(160,(down ? innerHeight-below : top-5)-10)+'px')
      const y = down ? below : top-h-5
      popup.style.left = Math.max(8,Math.min(innerWidth-w-8,x))+'px'
      popup.style.top = Math.max(8,Math.min(innerHeight-h-8,y))+'px'
    }
    function outside(e: Event) {
      const node = e.target as Node
      if (popup.contains(node) || trigger.contains(node)) return
      if (e.type==='scroll' && !node.contains(trigger)) return
      close()
    }
    position()
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(position) : undefined
    observer?.observe(popup)
    const first = popup.querySelector<HTMLElement>('[data-focus]') ?? items()[0] ?? popup
    first.focus({preventScroll:true})
    if (first instanceof HTMLInputElement) first.select()
    window.addEventListener('resize',position)
    document.addEventListener('keydown',keydown,true)
    for (const event of ['pointerdown','focusin','scroll']) document.addEventListener(event,outside,true)
    return () => {
      if (isMenuTrigger) trigger.removeAttribute('aria-expanded')
      observer?.disconnect()
      window.removeEventListener('resize',position)
      document.removeEventListener('keydown',keydown,true)
      for (const event of ['pointerdown','focusin','scroll']) document.removeEventListener(event,outside,true)
      if (popup.contains(document.activeElement)) trigger.focus({preventScroll:true})
    }
  })
</script>

<div bind:this={popup} class={['flyout',{flush}]} role={form?'group':'menu'} tabindex="-1"
  aria-label={label} style:width={width+'px'}>
  {@render children()}
</div>

<style>
  .flyout {position:fixed; inset:auto; margin:0; z-index:30; max-width:calc(100vw - 16px); max-height:min(460px,100dvh - 16px);
    padding:5px; border:1px solid var(--edge); border-radius:10px; overflow:auto; overscroll-behavior:contain;
    background:var(--raised); color:var(--text); font-size:13px; text-align:left; overflow-wrap:anywhere;
    box-shadow:0 9px 32px -8px #0004,0 2px 6px #0001; animation:z-in .1s ease-out}
  .flyout[role=group]:not(.flush) {padding:14px}
  .flyout.flush {padding:0; background:color-mix(in srgb,var(--raised) 92%,transparent);backdrop-filter:blur(26px);white-space:normal}
  .flyout :global([role=menuitem]) {min-height:32px; padding:6px 9px; gap:10px; font-weight:440}
  .flyout :global([role=menuitem] svg) {color:var(--muted)}
  .flyout :global([role=menuitem]:focus-visible) {outline:none; background:var(--selected)}
  .flyout :global([role=menuitem].z-danger:is(:hover,:focus-visible)),
  .flyout :global(.z-danger svg) {color:var(--danger)}
  .flyout :global(.z-rule) {margin:5px 3px}
  .flyout :global([role=alert]) {margin:6px; color:var(--danger)}
</style>
