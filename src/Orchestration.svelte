<script lang="ts">
  import {
    ArrowUpRight, Check, ChevronRight, CircleAlert, CircleDashed, CircleStop,
    GitBranch, Network, Pause, Play, Plus, RefreshCw, Send, Unlink
  } from 'lucide-svelte'
  import Modal from './Modal.svelte'
  import Picker from './Picker.svelte'
  import { call, on } from './bridge'
  import { labels, reason, threadLabel, type Thread, type SessionEvent } from './session'

  type Job = {
    id:string; threadId:string; title:string; brief:string; after:string[]; paths:string[]
    status:string; runId?:string; permission:string; updated:number; issue?:string
    summary?:string; artifacts?:string[]; blockers?:string[]
  }
  type Board = {paused:boolean; jobs:Job[]; linked:string[]; parentId?:string}
  let { thread, threads, openTask }:{
    thread:Thread; threads:Thread[]; openTask:(id:string)=>void
  } = $props()

  let visible=$state(false), page=$state<'tasks'|'access'|'create'>('tasks')
  let report=$state.raw<Board>(), pending=$state(false), loading=$state(false)
  let error=$state(''), fetchError=$state(''), target=$state('')
  let title=$state(''), brief=$state(''), paths=$state(''), write=$state(false), after=$state<string[]>([])
  let steering=$state<Record<string,string>>({})
  let lastIntent='', requestId='', revision=0
  const current=$derived(thread.id)
  const locked=$derived(pending || !!thread.archived)
  const canEdit=$derived(!thread.plan && !thread.readOnly && !thread.permissionLocked)
  const files=$derived(write && canEdit ? [...new Set(paths.split(/\r?\n/).map(p=>p.trim()).filter(Boolean))] : [])
  const jobs=$derived(report?.jobs ?? [])
  const linked=$derived(report?.linked ?? [])
  const names=$derived(new Map(jobs.map(j=>[j.id,j.title])))
  const byId=$derived(new Map(threads.map(t=>[t.id,t])))
  const peers=$derived(threads.filter(t=>t.projectId===thread.projectId && t.id!==current && !t.archived &&
    t.cwd===thread.cwd && !t.placeholder && !linked.includes(t.id)))
  const allowed=$derived(peers.find(t=>t.id===target))
  const running=$derived(jobs.filter(j=>j.status==='running').length)
  const queued=$derived(jobs.filter(j=>j.status==='pending').length)
  const blockers=$derived(jobs.filter(j=>['blocked','failed','needsReview'].includes(j.status)).length)
  const writers=$derived(thread.writers?.filter(w=>w.paths.length || w.commandActive) ?? [])
  const parent=$derived(byId.get(report?.parentId || thread.parentId || ''))
  const date=new Intl.DateTimeFormat(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'})

  function request(action:string, data:Record<string,unknown>={}){
    return call<Board>('session','orchestration',{threadId:current,action,...data})
  }

  // Coalesce events during reads. A snapshot taken before an action cannot
  // overwrite its response, even if it completes after a close and reopen.
  let dirty=false
  async function refresh(){
    if(!visible)return
    if(loading || pending){ dirty=true; return }
    dirty=false
    loading=true
    const ticket=++revision
    try {
      const next=await request('list')
      if(ticket===revision){ report=next; fetchError='' }
    } catch(e) {
      if(ticket===revision)fetchError=reason(e)
    } finally {
      if(ticket===revision){ loading=false; if(dirty)void refresh() }
    }
  }

  $effect(()=>{
    if(!visible)return
    let disposed=false, timer:ReturnType<typeof setTimeout>|undefined
    const stop=on<SessionEvent>('session',event=>{
      if(disposed || event.kind!=='changed' || timer)return
      timer=setTimeout(()=>{ timer=undefined; void refresh() },120)
    })
    void stop.then(()=>{
      if(!disposed)void refresh()
    }).catch(e=>{
      if(!disposed){ error=reason(e); void refresh() }
    })
    return ()=>{
      disposed=true
      clearTimeout(timer)
      void stop.then(off=>off(),()=>{})
      revision++
      loading=dirty=false
    }
  })

  function close(){
    if(pending)return
    visible=false
    report=undefined
    target=error=fetchError=''
    page='tasks'
  }
  function visit(id:string){
    if(pending)return
    close()
    openTask(id)
  }

  async function act(action:string, data:Record<string,unknown>={}){
    if(pending)return
    pending=true
    error=''
    revision++
    loading=false
    try {
      report=await request(action,data)
      if(action==='delegate'){
        title=brief=paths=lastIntent=''
        write=false
        after=[]
        page='tasks'
      }
      if(action==='link')target=''
    } catch(e){
      error=reason(e)
      dirty=true
    } finally {
      pending=false
      if(dirty)void refresh()
    }
  }

  async function steer(job:Job, turnId:string){
    const text=steering[turnId]?.trim()
    if(!text || pending)return
    pending=true
    error=''
    try {
      await call('session','send',{threadId:job.threadId,mode:'steer',text,turnId,
        operationId:crypto.randomUUID(),attachments:[]})
      delete steering[turnId]
    } catch(e){
      error=reason(e)
    } finally {
      pending=false
      if(dirty)void refresh()
    }
  }

  function delegate(){
    const data={title:title.trim(),brief:brief.trim(),after,paths:files,readOnly:!canEdit || !write}
    const intent=JSON.stringify(data)
    if(intent!==lastIntent){ lastIntent=intent; requestId=crypto.randomUUID() }
    void act('delegate',{...data,requestId})
  }
</script>

<button class="z-icon" title="Thread orchestration" aria-label="Thread orchestration"
  aria-haspopup="dialog" aria-expanded={visible} onclick={()=>visible=true}>
  <Network size={16}/>
</button>
{#if visible}
  <Modal title="Thread orchestration" {close} width={680}>
    <div class="board">
      <div class="z-flex">
        <GitBranch size={15}/>
        <strong class="z-fill z-clip">{threadLabel(thread)}</strong>
        {#if parent}
          <button class="z-btn" disabled={pending} title={threadLabel(parent)} onclick={()=>parent && visit(parent.id)}>Parent<ArrowUpRight size={14}/></button>
        {/if}
        <button class="z-icon" aria-label="Refresh tasks" disabled={loading || pending} onclick={()=>void refresh()}><RefreshCw size={15}/></button>
      </div>
      {#if report}
        <nav class="z-flex" aria-label="Orchestration views">
          <button aria-pressed={page==='tasks'} disabled={pending} onclick={()=>{page='tasks';error=''}}>Tasks <span>{jobs.length}</span></button>
          <button aria-pressed={page==='access'} disabled={pending} onclick={()=>{page='access';error=''}}>Access <span>{linked.length}</span></button>
          <div class="z-fill"></div>
          {#if page!=='create'}
            <button class="z-primary" disabled={locked} onclick={()=>{page='create';error=''}}><Plus size={15}/>New specialist</button>
          {/if}
        </nav>
      {/if}
      {#if error || fetchError}<p class="z-danger" role="alert">{error || fetchError}</p>{/if}
      {#if !report}
        {#if loading}<p role="status">Loading tasks…</p>{/if}
      {:else if page==='tasks'}
        <div class="z-flex">
          <span class="z-mute z-fill" role="status">
            {report.paused?'Dispatch paused · ':''}{running} running · {queued} queued{blockers?' · '+blockers+' need attention':''}
          </span>
          <button class="z-btn" disabled={pending} title="Running tasks continue when dispatch is paused"
            onclick={()=>void act(report?.paused?'resume':'pause')}>
            {#if report.paused}<Play size={14}/>Resume{:else}<Pause size={14}/>Pause dispatch{/if}
          </button>
        </div>
        {#if writers.length}
          <details class="writers">
            <summary><ChevronRight size={14}/>{writers.length} active {writers.length===1?'writer':'writers'} in this checkout</summary>
            {#each writers as w (w.id)}
              <p>{w.title}{w.commandActive?' · Command running':''}</p>
              {#if w.paths.length}<code>{w.paths.join('\n')}</code>{/if}
            {/each}
          </details>
        {/if}
        <div class="jobs">
          {#each jobs as job (job.id)}
            {const child=$derived(byId.get(job.threadId))}
            {const active=$derived(job.status==='running' && child?.runId===job.runId)}
            {const turn=$derived(active && child?.status==='running' ? child.turnId : undefined)}
            {const issue=$derived(['failed','blocked','needsReview'].includes(job.status))}
            <details>
              <summary>
                <ChevronRight size={14}/>
                <div class="z-fill">
                  <strong>{job.title}</strong>
                  <small>{job.after.length?'After '+job.after.map(id=>names.get(id) || 'Unavailable task').join(' · '):'Independent'}
                    · {job.permission==='readOnly'?'Read only':'Writable'}</small>
                </div>
                <span class={['z-flex','status',{'z-danger':issue,working:job.status==='running'}]}>
                  {#if job.status==='completed'}<Check size={14}/>
                  {:else if issue}<CircleAlert size={14}/>
                  {:else if job.status==='stopped'}<CircleStop size={14}/>
                  {:else}<CircleDashed size={14}/>{/if}
                  {active && child ? labels[child.status] || 'Running' : job.status==='pending'?'Queued':job.status==='needsReview'?'Needs review':job.status}
                </span>
              </summary>
              <div class="detail">
                <p>{job.brief}</p>
                {#if job.paths.length}<strong>Planned files</strong><code>{job.paths.join('\n')}</code>{/if}
                {#if job.issue}<p class="z-danger">{job.issue}</p>{/if}
                {#if job.summary}<strong>Handoff</strong><p>{job.summary}</p>{/if}
                {#if job.artifacts?.length}<strong>Artifacts</strong><code>{job.artifacts.join('\n')}</code>{/if}
                {#if job.blockers?.length}<strong>Blockers</strong><p>{job.blockers.join('\n')}</p>{/if}
                {#if turn}
                  <div class="z-flex">
                    <input class="z-field z-fill" aria-label={'Steer '+job.title} placeholder="Send guidance to this running turn…"
                      value={steering[turn] ?? ''} disabled={locked} oninput={e=>{if(turn)steering[turn]=e.currentTarget.value}}/>
                    <button class="z-btn" disabled={locked || !steering[turn]?.trim()} onclick={()=>turn && steer(job,turn)}>Steer</button>
                  </div>
                {/if}
                <div class="z-flex">
                  <small class="z-fill">{date.format(job.updated)}</small>
                  {#if job.status==='pending'}
                    <button class="z-btn" disabled={pending} onclick={()=>void act('cancel',{jobId:job.id})}>Cancel task</button>
                  {/if}
                  <button class="z-btn" disabled={pending || !child} onclick={()=>visit(job.threadId)}>
                    Open thread<ArrowUpRight size={14}/>
                  </button>
                </div>
              </div>
            </details>
          {:else}
            <p class="empty">Create a specialist to delegate work. Independent tasks can run in parallel. Choose prerequisites to pass completed work to the next specialist.</p>
          {/each}
        </div>
      {:else if page==='access'}
        <p>Grant access to let this agent read another conversation, send tasks and steer active turns. Only link trusted tasks in this workspace. Revoking access cancels queued delegations. Running work continues.</p>
        <div class="z-flex">
          <div class="z-fill">
            <Picker label="Thread to link" searchable placeholder={peers.length?'Choose a thread…':'No other threads available'}
              value={target} options={peers.map(t=>({value:t.id,label:threadLabel(t)}))} onchange={v=>target=v} disabled={locked}/>
          </div>
          <button class="z-btn" disabled={locked || !allowed} onclick={()=>void act('link',{targetId:target})}>Grant access</button>
        </div>
        {#each linked as id (id)}
          {const peer=$derived(byId.get(id))}
          <div class="z-flex">
            <strong class="z-fill z-clip">{peer?threadLabel(peer):'Unavailable thread'}</strong>
            <button class="z-btn" disabled={pending} onclick={()=>void act('unlink',{targetId:id})}><Unlink size={14}/>Revoke</button>
          </div>
        {/each}
      {:else}
        <label>Task title
          <input class="z-field" maxlength="100" placeholder="Review the animation export" bind:value={title} disabled={pending}/>
        </label>
        <label>Specialist brief
          <textarea class="z-field" rows="4" maxlength="8000" placeholder="Describe the objective and what to report back…" bind:value={brief} disabled={pending}></textarea>
        </label>
        <label class="z-flex">
          <input type="checkbox" checked={write && canEdit} disabled={pending || !canEdit}
            onchange={e=>write=e.currentTarget.checked}/>
          Allow edits{canEdit?'':' · Parent task is restricted'}
        </label>
        {#if write && canEdit}
          <label>Planned files · one relative path per line
            <textarea class="z-field" rows="2" placeholder="src/example.ts" spellcheck="false" bind:value={paths} disabled={pending}></textarea>
          </label>
          <small>{files.length} / 16 files · Use concrete paths so Zero can check for conflicts.</small>
        {/if}
        {#if jobs.length}
          <fieldset>
            <legend>Wait for handoffs · {after.length} selected</legend>
            {#each jobs as job (job.id)}
              <label class="z-flex">
                <input type="checkbox" bind:group={after} value={job.id}
                  disabled={pending || !after.includes(job.id) && (after.length>=16 || !linked.includes(job.threadId) || !['pending','running','completed'].includes(job.status))}/>
                <span class="z-fill">{job.title}</span>
                <small>{job.status}</small>
              </label>
            {/each}
          </fieldset>
        {/if}
        <div class="z-flex">
          <small class="z-fill">{report.paused?'Dispatch paused':after.length?'Runs after selected tasks succeed':'Runs when a slot is available'}</small>
          <button class="z-primary" disabled={locked || !title.trim() || !brief.trim() || (write && canEdit && (!files.length || files.length>16))}
            onclick={delegate}><Send size={14}/>{pending?'Adding…':'Delegate'}</button>
        </div>
      {/if}
    </div>
  </Modal>
{/if}

<style>
  .board,.detail,label:not(.z-flex){display:grid;grid-template-columns:minmax(0,1fr);gap:12px;user-select:text;overflow-wrap:anywhere;font-size:13px}
  nav{border-bottom:1px solid var(--line);margin-bottom:2px;gap:18px}
  nav [aria-pressed]{font-weight:540;color:var(--muted);padding:10px 0;border-bottom:2px solid transparent}
  nav [aria-pressed=true]{color:var(--text);border-color:var(--accent)}
  nav span{background:var(--hover);padding:1px 5px;border-radius:5px;margin-left:3px;font-size:12px}
  .jobs{max-height:54dvh;overflow:auto;overscroll-behavior:contain}
  .empty{padding:30px 14%;color:var(--muted);text-align:center;line-height:1.6}
  summary{display:flex;align-items:center;gap:9px;cursor:pointer;list-style:none;padding:12px 6px;border-radius:6px}
  summary:hover{background:var(--hover)}
  summary:focus-visible{outline-offset:-2px}
  details[open]>summary>:global(svg){transform:rotate(90deg)}
  details+details{border-top:1px solid var(--line)}
  strong{font-weight:580}
  small{display:block;color:var(--muted);font-size:12px}
  strong+small{margin-top:3px}
  .status{text-transform:capitalize;font-size:12px;gap:4px}
  .working{color:var(--accent)}
  .detail{padding:0 6px 15px 29px;gap:7px}
  .writers{background:var(--hover);border-radius:7px}
  .writers summary{padding:8px}
  .writers :is(code,p){margin:0 12px 8px 30px}
  p,code{margin:0;white-space:pre-wrap;line-height:1.55}
  code{display:block;font:12px/1.55 var(--mono);color:var(--muted)}
  label:not(.z-flex){gap:5px}
  input[type=checkbox]{accent-color:var(--accent);margin:0}
  textarea{resize:vertical}
  fieldset{margin:0;padding:0 8px 5px;border:1px solid var(--line);border-radius:8px;max-height:170px;overflow:auto;min-width:0}
  legend{padding:0 6px;color:var(--muted)}
  fieldset label{padding:5px}
</style>
