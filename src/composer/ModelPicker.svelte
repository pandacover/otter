<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { Check, ChevronUp, Lock, PenLine, Search, ShieldCheck, ShieldOff, Zap } from 'lucide-svelte'
  import Flyout from '../Flyout.svelte'
  import { permissionMode, permissionOptions } from '../permissions'
  import { speedOptions, standardTier, type Identity, type Model, type Permission, type Thread } from '../session'

  let { thread, models, model, saved, effort, serviceTier, identity, disabled, locked, taskLocked, configure, defaultMode }: {
    thread: Thread
    models: Model[]
    model?: Model
    saved: string
    effort: string
    serviceTier: string
    identity?: Pick<Identity, 'permissionBlocks'>
    disabled: boolean
    locked: boolean
    taskLocked: boolean
    defaultMode: Permission
    configure: (change: {model?:string; effort?:string|null; serviceTier?:string; permission?:Permission}) => Promise<void>
  } = $props()

  const id = $props.id()
  const title = $derived(model?.displayName || model?.model || saved || 'Choose model')
  const efforts = $derived(model?.supportedReasoningEfforts ?? [])
  const speeds = $derived(speedOptions(model))
  const choices = $derived(permissionOptions(identity))
  const icons = { supervised: Lock, edits: PenLine, auto: ShieldCheck, full: ShieldOff }
  const selected = $derived(choices.find(c => c.value === permissionMode(thread)) ?? choices[0])
  const ModeIcon = $derived(icons[selected.value])
  let hovered = $state<ReturnType<typeof permissionMode>>()
  const shown = $derived(choices.find(c => c.value === hovered) ?? selected)
  const effortLabel = (value: string) => value === 'xhigh' ? 'Extra high' : value.charAt(0).toUpperCase() + value.slice(1)
  const summary = $derived([title, effortLabel(effort), serviceTier !== standardTier ? speeds.find(s => s.value === serviceTier)?.label : ''].filter(Boolean).join(', '))
  let anchor = $state<HTMLButtonElement>()
  let chip = $state<HTMLButtonElement>()
  let search = $state<HTMLInputElement>()
  let menu = $state<'model'|'chip'>()
  let access = $state(false)
  let query = $state('')
  let active = $state(-1)
  const filtered = $derived(models.filter(m => (m.displayName+' '+m.model).toLowerCase().includes(query.trim().toLowerCase())))

  function highlight(index:number) {
    active = index
    void tick().then(()=>document.getElementById(id+'-'+index)?.scrollIntoView?.({block:'nearest'}))
  }
  async function focusChecked(group:string) {
    await tick()
    const list = document.getElementById(id+group)
    const row = list?.querySelector<HTMLButtonElement>('button[aria-checked=true]:enabled') ?? list?.querySelector<HTMLButtonElement>('button:enabled')
    row?.focus({preventScroll:true})
    row?.scrollIntoView?.({block:'nearest'})
  }
  function close() {
    menu = undefined
    access = false
    hovered = undefined
  }
  export function expand(target: 'model'|'effort'|'permissions' = 'model') {
    if (disabled || locked) return
    if (target==='model' && menu==='model') return close()
    if (target==='permissions' && chip && !menu) {
      menu = 'chip'
      void focusChecked('-permissions')
      return
    }
    menu = 'model'
    query = ''
    highlight(filtered.findIndex(m => m.model === model?.model))
    access = target==='permissions'
    if (access) void focusChecked('-permissions')
    if (target==='effort') void focusChecked('-effort')
  }
  async function select(choice?:Model) {
    if (!choice || locked || disabled) return
    access = false
    if (choice.model !== model?.model) {
      await configure({model:choice.model, effort:choice.defaultReasoningEffort || null})
    }
    if (menu) await focusChecked('-effort')
  }
  export function step(delta: number) {
    if (locked || disabled) return
    const next = efforts[efforts.findIndex(option => option.reasoningEffort === effort) + delta]
    if (next) void configure({effort: next.reasoningEffort})
  }
  // The nested menu gets Escape before the parent flyout's document listener.
  onMount(() => {
    function escape(e: KeyboardEvent) {
      if (!access || e.isComposing || e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      access = false
      hovered = undefined
      document.getElementById(id+'-access')?.focus()
    }
    window.addEventListener('keydown', escape, true)
    return () => window.removeEventListener('keydown', escape, true)
  })
  function keys(e:KeyboardEvent) {
    if (e.isComposing || e.altKey || e.defaultPrevented) return
    if ((e.ctrlKey || e.metaKey) && /^[1-9]$/.test(e.key)) {
      void select(filtered[Number(e.key)-1])
    } else if (e.ctrlKey || e.metaKey) return
    else if (e.target instanceof HTMLInputElement) {
      const n = filtered.length
      if (e.key==='ArrowDown' && n) highlight((active+1)%n)
      else if (e.key==='ArrowUp' && n) highlight(active <= 0 ? n-1 : active-1)
      else if (e.key==='Enter' && !e.repeat) void select(filtered[Math.max(0,active)])
      else if (e.key==='ArrowRight' && !e.shiftKey && e.target.selectionStart === query.length) {
        if (filtered[active]) void select(filtered[active])
        else void focusChecked('-effort')
      } else return
    } else if (e.target instanceof HTMLButtonElement) {
      const group = e.target.closest('[role=radiogroup],[role=menu]')
      if (!group) return
      const options = [...group.querySelectorAll<HTMLButtonElement>('button:enabled')]
      const current = options.indexOf(e.target)
      if (e.key === 'ArrowLeft' && group.id === id+'-effort') search?.focus()
      else if (['ArrowDown','ArrowUp','ArrowLeft','ArrowRight','Home','End'].includes(e.key)) {
        const step = ['ArrowUp','ArrowLeft'].includes(e.key) ? -1 : 1
        const index = e.key==='Home' ? 0 : e.key==='End' ? options.length-1 : current+step
        options[index]?.focus()
      } else if (group.id === id+'-effort' && /^[a-z]$/i.test(e.key)) {
        const rows = [...options.slice(current+1), ...options.slice(0,current+1)]
        rows.find(row => row.textContent?.trim().toLowerCase().startsWith(e.key.toLowerCase()))?.focus()
      } else return
    } else return
    e.stopPropagation()
    e.preventDefault()
  }
</script>

<!-- Blossom path from https://openai.com/favicon.svg -->
{#snippet openAI(size: number)}
  <svg width={size} height={size} viewBox="29 29 122 122" aria-hidden="true" fill="currentColor">
    <path d="M75.91 73.628V62.232c0-.96.36-1.68 1.199-2.16l22.912-13.194c3.119-1.8 6.838-2.639 10.676-2.639 14.394 0 23.511 11.157 23.511 23.032 0 .839 0 1.799-.12 2.758l-23.752-13.914c-1.439-.84-2.879-.84-4.318 0L75.91 73.627Zm53.499 44.383v-27.23c0-1.68-.72-2.88-2.159-3.719L97.142 69.55l9.836-5.638c.839-.48 1.559-.48 2.399 0l22.912 13.195c6.598 3.839 11.035 11.995 11.035 19.912 0 9.116-5.397 17.513-13.915 20.992v.001Zm-60.577-23.99-9.836-5.758c-.84-.48-1.2-1.2-1.2-2.16v-26.39c0-12.834 9.837-22.55 23.152-22.55 5.039 0 9.716 1.679 13.676 4.678L70.993 55.516c-1.44.84-2.16 2.039-2.16 3.719v34.787-.002Zm21.173 12.234L75.91 98.339V81.546l14.095-7.917 14.094 7.917v16.793l-14.094 7.916Zm9.056 36.467c-5.038 0-9.716-1.68-13.675-4.678l23.631-13.676c1.439-.839 2.159-2.038 2.159-3.718V85.863l9.956 5.757c.84.48 1.2 1.2 1.2 2.16v26.389c0 12.835-9.957 22.552-23.27 22.552v.001Zm-28.43-26.75L47.72 102.778c-6.599-3.84-11.036-11.996-11.036-19.913 0-9.236 5.518-17.513 14.034-20.992v27.35c0 1.68.72 2.879 2.16 3.718l29.989 17.393-9.837 5.638c-.84.48-1.56.48-2.399 0Zm-1.318 19.673c-13.555 0-23.512-10.196-23.512-22.792 0-.959.12-1.919.24-2.879l23.63 13.675c1.44.84 2.88.84 4.32 0l30.108-17.392v11.395c0 .96-.361 1.68-1.2 2.16l-22.912 13.194c-3.119 1.8-6.837 2.639-10.675 2.639Zm29.748 14.274c14.515 0 26.63-10.316 29.39-23.991 13.434-3.479 22.071-16.074 22.071-28.91 0-8.396-3.598-16.553-10.076-22.43.6-2.52.96-5.039.96-7.557 0-17.153-13.915-29.99-29.989-29.99-3.239 0-6.358.48-9.477 1.56-5.398-5.278-12.835-8.637-20.992-8.637-14.515 0-26.63 10.316-29.39 23.991-13.434 3.48-22.07 16.074-22.07 28.91 0 8.396 3.598 16.553 10.075 22.431-.6 2.519-.96 5.038-.96 7.556 0 17.154 13.915 29.989 29.99 29.989 3.238 0 6.357-.479 9.476-1.559 5.397 5.278 12.835 8.637 20.992 8.637Z"/>
  </svg>
{/snippet}

{#snippet permissions()}
  <div class="permissions">
    <strong>Permissions</strong>
    <div class="segments" id={id+'-permissions'} role="menu" aria-label="Permissions" aria-orientation="horizontal">
      {#each choices as choice}
        {const Icon = $derived(icons[choice.value])}
        <button role="menuitemradio" aria-label={choice.label} aria-checked={selected.value===choice.value}
          title={choice.detail} disabled={choice.disabled || taskLocked}
          onpointerenter={()=>hovered=choice.value} onpointerleave={()=>hovered=undefined}
          onfocus={()=>hovered=choice.value} onblur={()=>hovered=undefined}
          onclick={()=>{
            if (choice.value!==selected.value) void configure({permission:choice.value})
            if (menu==='chip') close()
            else { access=false; hovered=undefined; document.getElementById(id+'-access')?.focus() }
          }}>
          <Icon size={14}/>
        </button>
      {/each}
    </div>
    <div aria-live="polite"><span class={{current:shown.value===selected.value}}>{shown.label}</span><small>{shown.detail}</small></div>
  </div>
{/snippet}

<button class="trigger" bind:this={anchor} aria-label={summary} aria-expanded={menu==='model'}
  aria-haspopup="dialog" title={summary+' (Ctrl+Shift+M)'} data-chat-provider-model-picker="true"
  disabled={disabled || locked && !menu} onclick={()=>expand()}
  onkeydown={e=>{if (e.key==='ArrowDown'||e.key==='ArrowUp') { e.preventDefault(); expand() }}}>
  {@render openAI(16)}<span class="z-clip">{title}</span>
  {#if effort}<span class="effort">{effortLabel(effort)}</span>{/if}
  {#if serviceTier!==standardTier}<Zap size={12} fill="currentColor"/>{/if}
</button>
{#if selected.value!==defaultMode}
  <button class="trigger chip" bind:this={chip} aria-expanded={menu==='chip'} aria-label={'Permissions: '+selected.label}
    title={'Permissions: '+selected.label+'. '+selected.detail} disabled={disabled || taskLocked}
    onclick={()=>menu==='chip'?close():expand('permissions')}>
    <ModeIcon size={16}/><span>{selected.label}</span>
  </button>
{/if}
{#if menu==='chip' && chip}
  <Flyout anchor={chip} label="Permissions" form flush width={290} {close}>
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div role="group" onkeydown={keys}>{@render permissions()}</div>
  </Flyout>
{:else if menu==='model' && anchor && !disabled}
  <Flyout {anchor} label="Choose model" form flush width={554} {close}>
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div class="settings" data-model-picker-content="true" role="group" aria-label="Configuration" onkeydown={keys}>
      <div class="columns">
        <div class="models">
          <label>
            <Search size={16}/>
            <input bind:this={search} data-focus role="combobox" aria-label="Search models" placeholder="Search models..." autocomplete="off" spellcheck="false"
              aria-expanded="true" aria-controls={id} aria-activedescendant={active>=0 && filtered[active] ? id+'-'+active : undefined}
              value={query} oninput={e=>{query=e.currentTarget.value;highlight(filtered.length ? 0 : -1)}}/>
          </label>
          <div class="options" role="listbox" aria-label="Models" {id}>
            {#each filtered as m,i (m.model)}
              <button role="option" aria-selected={m.model===model?.model} aria-label={m.displayName||m.model}
                id={id+'-'+i} title={m.model} tabindex="-1" class={{active:i===active}}
                onpointermove={()=>active=i} onmousedown={e=>e.preventDefault()} onclick={()=>select(m)}>
                {@render openAI(16)}<span class="z-clip">{m.displayName||m.model}</span>
                {#if m.model===model?.model}<Check size={14}/>{/if}
                {#if i<9}<kbd>Ctrl+{i+1}</kbd>{/if}
              </button>
            {:else}
              <p>No models found</p>
            {/each}
          </div>
        </div>
        <div class="side">
          <header>Effort<span class="z-clip">{title}</span></header>
          <div class="options" role="radiogroup" aria-label="Reasoning effort" id={id+'-effort'}>
            {#each efforts as option, i}
              <button role="radio" aria-label={effortLabel(option.reasoningEffort)} aria-checked={effort===option.reasoningEffort}
                tabindex={effort===option.reasoningEffort || (!effort && !i) ? 0 : -1}
                title={option.description} onclick={()=>{if (option.reasoningEffort!==effort) void configure({effort:option.reasoningEffort})}}>
                <span class="z-fill">{effortLabel(option.reasoningEffort)}</span>
                {#if effort===option.reasoningEffort}<Check size={14}/>
                {:else if option.reasoningEffort===model?.defaultReasoningEffort}<small>Default</small>{/if}
              </button>
            {:else}
              <p>No effort levels</p>
            {/each}
          </div>
        </div>
      </div>
      <footer>
        {#if speeds.length>1 || serviceTier!==standardTier}
          <div class="segments" role="radiogroup" aria-label="Speed">
            {#each speeds as speed}
              <button role="radio" aria-checked={speed.value===serviceTier} title={speed.detail}
                onclick={()=>{if(speed.value!==serviceTier)void configure({serviceTier:speed.value})}}>
                {#if speed.value!==standardTier}<Zap size={12} fill="currentColor"/>{/if}{speed.label}
              </button>
            {/each}
          </div>
        {/if}
        <button class="scope" aria-label={'Permissions: '+selected.label} aria-expanded={access} id={id+'-access'}
          disabled={taskLocked} onclick={()=>{access=!access;if(access)void focusChecked('-permissions')}}>
          <ModeIcon size={14}/>{selected.label}<ChevronUp size={12}/>
        </button>
      </footer>
      {#if access}
        <div class="nested">{@render permissions()}</div>
      {/if}
    </div>
  </Flyout>
{/if}

<style>
  button,label,header,footer,.segments { display:flex; align-items:center; gap:8px; min-width:0 }
  button { border-radius:4px; font-weight:400 }
  button:enabled:is(:hover,[aria-expanded=true],.active,:focus-visible) { background:color-mix(in srgb,var(--text) 9%,transparent);color:var(--text) }
  button:focus-visible { outline-offset:-2px }
  button :global(svg) { flex:none }
  .trigger { min-width:52px; height:28px; gap:6px; padding:0 8px; border:1px solid transparent; border-radius:var(--control-radius,8px); white-space:nowrap; font-size:14px; font-weight:500; color:color-mix(in srgb,var(--text) 80%,transparent) }
  .trigger .effort,.scope,kbd,small,header,label,p,.options button :global(svg:first-child),.permissions { color:var(--muted) }
  .effort { margin-left:-2px }
  .trigger:is(:hover,[aria-expanded=true]) .effort,.current { color:var(--text) }
  .chip { padding-left:6px; flex:none; min-width:auto }
  .settings { display:flex; flex-direction:column; position:relative; max-height:var(--available,90dvh); font-size:14px; line-height:20px; background:color-mix(in srgb,var(--panel) 40%,transparent) }
  .columns { display:grid; grid-template-columns:minmax(0,1fr) 192px; height:346px; min-height:0 }
  .models,.side { display:flex; flex-direction:column; min-height:0; min-width:0 }
  .side { border-left:1px solid var(--line) }
  header,label { flex:none; height:33px; margin:9px 12px 1px; border-bottom:1px solid var(--line); padding-bottom:6px }
  header span,kbd,.scope { margin-left:auto }
  input { flex:1; min-width:0; outline:none; background:none; border:0; padding:0; color:var(--text); font:inherit }
  input::placeholder { color:var(--muted) }
  .options { display:flex; flex-direction:column; gap:2px; padding:10px 8px 6px; overflow:auto; overscroll-behavior:contain }
  .options button,p { flex:none; height:32px; text-align:start; padding:0 8px; margin:0 }
  kbd,small,.scope,.permissions,footer { font-size:12px; line-height:16px }
  footer { flex:none; flex-wrap:wrap; border-top:1px solid var(--line); padding:8px 12px }
  .scope { border-radius:6px; padding:0 8px; height:28px; gap:6px }
  .segments { border-radius:8px; padding:2px; gap:0; background:color-mix(in srgb,var(--input,var(--edge)) 40%,transparent) }
  .segments button { padding:0 8px; height:24px; border-radius:0; justify-content:center; gap:4px; color:var(--muted) }
  .segments button:first-child { border-radius:6px 0 0 6px }
  .segments button:last-child { border-radius:0 6px 6px 0 }
  .segments [aria-checked=true] { background:color-mix(in srgb,var(--input,var(--edge)) 72%,transparent); color:var(--text) }
  .nested { position:absolute; bottom:46px; right:12px; background:var(--raised); border-radius:10px; border:1px solid var(--line); box-shadow:0 8px 24px #0002; max-width:calc(100% - 24px); max-height:calc(100% - 46px); overflow:auto }
  .permissions { width:288px; max-width:100%; display:grid; gap:6px; padding:6px 8px }
  .permissions strong { font-weight:500 }
  .permissions button { flex:1 }
  .permissions span { font-size:14px; line-height:20px }
  .permissions small { display:block; margin-top:2px; min-height:32px }
  @container (width < 500px) { .chip span { display:none } }
  @container (width < 300px) { .trigger .effort { display:none } }
  @media (width < 640px) {
    .columns { grid-template-columns:1fr; grid-template-rows:minmax(0,224px) minmax(0,256px); height:480px }
    .side { border-left:0; border-top:1px solid var(--line) }
  }
</style>
