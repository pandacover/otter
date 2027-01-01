<script lang="ts" generics="T extends string | number">
  import { tick, type Snippet } from 'svelte'
  import { Check, ChevronDown } from 'lucide-svelte'

  type Choice = { value: T; label: string; detail?: string; disabled?: boolean }
  let {
    label, options, value, onchange, disabled = false, placeholder = 'Choose…',
    title, children, variant = 'field', searchable = false,
  }: {
    label: string
    options: Choice[]
    value?: T
    onchange: (value: T) => void
    disabled?: boolean
    placeholder?: string
    title?: string
    searchable?: boolean
    children?: Snippet
    variant?: 'field' | 'inline' | 'icon'
  } = $props()

  const id = $props.id()
  const selected = $derived(options.findIndex(o => o.value === value))
  const unavailable = $derived(disabled || !options.some(o => !o.disabled))
  let trigger: HTMLButtonElement
  let open = $state(false)
  let active = $state(-1)
  let prefix = '', typed = 0

  let query = $state('')
  const visible = $derived(options.map(o =>
    [o.label, String(o.value), o.detail].join(' ').toLowerCase().includes(query.trim().toLowerCase())
  ))
  function search(text: string) {
    query = text
    active = -1
    move(-1, 1)
  }

  function move(from: number, step: number, match = '') {
    for (let n = 1; n <= options.length; n++) {
      const i = (from + step * n + options.length) % options.length
      if (visible[i] && !options[i].disabled && options[i].label.toLowerCase().startsWith(match)) {
        active = i
        void tick().then(() => document.getElementById(id+'-'+i)?.scrollIntoView?.({ block: 'nearest' }))
        return
      }
    }
  }

  export function expand() {
    trigger.focus({preventScroll:true})
    prefix = ''
    query = ''
    open = true
    move(Math.max(-1, selected - 1), 1)
  }

  function choose(i: number) {
    const choice = options[i]
    if (!choice || choice.disabled || unavailable) return
    open = false
    trigger.focus({ preventScroll: true })
    if (choice.value !== value) onchange(choice.value)
  }

  function keydown(e: KeyboardEvent) {
    if (e.isComposing || e.altKey || e.ctrlKey || e.metaKey) return
    if (e.key === 'Tab') { open = false; return }
    const editing = e.target instanceof HTMLInputElement
    if (editing && !['ArrowDown','ArrowUp','Escape','Enter'].includes(e.key)) return
    if (e.key === 'Escape' && open) {
      open = false
      trigger.focus({preventScroll:true})
    }
    else if (e.key === 'Enter' || e.key === ' ') {
      if (open) choose(active)
      else expand()
    } else if (['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) {
      const wasOpen = open
      if (!open) expand()
      if (e.key === 'Home' || (!wasOpen && selected === -1 && e.key === 'ArrowDown')) move(-1, 1)
      else if (e.key === 'End') move(0, -1)
      else move(active, e.key === 'ArrowUp' ? -1 : 1)
    } else if (e.key.length === 1) {
      if (!open) expand()
      if (searchable) {
        search(e.key)
        e.preventDefault()
        e.stopPropagation()
        return
      }
      const now = performance.now()
      prefix = (now - typed < 650 ? prefix : '') + e.key.toLowerCase()
      typed = now
      move(prefix.length === 1 ? active : active - 1, 1, prefix)
    } else return
    e.preventDefault()
    e.stopPropagation()
  }

  // The top layer keeps the list out of clipping panels and inside modal dialogs.
  function show(node: HTMLElement) {
    if (node.showPopover) {
      node.popover = 'manual'
      node.showPopover()
    }
    function position() {
      const box = trigger.getBoundingClientRect()
      const above = box.top - 14
      const below = innerHeight - box.bottom - 14
      const up = below < Math.min(330, node.scrollHeight) && above > below
      node.style.minWidth = Math.min(Math.max(box.width, 148), innerWidth - 16) + 'px'
      node.style.maxHeight = Math.min(330, up ? above : below) + 'px'
      node.style.left = Math.max(8, Math.min(box.left, innerWidth - node.offsetWidth - 8)) + 'px'
      node.style.top = (up ? box.top - node.offsetHeight - 6 : box.bottom + 6) + 'px'
    }
    position()
    if (searchable) node.querySelector('input')?.focus({ preventScroll:true })
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(position) : undefined
    observer?.observe(node)
    function outside(e: Event) {
      const target = e.target as Node
      if (e.type === 'scroll' && !target.contains(trigger)) return
      if (!node.contains(target) && !trigger.contains(target)) open = false
    }
    window.addEventListener('resize', position)
    document.addEventListener('pointerdown', outside, true)
    document.addEventListener('focusin', outside, true)
    document.addEventListener('scroll', outside, true)
    return () => {
      observer?.disconnect()
      window.removeEventListener('resize', position)
      document.removeEventListener('pointerdown', outside, true)
      document.removeEventListener('focusin', outside, true)
      document.removeEventListener('scroll', outside, true)
    }
  }

  $effect(() => {
    if (open && (unavailable || (active >= 0 && !options[active]) || options[active]?.disabled)) open = false
  })
</script>

<button type="button" class={variant} bind:this={trigger} role="combobox" aria-label={label}
  aria-expanded={open} aria-controls={open ? id : undefined} aria-haspopup="listbox"
  aria-activedescendant={open && active>=0 ? id + '-' + active : undefined}
  disabled={unavailable} title={title ?? label} onkeydown={keydown}
  onclick={() => open ? open = false : expand()}>
  {#if children}{@render children()}{:else}<span class="z-fill z-clip">{options[selected]?.label ?? placeholder}</span>{/if}
  {#if variant !== 'icon'}<ChevronDown size={13}/>{/if}
</button>
{#if open}
  <div class="popup" {@attach show}>
    {#if searchable}
      <input aria-label={'Search '+label.toLowerCase()+'s'} placeholder={'Search '+label.toLowerCase()+'s…'}
        value={query} autocomplete="off" spellcheck="false" role="combobox" aria-expanded="true" aria-controls={id}
        aria-activedescendant={active>=0?id+'-'+active:undefined} onkeydown={keydown}
        oninput={e=>search(e.currentTarget.value)}/>
      {#if !visible.some(Boolean)}<p>No matches</p>{/if}
    {/if}
    <div role="listbox" aria-label={label} {id}>
    {#each options as option,i (option.value)}
      {#if visible[i]}
      <button type="button" role="option" tabindex="-1" id={id+'-'+i} aria-label={option.label}
        aria-describedby={option.detail ? id+'-detail-'+i : undefined}
        aria-selected={selected===i} disabled={option.disabled} class={{active:active===i}}
        onpointermove={() => {if (!option.disabled) active = i}}
        onmousedown={e=>e.preventDefault()} onclick={() => choose(i)}>
        <span class="z-fill">{option.label}{#if option.detail}<small id={id+'-detail-'+i}>{option.detail}</small>{/if}</span>
        {#if selected===i}<Check size={15}/>{/if}
      </button>
      {/if}
    {/each}
    </div>
  </div>
{/if}

<style>
  button { display:flex; align-items:center; gap:6px; min-width:0; text-align:left; font-size:13px; border-radius:7px; padding:5px 7px; font-weight:500 }
  .field { background:var(--raised); box-shadow:var(--lift); border:1px solid var(--edge); width:100%; padding:5px 9px; font-weight:400 }
  .icon { justify-content:center; width:28px; height:28px; color:var(--muted) }
  .inline { font-size:inherit; text-transform:inherit; max-width:100%; white-space:nowrap }
  button[role=combobox]:enabled:is(:hover,[aria-expanded=true]),.active { background:var(--hover); color:var(--text) }
  .field[aria-expanded=true] { border-color:var(--accent) }
  input {position:sticky;top:-5px;padding:8px 9px 10px;background:var(--raised);width:100%;min-width:215px;border:0;border-bottom:1px solid var(--line);outline:none;margin-bottom:4px;font-size:14px}
  p {padding:4px 10px;color:var(--muted);font-size:13px}
  .popup:has(input) {scroll-padding-top:48px}
  .popup {
    text-shadow:none;
    position:fixed; z-index:20; inset:auto; margin:0; padding:5px; overflow:auto; overscroll-behavior:contain;
    width:max-content; max-width:min(340px,100vw - 16px); border-radius:9px;
    border:1px solid var(--line); color:var(--text); background:var(--raised);
    box-shadow:0 10px 36px -10px #0004,0 2px 7px #0001; animation:z-in .1s ease-out;
  }
  [role=option] { width:100%; padding:6px 9px; font-weight:430; overflow-wrap:anywhere; gap:16px; text-transform:none; white-space:normal }
  [aria-selected=true] { font-weight:550 }
  [aria-selected=true] :global(svg) {color:var(--accent)}
  small {display:block; color:var(--muted); font-size:12px; margin-top:2px; font-weight:400}
</style>
