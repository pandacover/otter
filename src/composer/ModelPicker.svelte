<script lang="ts">
  import { tick } from 'svelte'
  import { Check, ChevronDown, Search, ShieldCheck } from 'lucide-svelte'
  import Star from 'lucide-svelte/icons/star'
  import Plus from 'lucide-svelte/icons/plus'
  import Minus from 'lucide-svelte/icons/minus'
  import Flyout from '../Flyout.svelte'
  import { permissionLabel, permissionMode, permissionOptions } from '../permissions'
  import type { Identity, Model, Permission, Thread } from '../session'

  let { thread, models, model, saved, effort, identity, permissionLock, disabled, locked, taskLocked, configure, favoriteModels = $bindable() }: {
    thread: Thread
    models: Model[]
    favoriteModels: string[]
    model?: Model
    saved: string
    effort: string
    identity?: Pick<Identity, 'permissionBlocks' | 'planAvailable'>
    permissionLock?: string
    disabled: boolean
    locked: boolean
    taskLocked: boolean
    configure: (change:{model?:string; effort?:string|null; plan?:boolean; permission?:Permission}) => Promise<void>
  } = $props()

  const id = $props.id()
  const title = $derived(model?.displayName || model?.model || saved || 'Model')
  const efforts = $derived(model?.supportedReasoningEfforts ?? [])
  const permission = $derived(permissionLabel(thread))
  const choices = $derived(permissionOptions(identity,permissionLock))
  const rows = $derived(Math.max(3, Math.min(8, Math.max(models.length, efforts.length))))
  let anchor = $state<HTMLButtonElement>()
  let open = $state(false)
  let access = $state(false)
  let query = $state('')
  let active = $state(-1)
  let favoritesOnly = $state(false)
  const favorite = $derived(model && favoriteModels.includes(model.model))
  const favoriteAction = $derived(favorite ? 'Remove '+title+' from favorites' : 'Add '+title+' to favorites')
  const filtered = $derived(models.filter(m => (!favoritesOnly || favoriteModels.includes(m.model)) &&
    (m.displayName+' '+m.model).toLowerCase().includes(query.trim().toLowerCase())))

  function toggleFavorite() {
    if (!model) return
    const key = model.model
    favoriteModels = favorite ? favoriteModels.filter(m=>m!==key) : [...favoriteModels,key]
    active = -1
  }
  function filterModels(favorites:boolean) {
    favoritesOnly = favorites
    query = ''
    highlight(filtered.findIndex(m=>m.model===model?.model))
  }
  async function togglePermissions() {
    access = !access
    await tick()
    if (access) {
      const list = document.getElementById(id+'-permissions')
      const selected = list?.querySelector<HTMLButtonElement>('[aria-selected=true]:enabled')
      const target = selected ?? list?.querySelector<HTMLButtonElement>('button:enabled')
      target?.focus()
    }
  }

  function highlight(index:number) {
    active = index
    void tick().then(()=>document.getElementById(id+'-'+index)?.scrollIntoView?.({block:'nearest'}))
  }
  function expand() {
    if (disabled || locked) return
    access = false
    open = true
    filterModels(false)
  }
  function select(choice?:Model) {
    if (!choice || locked || disabled) return
    access = false
    if (choice.model !== model?.model) void configure({model:choice.model, effort:choice.defaultReasoningEffort || null})
  }
  function keys(e:KeyboardEvent) {
    if (e.isComposing || e.altKey || e.metaKey) return
    if (e.ctrlKey && /^[1-9]$/.test(e.key)) {
      select(filtered[Number(e.key)-1])
    } else if (e.ctrlKey) return
    else if (e.target instanceof HTMLInputElement) {
      const n = filtered.length
      if (!n) return
      if (e.key==='ArrowDown') highlight((active+1)%n)
      else if (e.key==='ArrowUp') highlight(active <= 0 ? n-1 : active-1)
      else if (e.key==='Enter') select(filtered[Math.max(0,active)])
      else return
    } else if (e.target instanceof HTMLButtonElement && ['ArrowDown','ArrowUp','ArrowLeft','ArrowRight','Home','End'].includes(e.key)) {
      const group = e.target.closest('[role=listbox]')
      if (!group) return
      const options = [...group.querySelectorAll<HTMLButtonElement>('button:enabled')]
      const step = ['ArrowUp','ArrowLeft'].includes(e.key) ? -1 : 1
      const index = e.key==='Home' ? 0 : e.key==='End' ? options.length-1 : (options.indexOf(e.target)+step+options.length)%options.length
      options[index]?.focus()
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

<button type="button" class="trigger z-flex" bind:this={anchor} aria-label="Model" aria-expanded={open}
  aria-describedby={id+'-summary'} title={[title,effort,thread.plan?'Plan':'Build',permission].filter(Boolean).join(' · ')}
  disabled={disabled || locked && !open} onclick={()=>open ? open=false : expand()}
  onkeydown={e=>{if (e.key==='ArrowDown'||e.key==='ArrowUp') { e.preventDefault(); expand() }}}>
  {@render openAI(16)}<span class="z-clip">{title}</span>
  {#if effort}<span class="effort">{effort}</span>{/if}
  {#if thread.plan}<span class="plan">Plan</span>{/if}
  <span class="summary z-clip">{permission}</span>
  <ChevronDown size={13}/>
</button>
<span hidden id={id+'-summary'}>{title} {effort} {thread.plan?'Plan':'Build'} {permission}</span>
{#if open && anchor && !disabled}
  <Flyout {anchor} label="Model and task settings" form flush width={610} close={()=>open=false}>
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Delegate navigation from the search field and listbox buttons.) -->
    <div class={['settings',{access}]} style:--rows={rows} role="group" aria-label="Configuration" onkeydown={keys}>
      <div class="rail">
        <button aria-label="Favorite models" title="Favorite models" aria-pressed={favoritesOnly} onclick={()=>filterModels(true)}>
          <Star size={18} fill="currentColor"/>
        </button>
        <button aria-label="All models" title="All models" aria-pressed={!favoritesOnly} onclick={()=>filterModels(false)}>
          {@render openAI(19)}
        </button>
        <button aria-label={favoriteAction} title={favoriteAction} disabled={!model} onclick={toggleFavorite}>
          {#if favorite}<Minus size={18}/>{:else}<Plus size={18}/>{/if}
        </button>
      </div>
      <div class="models">
        <label class="z-flex">
          <Search size={16}/>
          <input data-focus role="combobox" aria-label="Search models" placeholder="Search models…" autocomplete="off" spellcheck="false"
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
            <p>{!models.length?'Connect Codex to load models':favoritesOnly && !query?'Use + to add the current model to favorites.':'No matching models'}</p>
          {/each}
        </div>
      </div>
      <div class="side">
        <header class="z-flex">{access?'Permissions':'Reasoning'}{#if !access}<span class="z-clip">{title}</span>{/if}</header>
        {#if access}
          <div class="options" role="listbox" aria-label="Permissions" id={id+'-permissions'}>
            {#each choices as choice,i}
              <button role="option" aria-selected={permissionMode(thread)===choice.value} aria-label={choice.label}
                aria-describedby={id+'-access-'+i} disabled={choice.disabled || taskLocked}
                onclick={()=>{
                  if (choice.value!==permissionMode(thread)) void configure({permission:choice.value})
                  access=false
                  document.getElementById(id+'-access')?.focus()
                }}>
                <span class="z-fill">{choice.label}<small id={id+'-access-'+i}>{choice.detail}</small></span>
                {#if permissionMode(thread)===choice.value}<Check size={15}/>{/if}
              </button>
            {/each}
          </div>
        {:else}
          <div class="options" role="listbox" aria-label="Reasoning effort">
            {#each efforts as option}
              <button role="option" aria-label={option.reasoningEffort} aria-selected={effort===option.reasoningEffort}
                title={option.description} onclick={()=>{if (option.reasoningEffort!==effort) void configure({effort:option.reasoningEffort})}}>
                <span class="effort z-fill">{option.reasoningEffort}</span>
                {#if option.reasoningEffort===model?.defaultReasoningEffort}<small>Default</small>{/if}
                {#if effort===option.reasoningEffort}<Check size={15}/>{/if}
              </button>
            {:else}
              <p>{model?'Uses model defaults':'Select a model'}</p>
            {/each}
          </div>
        {/if}
      </div>
      <footer class="z-flex">
        <div class="modes z-flex" role="listbox" aria-label="Task mode" aria-orientation="horizontal">
          {#each ['Build','Plan'] as label}
            {const plan = $derived(label==='Plan')}
            <button role="option" aria-selected={!!thread.plan===plan} disabled={taskLocked || (plan && !identity?.planAvailable)}
              title={plan ? identity?.planAvailable ? 'Propose steps before implementation' : 'Plan mode is unavailable' : 'Work on your request with the selected permissions'}
              onclick={()=>{if (plan!==!!thread.plan) void configure({plan})}}>{label}</button>
          {/each}
        </div>
        <button class="scope" aria-label="Permission scope" aria-expanded={access} id={id+'-access'}
          title={permissionLock || (taskLocked?'Permissions are locked for this task':'Permissions for this task')}
          disabled={taskLocked} onclick={togglePermissions}>
          <ShieldCheck size={15}/>{permission}<ChevronDown size={13}/>
        </button>
      </footer>
    </div>
  </Flyout>
{/if}

<style>
  button {display:flex;align-items:center;gap:8px;border-radius:6px;padding:6px 9px;font-weight:500;min-width:0}
  button:enabled:is(:hover,[aria-expanded=true],.active) {background:var(--hover);color:var(--text)}
  button:focus-visible {outline-offset:-2px}
  .trigger {max-width:100%;gap:6px;padding:5px 7px;white-space:nowrap;font-size:13px}
  .trigger .effort,.scope,kbd,small,header,label,p,.models button :global(svg:first-child) {color:var(--muted)}
  .plan {color:var(--accent)}
  .effort {text-transform:capitalize}
  .summary {color:var(--muted);padding-left:8px;border-left:1px solid var(--edge);margin-left:2px}
  .settings {display:grid;grid-template-columns:46px minmax(0,1fr) 207px;grid-template-rows:minmax(0,1fr) auto;height:min(110px + var(--rows)*35px,var(--available,62dvh));font-size:14px;font-weight:400}
  .settings.access {grid-template-columns:46px minmax(0,1fr) 280px;height:min(448px,var(--available,62dvh))}
  .rail {display:flex;flex-direction:column;align-items:center;gap:3px;padding:5px 0;border-right:1px solid var(--line)}
  .rail button {position:relative;width:36px;min-height:34px;justify-content:center;color:var(--muted)}
  .rail button:last-child {margin-top:auto}
  .rail button[aria-pressed=true] {color:var(--text)}
  .rail button[aria-pressed=true]::after {content:'';position:absolute;right:-2px;top:7px;bottom:7px;width:3px;background:var(--action);border-radius:2px}
  .models,.side {min-height:0;display:flex;flex-direction:column;padding-inline:9px}
  .side {border-left:1px solid var(--line)}
  header,label {flex:none;height:43px;margin:0 5px;border-bottom:1px solid var(--line)}
  header span {margin-left:auto;font-size:12px}
  label:focus-within {border-color:var(--accent)}
  input {flex:1;min-width:0;outline:none;background:none;border:0;padding:0;color:var(--text)}
  input::placeholder {color:var(--muted)}
  .options {padding-block:7px;overflow:auto;overscroll-behavior:none;scroll-padding-block:7px}
  .options button {width:100%;min-height:35px;text-align:left}
  .options button[aria-selected=true] {font-weight:600}
  kbd,.scope {margin-left:auto}
  small,p {font-size:12px;font-weight:400}
  p {margin:8px}
  .access small {display:block;margin-top:2px;line-height:1.4}
  footer {grid-column:1/-1;border-top:1px solid var(--line);padding:8px 12px;font-size:13px}
  .modes {padding:2px;gap:1px;background:var(--hover);border-radius:7px}
  .modes button {padding:4px 10px;color:var(--muted)}
  .modes [aria-selected=true] {background:color-mix(in srgb,var(--raised) 93%,var(--text));color:var(--text);box-shadow:var(--lift)}
  .scope[aria-expanded=false] :global(svg:last-child) {transform:rotate(180deg)}
  @container (max-width:580px) { .summary {display:none} }
  @container (max-width:380px) { .trigger .effort {display:none} }
</style>
