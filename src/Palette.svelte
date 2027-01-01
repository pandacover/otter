<script lang="ts">
  import { tick } from 'svelte'
  import {
    ArrowDown, ArrowLeft, ArrowUp, Bot, ChevronRight, Copy, Ellipsis, FileDiff,
    FolderPlus, MessageSquare, MessageSquareDashed, PanelLeft, Search, Settings, SquarePen, Terminal,
  } from 'lucide-svelte'
  import Modal from './Modal.svelte'
  import ProjectArt from './ProjectArt.svelte'
  import { call } from './bridge'
  import { captions, reason, threadLabel, type Hit, type Project, type Snapshot, type Thread } from './session'

  type Command = {name:string;key?:string;run:()=>void}
  type Item = {
    group:string
    title:string
    icon:typeof Search
    key?:string
    description?:string
    excerpt?:string
    project?:Project
    submenu?:boolean
    run:()=>void
  }
  let { data, commands, close, choose, open, active, projectsOnly=false }: {
    data:Snapshot
    commands:Command[]
    close:()=>void
    choose:(id:string)=>void
    open:(id:string,seq?:number)=>void
    active?:string
    projectsOnly?:boolean
  } = $props()
  let input = $state('')
  let projectView = $state(false)
  let parentInput = $state('')
  let field:HTMLInputElement
  let list:HTMLDivElement
  let selected = $state(0)
  let hits = $state.raw<Hit[]>([])
  let error = $state('')
  let pending = $state(false)
  const submenu = $derived(projectView || projectsOnly)
  const actionsOnly = $derived(!submenu && input.startsWith('>'))
  const query = $derived((actionsOnly?input.slice(1):input).trim())
  const normalized = $derived(query.toLowerCase())
  const projects = $derived(new Map(data.projects.map(p=>[p.id,p])))
  const current = $derived(projects.get(data.threads.find(t=>t.id===(active??data.activeId))?.projectId??''))
  const recent = $derived(data.threads.filter(t=>!t.archived).sort((a,b)=>b.updated-a.updated))
  function score(label:string) {
    const text=label.toLowerCase()
    if(!normalized || text===normalized) return 0
    if(text.startsWith(normalized)) return 1
    if(text.includes(normalized)) return 2
    if(normalized.split(/\s+/).every(word=>text.includes(word))) return 3
    return Infinity
  }
  function matched(items:Item[]) {
    return items.filter(item=>isFinite(score(item.title))).sort((a,b)=>score(a.title)-score(b.title))
  }
  function enterProjects() {
    parentInput=input
    input=''
    projectView=true
    field.focus()
  }
  function back() {
    if(projectsOnly) return close()
    input=parentInput
    projectView=false
    field.focus()
  }
  function actionItem(c:Command):Item {
    const item:Item = {group:'Actions',title:c.name,key:c.key,icon:ChevronRight,run:c.run}
    if (c.name===captions.projects || c.name==='Add project') return {...item,title:'Add project',icon:FolderPlus}
    if (c.name===captions.settings || c.name==='Open settings') return {...item,title:'Open settings',icon:Settings}
    if (c.name===captions.sidebar) return {...item,icon:PanelLeft}
    if (c.name===captions.next) return {...item,title:'Next thread',icon:ArrowDown}
    if (c.name===captions.prev) return {...item,title:'Previous thread',icon:ArrowUp}
    if (/without a project|^No project$/i.test(c.name)) return {...item,title:'New thread without a project',key:c.key??'Ctrl+Alt+N',icon:MessageSquareDashed}
    if (/^Manage |Thread actions/.test(c.name)) return {...item,title:'Thread actions',icon:Ellipsis}
    if (/^Copy/.test(c.name)) return {...item,icon:Copy}
    if (/subagents/i.test(c.name)) return {...item,title:'Show subagents',icon:Bot}
    if (/changes/i.test(c.name)) return {...item,title:'Show changes',icon:FileDiff}
    if (/terminal/i.test(c.name)) return {...item,icon:Terminal}
    return item
  }
  const actions = $derived.by(()=>{
    const items:Item[]=[]
    if(data.projects.length) {
      const create=commands.find(c=>c.name===captions.newTask)
      if(current) items.push({group:'Actions',title:'New thread in '+current.name,icon:SquarePen,
        key:'Ctrl+Shift+N',run:()=>current && choose(current.id)})
      items.push({group:'Actions',title:'New thread in...',key:create?.key,icon:SquarePen,submenu:true,run:enterProjects})
    }
    for (const c of commands) {
      if(c.name===captions.newTask || (c.key && data.threads.some(t=>t.title===c.name && !c.key?.includes('+')))) continue
      items.push(actionItem(c))
    }
    return items
  })
  function threadItem(t:Thread,hit?:Hit):Item {
    const project=projects.get(t.projectId)
    return {group:query?'Threads':'Recent Threads',title:threadLabel(t),description:project?.name,
      project,icon:MessageSquare,excerpt:hit?.text,run:()=>open(t.id,hit?.seq)}
  }
  const entries = $derived.by(()=>{
    const projectItems=matched(data.projects.map(p=>({group:'Projects',title:p.name,
      icon:SquarePen,project:p,description:p.cwd,run:()=>choose(p.id)})))
    if (submenu) return projectItems
    const available=matched(actions)
    if(actionsOnly) return available
    if(!query) return [...available,...recent.slice(0,12).map(t=>threadItem(t))]
    const threads=matched(data.threads.map(t=>threadItem(t)))
    const found=new Set<string>()
    for(const hit of hits) {
      const thread=data.threads.find(t=>t.id===hit.threadId)
      if(!thread || found.has(thread.id) || isFinite(score(threadLabel(thread)))) continue
      found.add(thread.id)
      threads.push(threadItem(thread,hit))
    }
    return [available,threads,projectItems].filter(group=>group.length)
      .sort((a,b)=>score(a[0].title)-score(b[0].title)).flat()
  })
  $effect(()=>{
    const q=query
    const searchMessages=!submenu&&!actionsOnly&&!!q
    selected=0
    hits=[]
    error=''
    pending=searchMessages
    if(list) list.scrollTop=0
    if(!searchMessages) return
    let stale=false
    const timer=setTimeout(()=>{
      void call<Hit[]>('session','search',{query:q})
        .then(result=>{if(!stale)hits=result})
        .catch(err=>{if(!stale)error=reason(err)})
        .finally(()=>{if(!stale)pending=false})
    },120)
    return ()=>{stale=true;clearTimeout(timer)}
  })
  function pick(index:number) {
    const item=entries[index]
    if(!item) return
    if(item.submenu) return item.run()
    close()
    void tick().then(()=>item.run())
  }
  function keydown(e:KeyboardEvent) {
    if(e.isComposing) return
    if(submenu && (e.key==='Escape' || (e.key==='Backspace' && !input))) {
      e.stopPropagation()
      e.preventDefault()
      return back()
    }
    const n=entries.length
    if(!n) return
    if(e.key==='Enter') {
      e.preventDefault()
      return pick(selected)
    }
    if(e.key!=='ArrowUp'&&e.key!=='ArrowDown') return
    e.preventDefault()
    selected=(selected+(e.key==='ArrowUp'?-1:1)+n)%n
    list.querySelectorAll('button')[selected]?.scrollIntoView?.({block:'nearest'})
  }
</script>
<Modal title="Command palette" {close} width={576} plain>
  <div class="palette">
    <div class="input">
      {#if submenu}<button aria-label="Back" onclick={back}><ArrowLeft size={16}/></button>{:else}<Search size={16}/>{/if}
      <input data-testid="search-input" data-focus bind:this={field} bind:value={input} onkeydown={keydown}
        role="combobox" aria-label="Command palette" aria-expanded="true" aria-controls="palette-results" aria-autocomplete="list"
        aria-activedescendant={entries[selected]?'command-'+selected:undefined}
        placeholder={submenu?'Search...':'Search commands, projects, and threads...'}/>
    </div>
    <div class="list" id="palette-results" role="listbox" bind:this={list} data-testid="search-results" data-query={query}>
      {#each entries as item,i}
        {#if entries[i-1]?.group!==item.group}<div class="heading">{item.group}</div>{/if}
        <button id={'command-'+i} role="option" aria-selected={selected===i} tabindex="-1"
          onpointermove={()=>selected=i} onpointerdown={e=>e.preventDefault()} onclick={()=>pick(i)}>
          {#if item.project}<ProjectArt name={item.project.name} cwd={item.project.cwd}/>{:else}<item.icon size={16}/>{/if}
          <span class="text">
            <span class="line"><span class="z-clip" dir="auto">{item.title}</span>
              {#if item.description}<small class="z-clip" dir="auto">{item.description}</small>{/if}
            </span>
            {#if item.excerpt}<small class="excerpt z-clip">{item.excerpt}</small>{/if}
          </span>
          {#if item.key}<kbd>{item.key}</kbd>{/if}
          {#if item.submenu}<ChevronRight size={16}/>{/if}
        </button>
      {:else}
        <p>{pending?'Searching thread messages…':actionsOnly?'No matching actions.':'No matching commands, projects, or threads.'}</p>
      {/each}
      {#if error}<p role="alert">{error}</p>{/if}
    </div>
    <footer>
      <span><kbd><ArrowUp size={12}/></kbd><kbd><ArrowDown size={12}/></kbd> Navigate</span>
      <span><kbd>Enter</kbd> Select</span>
      {#if submenu}<span><kbd>Backspace</kbd> Back</span>{/if}
      <span><kbd>Esc</kbd> {submenu?'Back':'Close'}</span>
      {#if pending && entries.length}<small>Searching messages…</small>{/if}
    </footer>
  </div>
</Modal>
<style>
  :global(dialog:has(.palette)) {margin:max(min(25vh,90vh - 26.25rem),10vh,var(--bar,0px) + .5rem) auto auto;border-radius:1rem}
  .palette {max-height:min(26.25rem,80dvh);display:flex;flex-direction:column;font-size:.875rem;line-height:1.25rem}
  .input,button,footer,footer span,kbd,.line {display:flex;align-items:center}
  .input {gap:.625rem;flex:none;padding:.375rem 1rem;color:var(--muted)}
  input {min-width:0;flex:1;border:0;background:transparent;font:inherit;color:var(--text);height:2.25rem;outline:none}
  .list {min-height:0;overflow:auto;padding:.5rem;scroll-padding:.5rem}
  .heading {padding:.25rem .5rem;font-size:.75rem;font-weight:500;color:var(--muted)}
  button+.heading {margin-top:.375rem}
  .list button {width:100%;padding:.375rem .5rem;gap:.5rem;text-align:left;border-radius:.375rem;font-size:inherit}
  .list button :global(svg),small,footer,p {color:var(--muted)}
  .list button[aria-selected=true] {background:color-mix(in srgb,var(--text) 7%,transparent);color:var(--text)}
  .text {flex:1;min-width:0}
  .line {gap:.5rem}
  small {font-size:.75rem;font-weight:400}
  .line small {max-width:45%;flex:none;opacity:.75}
  .excerpt {display:block}
  footer {border-top:1px solid var(--line);background:color-mix(in srgb,var(--text) 2.5%,transparent);font-size:.75rem;flex-wrap:wrap;gap:.375rem .75rem;flex:none;padding:.625rem 1rem;font-weight:500}
  footer span {gap:.25rem}
  footer small {margin-left:auto}
  kbd {height:1.25rem;min-width:1.25rem;justify-content:center;padding:0 .25rem;border:0;background:color-mix(in srgb,var(--text) 8%,transparent);color:var(--text);font:inherit;font-size:.6875rem;border-radius:.25rem}
  p {text-align:center;padding:2.5rem 0;margin:0}
  p[role=alert] {color:var(--danger)}
  @media(max-width:639px){:global(dialog:has(.palette)){margin-top:max(4vh,var(--bar,0px) + .5rem)}}
</style>
