<script module lang="ts">
  type Tab = 'Changes' | 'Files' | 'Git' | 'Worktrees' | 'PRs'
  type Mode = 'file' | 'turn' | 'staged' | 'unstaged'
  type Target = { path: string; mode: Mode; id?: number }
  type View = Target & { text: string; revision: string; head: string }
  type Note = Target & { revision: string; range: string; body: string; head: string; threadId: string }
  type Position = {
    tab: Tab
    target?: Target
    folder: string
    top: number
    notes: Note[]
    id?: number
    observed: boolean
  }
  const positions = new Map<string, Position>()
</script>

<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import {
    ArrowLeft,
    ArrowUp,
    Check,
    ChevronRight,
    Copy,
    ExternalLink,
    FileText,
    Folder,
    FolderOpen,
    GitBranch,
    GitPullRequest,
    MessageSquarePlus,
    RefreshCw,
    Search,
    X
  } from 'lucide-svelte'
  import { call, on } from './bridge'

  let {
    cwd,
    threadId,
    busy,
    compose,
    notify,
    openWorkspace
  }: {
    cwd: string
    threadId: string
    busy: boolean
    compose: (text: string) => void
    notify: (text: string) => void
    openWorkspace?: (path: string) => void
  } = $props()

  interface Change {
    path: string
    from?: string
    staged: string
    unstaged: string
    reason?: string
    kind?: string
  }
  type Status = { branch: string; head: string; changes: Change[] }
  type History = { id: number; started: string; complete: boolean }
  type Turn = {
    initial: Change[]
    rows: Change[]
    head: string
    excluded: number
    gaps: Record<string, string>
    complete: boolean
  }
  type Entry = { name: string; path: string; folder: boolean; size: number; link: boolean }
  type Listing = { entries: Entry[]; skipped: number; truncated: boolean }
  type Tree = { path: string; branch: string; base: string; ready: boolean }
  type PR = {
    number: number
    title: string
    url: string
    baseRefName: string
    reviewDecision: string
    isDraft: boolean
    mergeable: string
  }
  type Action = 'stage' | 'unstage' | 'commit' | 'restore' | 'worktree' | 'remove' | 'push' | 'pr'
  type Meta = Record<string, unknown>
  type Preview = {
    token?: string
    head?: string
    path?: string
    branch?: string
    newBranch?: string
    base?: string
    paths?: string[]
    message?: string
    diff?: string
    url?: string
    title?: string
    body?: string
    remote?: string
  }
  const tabs: Tab[] = ['Changes', 'Files', 'Git', 'Worktrees', 'PRs']
  const labels: Record<Action, string> = {
    stage: 'Stage file',
    unstage: 'Unstage file',
    commit: 'Commit staged changes',
    restore: 'Restore file',
    worktree: 'Create worktree',
    remove: 'Remove worktree',
    push: 'Push branch',
    pr: 'Create pull request'
  }
  const descriptions: Record<string, string> = {
    M: 'Modified',
    A: 'Added',
    D: 'Deleted',
    R: 'Renamed',
    C: 'Copied',
    U: 'Unmerged',
    T: 'Type changed',
    '?': 'Untracked'
  }
  function changeLabel(row: Change, mode: Mode | 'initial') {
    if (mode === 'initial')
      return [
        row.staged && 'Staged ' + (descriptions[row.staged] ?? row.staged),
        row.unstaged && 'Unstaged ' + (descriptions[row.unstaged] ?? row.unstaged)
      ]
        .filter(Boolean)
        .join(' · ')
    const flag = mode === 'turn' ? row.kind : mode === 'staged' ? row.staged : row.unstaged
    return flag ? (descriptions[flag] ?? flag) : ''
  }
  let tab = $state<Tab>('Changes')
  let status = $state<Status>()
  let turns = $state<History[]>([])
  let turn = $state<Turn>()
  let observed = $state(false)
  let id = $state<number>()
  let folder = $state(''),
    filter = $state('')
  let listing = $state<Listing>()
  let view = $state<View>()
  let selected = $state<Target>()
  let notes = $state<Note[]>([])
  let first = $state<number>(),
    last = $state<number>()
  let comment = $state('')
  let trees = $state<Tree[]>([])
  let prs = $state<PR[]>([])
  let message = $state(''),
    branch = $state(''),
    base = $state('HEAD'),
    title = $state(''),
    body = $state(''),
    targetBase = $state('main')
  let confirm = $state<{ op: Action; args: Meta; data: Preview }>()
  let error = $state(''),
    pending = $state(false),
    writing = $state(false)
  let scroll = $state<HTMLDivElement>()
  let serial = 0
  let ready = false
  let timer: ReturnType<typeof setTimeout>
  let staged = $derived(status?.changes.filter((x) => x.staged) ?? [])
  let unstaged = $derived(status?.changes.filter((x) => x.unstaged) ?? [])
  let locked = $derived(pending || writing || busy)
  let key = $derived(JSON.stringify([cwd, threadId]))
  let d = $derived(confirm?.data ?? {})
  let selectedPath = $derived(selected?.path ?? '')
  const short = (s?: string) => s?.slice(0, 9) || 'unborn'
  const basename = (s: string) => s.split('/').at(-1) ?? s
  const parent = (s: string) => s.split('/').slice(0, -1).join('/')
  const request = <T,>(action: string, p: Meta = {}) => call<T>('git', action, { ...p, cwd, threadId })

  function save(k: string) {
    positions.set(k, {
      tab,
      folder,
      id,
      observed,
      top: scroll?.scrollTop ?? 0,
      target: selected,
      notes: $state.snapshot(notes)
    })
  }
  $effect(() => {
    const k = key
    untrack(() => {
      const prior = positions.get(k)
      tab = prior?.tab ?? 'Changes'
      selected = prior?.target
      notes = prior?.notes ?? []
      folder = prior?.folder ?? ''
      id = prior?.id
      observed = prior?.observed ?? false
      filter = message = branch = title = body = ''
      base = 'HEAD'
      targetBase = 'main'
      status = listing = view = turn = confirm = undefined
      turns = []
      trees = []
      prs = []
      ready = true
      void load(prior?.top ?? 0)
    })
    return () => {
      save(k)
      ready = false
      serial++
      clearTimeout(timer)
    }
  })
  onMount(() => {
    const unsubscribe = on<{ cwd: string; action: string }>('git', (event) => {
      if (!ready || event.cwd !== cwd || confirm || writing || selected) return
      if (event.action === 'after') id = undefined
      void load(scroll?.scrollTop)
    })
    return () => {
      void unsubscribe.then((stop) => stop()).catch(() => {})
    }
  })
  async function load(top = 0) {
    clearTimeout(timer)
    const seq = ++serial
    pending = true
    error = ''
    comment = ''
    first = last = undefined
    const target = selected
    try {
      if (target) {
        const result = await request<View>(target.mode === 'file' ? 'read' : 'diff', target)
        if (seq === serial) view = { ...target, ...result }
      } else if (tab === 'Files') {
        const data = await request<Listing>('files', { path: folder, filter })
        if (seq === serial) listing = data
      } else {
        const data = await request<Status>('status')
        if (seq !== serial) return
        status = data
        if (tab === 'Changes') {
          const history = await request<History[]>('history')
          if (seq !== serial) return
          turns = history
          if (!turns.some((x) => x.id === id)) id = turns[0]?.id
          if (observed && id) {
            const result = await request<Turn>('turn', { id })
            if (seq === serial) turn = result
          } else turn = undefined
        } else if (tab === 'Worktrees') {
          const result = await request<Tree[]>('worktrees')
          if (seq === serial) trees = result
        } else if (tab === 'PRs') {
          const result = await request<PR[]>('prs')
          if (seq === serial) prs = result
        }
      }
    } catch (e) {
      if (seq === serial) {
        error = String(e)
        view = undefined
        if (!target) {
          status = undefined
          listing = undefined
          turn = undefined
          trees = []
          prs = []
        }
      }
    } finally {
      if (seq === serial) {
        pending = false
        await tick()
        if (scroll && seq === serial) scroll.scrollTop = top
      }
    }
  }
  function navigate(next: Tab, target?: Target) {
    if (writing) return
    tab = next
    confirm = undefined
    selected = target
    view = undefined
    void load()
  }
  function browse(path: string) {
    folder = path
    filter = ''
    navigate('Files')
  }
  function search() {
    clearTimeout(timer)
    timer = setTimeout(() => void load(), 180)
  }
  async function copy(value: string) {
    try {
      await navigator.clipboard.writeText(value)
      notify('Copied to clipboard')
    } catch {
      error = 'Clipboard access denied. Select the path and copy it manually.'
    }
  }
  async function external(path: string, action: string) {
    try {
      await request(action, { path })
    } catch (e) {
      error = String(e)
    }
  }
  async function review(op: Action, args: Meta) {
    const seq = ++serial
    pending = true
    error = ''
    try {
      const data = op === 'remove' ? (args as Preview) : await request<Preview>(op + 'Preview', args)
      if (seq === serial) {
        confirm = { op, args, data }
        if (scroll) scroll.scrollTop = 0
      }
    } catch (e) {
      if (seq === serial) error = String(e)
    } finally {
      if (seq === serial) pending = false
    }
  }
  async function execute() {
    if (!confirm || locked) return
    writing = true
    error = ''
    const { op, args, data } = confirm
    const k = key
    try {
      const result = await request<{ path?: string; recovery?: string; url?: string }>(op, {
        ...args,
        token: data.token
      })
      notify(
        result.recovery
          ? 'Restored. Recovery copy at ' + result.recovery
          : (result.url ??
              {
                stage: 'File staged',
                unstage: 'File unstaged',
                commit: 'Changes committed',
                worktree: 'Worktree created',
                remove: 'Worktree removed. Branch retained.',
                push: 'Branch pushed',
                pr: 'Pull request created',
                restore: 'File restored'
              }[op])
      )
      if (k !== key) return
      if (op === 'commit') message = ''
      if (op === 'worktree') branch = ''
      if (op === 'pr') title = body = ''
      navigateAfterWrite()
    } catch (e) {
      if (k === key) {
        error = String(e)
        confirm = undefined
      }
    } finally {
      writing = false
    }
  }
  function navigateAfterWrite() {
    confirm = undefined
    selected = undefined
    view = undefined
    void load()
  }
  function linesOf(text: string, file: boolean) {
    let before = 0,
      after = 0
    return text
      .split('\n')
      .slice(0, 3000)
      .map((line, i) => {
        let code = line.replace(/\r$/, '')
        let kind = '',
          label = ''
        const hunk = code.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/)
        if (file) label = String(i + 1)
        else if (hunk) {
          before = +hunk[1]
          after = +hunk[2]
          kind = 'hunk'
        } else if (after || before) {
          if (code.startsWith('+')) {
            kind = 'add'
            label = String(after++)
          } else if (code.startsWith('-')) {
            kind = 'del'
            label = '−' + before++
          } else if (code.startsWith(' ')) {
            before++
            label = String(after++)
          }
        }
        return { code, kind, label }
      })
  }
  let lines = $derived(linesOf(view?.text ?? '', view?.mode === 'file'))
  let from = $derived(Math.min(first ?? 0, last ?? 0)),
    to = $derived(Math.max(first ?? 0, last ?? 0))
  let range = $derived((lines[from]?.label ?? '') + (to === from ? '' : '…' + lines[to]?.label))
  function annotate(i: number, shift: boolean) {
    if (!shift || first === undefined) first = i
    last = i
  }
  function addNote() {
    if (!view || first === undefined || !comment.trim()) return
    const { path, mode, revision, head, id } = view
    notes.push({ path, mode, revision, head, id, threadId, range, body: comment.trim() })
    comment = ''
    first = last = undefined
  }
  async function bundle() {
    const k = key
    pending = true
    error = ''
    try {
      const { stale } = await request<{ stale: string[] }>('validate', {
        comments: $state.snapshot(notes)
      })
      if (k !== key) return
      if (stale.length) {
        error = 'Review changed files again before sending. Remove stale comments for ' + stale.join(', ')
        return
      }
      compose(
        'Please address these review comments. Negative line numbers refer to the old side of the diff.\n\n' +
          notes
            .map(
              (n) =>
                n.path +
                ' lines ' +
                n.range +
                ' (' +
                n.mode +
                (n.id ? ', checkpoint ' + n.id : '') +
                ', ' +
                (n.head || 'file') +
                ', view ' +
                n.revision +
                ')\n' +
                n.body
            )
            .join('\n\n')
      )
      notes = []
    } catch (e) {
      if (k === key) error = String(e)
    } finally {
      if (k === key) pending = false
    }
  }
</script>

{#snippet fileTools(path:string)}
  <button class="z-icon" title="Copy full path" aria-label="Copy full path" onclick={()=>copy(cwd.replace(/[\\/]$/,'')+'\\'+path.replaceAll('/','\\'))}><Copy size={14}/></button>
  <button class="z-icon" title="Reveal in Explorer" aria-label="Reveal in Explorer" onclick={()=>external(path,'reveal')}><FolderOpen size={15}/></button>
  <button class="z-icon" title="Open in Notepad" aria-label="Open in Notepad" onclick={()=>external(path,'open')}><ExternalLink size={15}/></button>
{/snippet}

{#snippet changes(label:string,rows:Change[],mode:Mode|'initial')}
  {#if rows.length}
    <h3>{label}<span>{rows.length}</span></h3>
    {#each rows as row}
      <div class="row">
        <button class={['z-row','z-fill',{historical:mode==='initial'}]} disabled={mode==='initial'} title={row.path+' · '+changeLabel(row,mode)}
          onclick={()=>{if(mode!=='initial')navigate(tab,{mode,path:row.path,id:mode==='turn'?id:undefined})}}>
          <span class="z-fill entry"><span class="z-clip">{basename(row.path)}</span>
            {#if row.from||parent(row.path)}<small class="z-clip">{row.from?'From '+row.from:parent(row.path)}</small>{/if}
          </span>
          <code aria-label={changeLabel(row,mode)} class={{deleted:(row.kind||row.unstaged||row.staged)==='D'}}>{mode==='initial'?row.staged+' '+row.unstaged:mode==='turn'?row.kind:mode==='staged'?row.staged:row.unstaged}</code>
        </button>
        {#if tab==='Git'&&!row.from}
          <button class="mini" disabled={locked} onclick={()=>review(mode==='staged'?'unstage':'stage',{path:row.path})}>{mode==='staged'?'Unstage':'Stage'}</button>
        {:else if mode==='turn'&&!row.reason}
          <button class="mini" disabled={locked} onclick={()=>review('restore',{path:row.path,id})}>Restore</button>
        {/if}
      </div>
      {#if row.reason}<small class="reason">{row.reason}</small>{/if}
    {/each}
  {/if}
{/snippet}

<section class="git-panel" aria-label="Workspace review">
  <nav aria-label="Review sections">
    {#each tabs as name}
      <button class={{current:tab===name}} aria-pressed={tab===name} disabled={writing} onclick={()=>navigate(name)}>{name}</button>
    {/each}
    <button class="z-icon refresh" aria-label="Refresh" disabled={pending||writing} onclick={()=>{confirm=undefined;void load(scroll?.scrollTop)}}><RefreshCw size={14}/></button>
  </nav>
  {#if pending||writing}<div role="status" class="progress">{writing?'Applying change…':'Reading workspace…'}</div>{/if}
  {#if error}<div role="alert">{error}</div>{/if}
  <div class="scroll" bind:this={scroll} aria-busy={pending||writing}>
  {#if confirm}
    <div class="pad stack">
      <h2>{labels[confirm.op]}</h2>
      <div class="revision"><GitBranch size={15}/>{d.branch||'Detached'} {d.head?short(d.head):''}</div>
      {#if d.newBranch}<strong>{d.newBranch}</strong>{/if}
      {#if d.path}<code>{d.path}</code>{/if}
      {#if d.url}<code>{d.url}</code>{/if}
      {#if d.base}<div>Base <code>{d.base}</code></div>{/if}
      {#if d.remote!==undefined}<div>{d.remote?'Remote revision '+d.remote:'Create remote branch'} → {d.head}</div>{/if}
      {#if d.title||d.message}<strong>{d.title||d.message}</strong>{/if}
      {#if d.body}<p>{d.body}</p>{/if}
      {#if d.paths}<h3>All staged files<span>{d.paths.length}</span></h3>{#each d.paths as path}<code>{path}</code>{/each}{/if}
      {#if confirm.op==='restore'}<p>Replace this file with its starting bytes. A recovery copy will be saved. This cannot undo commands, commits or external actions.</p>
      {:else if confirm.op==='remove'}<p>Remove this clean checkout and keep its branch.</p>
      {:else if confirm.op==='worktree'}<p>Uncommitted edits stay in the original folder.</p>
      {:else if confirm.op==='commit'}<p>This includes every staged file. Git hooks may run.</p>{/if}
      {#if d.diff!==undefined}<pre>{d.diff||'No text difference'}</pre>{/if}
      <div class="actions">
        <button class="z-btn" disabled={writing} onclick={()=>confirm=undefined}>Cancel</button>
        <button class="z-primary" disabled={locked} onclick={execute}>{labels[confirm.op]}</button>
      </div>
    </div>
  {:else if selected}
    <div class="sticky">
      <div class="row">
        <button class="z-icon" aria-label="Go back" onclick={()=>navigate(tab)}><ArrowLeft size={16}/></button>
        <strong class="z-fill z-clip" title={selectedPath}>{basename(selectedPath)}</strong>
        {@render fileTools(selectedPath)}
      </div>
      <small>{selected.mode} {view?.head?' · '+short(view.head):''} {parent(selectedPath)?' · '+parent(selectedPath):''}</small>
    </div>
    {#if view}
      <div class="hint">Select a line number to comment. Shift-click to extend.</div>
      <div class="source">
        {#each lines as line,i}
          <div class={['line',line.kind,{marked:first!==undefined&&i>=from&&i<=to}]}>
            <button aria-label={'Comment on line '+line.label} title="Click a line number, then Shift-click to extend" disabled={!line.label} onclick={e=>annotate(i,e.shiftKey)}>{line.label}</button>
            <span>{line.code||' '}</span>
          </div>
        {/each}
      </div>
      {#if lines.length>=3000}<p class="pad">Showing the first 3,000 lines. Open externally for the complete file.</p>{/if}
      {#if !view.text}<p class="pad">No text to display.</p>{/if}
    {/if}
  {:else if tab==='Files'}
    <div class="pad stack">
      <label class="search"><Search size={15}/><input aria-label="Find files" placeholder="Find files by name" bind:value={filter} oninput={search}/></label>
      <div class="row">
        <button class="z-icon" aria-label="Parent folder" disabled={!folder} onclick={()=>browse(parent(folder))}><ArrowUp size={15}/></button>
        <button class="mini z-clip" title={cwd} onclick={()=>browse('')}>{folder||cwd}</button>
      </div>
    </div>
    {#each listing?.entries??[] as file}
      <div class="row">
        <button class="z-row z-fill" title={file.path} disabled={file.link} onclick={()=>file.folder?browse(file.path):navigate('Files',{path:file.path,mode:'file'})}>
          {#if file.folder}<Folder size={15}/>{:else}<FileText size={15}/>{/if}
          <span class="z-fill z-clip">{filter?file.path:file.name}</span>
          {#if file.link}<small>Linked</small>{:else if file.folder}<ChevronRight size={13}/>{:else}<small>{Math.ceil(file.size/1024)} KB</small>{/if}
        </button>
      </div>
    {:else}
      {#if listing&&!pending}<p class="pad">{filter?'No matching names.':'This folder is empty.'}</p>{/if}
    {/each}
    {#if listing?.truncated||listing?.skipped}<p class="pad">Partial listing. Open a subfolder to narrow the results.</p>{/if}
  {:else if status}
    <div class="pad">
      <div class="revision"><GitBranch size={15}/><strong class="z-fill z-clip">{status.branch||'Detached HEAD'}</strong><code>{short(status.head)}</code></div>
    </div>
    {#if tab==='Changes'}
      <div class="switch">
        <button class={{chosen:!observed}} onclick={()=>{observed=false;void load()}}>Working tree</button>
        <button class={{chosen:observed}} onclick={()=>{observed=true;void load()}}>Turn history</button>
      </div>
      {#if observed}
        <div class="pad stack">
          {#if turns.length}
            <select class="z-field" aria-label="Turn checkpoint" bind:value={id} onchange={()=>{turn=undefined;void tick().then(()=>load())}}>
              {#each turns as item}<option value={item.id}>{new Date(item.started).toLocaleString()} {item.complete?'':'· Incomplete'}</option>{/each}
            </select>
            <p>Observed edits may include other writers. Ignored files and detected secrets are excluded.</p>
            {#if turn?.excluded}
              <details><summary>{turn.excluded} paths outside coverage</summary>
                {#each Object.entries(turn.gaps) as [name,reason]}<p>{name} · {reason}</p>{/each}
              </details>
            {/if}
          {:else}<p>No checkpoints yet. Turn history starts with the next task in this repository.</p>{/if}
        </div>
        {#if turn}
          {@render changes('Observed during turn',turn.rows,'turn')}
          {#if !turn.complete}<p class="pad">End checkpoint unavailable. Restore is disabled.</p>
          {:else if !turn.rows.length}<p class="pad">No changes in captured files.</p>{/if}
          {@render changes('Already changed at '+short(turn.head),turn.initial,'initial')}
        {/if}
      {/if}
    {/if}
    {#if tab==='Git'||(tab==='Changes'&&!observed)}
      {@render changes('Staged',staged,'staged')}
      {@render changes('Unstaged',unstaged,'unstaged')}
      {#if !status.changes.length}
        <div class="clean"><Check size={19}/><strong>Working tree clean</strong><p>Tracked files match the current revision.</p></div>
      {/if}
    {/if}
    {#if tab==='Git'}
      <div class="pad stack">
        <textarea class="z-field" rows="3" aria-label="Commit message" placeholder="Describe the staged changes" bind:value={message}></textarea>
        <div class="actions">
          <button class="z-btn" disabled={locked||!status.head} onclick={()=>review('push',{})}>Review push</button>
          <button class="z-primary" disabled={locked||!staged.length||!message.trim()} onclick={()=>review('commit',{message})}>Review commit</button>
        </div>
      </div>
    {:else if tab==='Worktrees'}
      <div class="pad stack">
        <h2>Isolate a task</h2>
        <p>Start at a committed revision. Uncommitted edits stay here.</p>
        <label>New branch<input class="z-field" placeholder="feature/branch" bind:value={branch}/></label>
        <label>Base revision<input class="z-field" bind:value={base}/></label>
        <button class="z-primary" disabled={locked||!branch.trim()||!base.trim()} onclick={()=>review('worktree',{branch,base})}>Review destination</button>
      </div>
      {#each trees as tree}
        <div class="pad stack item">
          <strong>{tree.branch}</strong>
          <code>{tree.path}</code>
          <small>{tree.ready?'Base '+short(tree.base):'Incomplete creation. Inspect manually.'}</small>
          {#if tree.ready}
            <div class="actions">
              <button class="mini z-danger" disabled={locked} onclick={()=>review('remove',{...tree})}>Remove</button>
              {#if openWorkspace}<button class="z-btn" onclick={()=>openWorkspace?.(tree.path)}>Open workspace</button>{/if}
            </div>
          {/if}
        </div>
      {/each}
    {:else if tab==='PRs'}
      {#each prs as pr}
        <div class="pad stack item">
          <div class="row"><GitPullRequest size={16}/><strong>#{pr.number} {pr.title}</strong></div>
          <small>{pr.isDraft?'Draft':'Open'} → {pr.baseRefName} · {pr.reviewDecision||pr.mergeable}</small>
          <button class="z-btn" onclick={()=>copy(pr.url)}>Copy pull request URL</button>
        </div>
      {:else}
        <div class="pad stack">
          <h2>Open a pull request</h2>
          <p>Push this branch first. Uses your signed-in GitHub CLI account.</p>
          <label>Base branch<input class="z-field" bind:value={targetBase}/></label>
          <label>Title<input class="z-field" bind:value={title}/></label>
          <label>Description<textarea class="z-field" rows="5" bind:value={body}></textarea></label>
          <button class="z-primary" disabled={locked||!title.trim()||!targetBase.trim()} onclick={()=>review('pr',{title,body,base:targetBase})}>Review pull request</button>
        </div>
      {/each}
    {/if}
  {/if}
  </div>
  {#if first!==undefined&&view&&!confirm}
    <div class="foot stack">
      <div class="row"><strong class="z-fill">Lines {range}</strong><button aria-label="Cancel comment" class="z-icon" onclick={()=>{first=last=undefined;comment=''}}><X size={15}/></button></div>
      <textarea class="z-field" rows="2" aria-label="Review comment" placeholder="What should change here?" bind:value={comment}></textarea>
      <button class="z-btn" disabled={!comment.trim()||notes.length>=32||pending} onclick={addNote}><MessageSquarePlus size={15}/>Add comment</button>
    </div>
  {/if}
  {#if notes.length&&!confirm}
    <div class="foot stack">
      <details><summary>{notes.length} review {notes.length===1?'comment':'comments'}</summary>
        {#each notes as n,i}<div class="row"><p class="z-fill">{n.path} · {n.range}<br/>{n.body}</p><button class="z-icon" disabled={pending} aria-label="Remove comment" onclick={()=>notes.splice(i,1)}><X size={14}/></button></div>{/each}
      </details>
      <button class="z-primary" disabled={locked} onclick={bundle}>Check files and add to draft</button>
    </div>
  {/if}
</section>
<style>
  .git-panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    color: var(--text);
    font-size: 13px;
    overflow-wrap: anywhere;
    background: var(--panel);
  }
  nav,
  .row,
  .revision,
  .actions,
  .switch,
  .search {
    display: flex;
    align-items: center;
    min-width: 0;
  }
  nav {
    padding: 0 8px;
    gap: 2px;
    flex-wrap: wrap;
    border-bottom: 1px solid var(--line);
  }
  nav button:not(.refresh) {
    position: relative;
    padding: 12px 6px;
    color: var(--muted);
    font-weight: 500;
    font-size: 12px;
  }
  nav button.current,
  nav button:hover {
    color: var(--text);
  }
  nav button.current:after {
    content: '';
    position: absolute;
    inset: auto 5px -1px;
    height: 2px;
    background: var(--accent);
    border-radius: 2px;
  }
  .refresh {
    margin-left: auto;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    scrollbar-gutter: stable;
  }
  .progress,
  [role='alert'] {
    padding: 8px 14px;
    font-size: 12px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  [role='alert'] {
    max-height: 27%;
    overflow: auto;
    color: var(--danger);
    background: color-mix(in srgb, var(--danger) 8%, transparent);
    white-space: pre-wrap;
    user-select: text;
  }
  .pad,
  .foot {
    padding: 14px 16px;
  }
  .stack,
  .entry,
  label,
  .clean {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .stack {
    gap: 11px;
    animation: z-in 0.15s ease;
  }
  .foot,
  .item {
    border-top: 1px solid var(--line);
  }
  .foot {
    background: var(--bg);
    max-height: 38%;
    overflow: auto;
  }
  .row {
    gap: 4px;
    margin: 0 6px;
  }
  .stack .row {
    margin: 0;
  }
  .entry {
    align-items: stretch;
    gap: 1px;
  }
  .historical:disabled {
    opacity: 1;
    user-select: text;
  }
  .hint {
    font-size: 11.5px;
    color: var(--muted);
    background: var(--bg);
    padding: 10px 14px 4px;
  }
  label {
    gap: 5px;
    font-weight: 500;
    font-size: 12px;
  }
  input,
  textarea,
  select {
    width: 100%;
    font-weight: 400;
  }
  textarea {
    resize: vertical;
    min-height: 52px;
  }
  .search {
    flex-direction: row;
    background: var(--bg);
    border: 1px solid var(--line);
    padding: 8px 10px;
    border-radius: 9px;
    gap: 8px;
    color: var(--muted);
  }
  .search input {
    outline: none;
    border: none;
    min-width: 0;
    background: transparent;
    color: var(--text);
    font-size: 13px;
  }
  .search:focus-within {
    border-color: var(--accent);
  }
  .actions {
    justify-content: flex-end;
    gap: 8px;
    flex-wrap: wrap;
  }
  .revision {
    gap: 8px;
    user-select: text;
  }
  .revision code,
  small,
  p,
  h3,
  summary {
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
  }
  p {
    margin: 0;
    white-space: pre-wrap;
    line-height: 1.55;
  }
  small {
    font-size: 11.5px;
  }
  summary {
    cursor: pointer;
  }
  summary:hover {
    color: var(--text);
  }
  .reason {
    display: block;
    margin: 0 16px 7px;
  }
  h2 {
    font: 600 18px/1.3 var(--display);
    letter-spacing: -0.4px;
    margin: 0;
  }
  h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    margin: 16px 16px 5px;
  }
  h3 span {
    font: 11px var(--mono);
  }
  strong {
    font-weight: 600;
  }
  .clean {
    align-items: center;
    gap: 7px;
    margin: 34px 12px;
    text-align: center;
  }
  .clean :global(svg) {
    color: var(--accent);
  }
  .mini,
  .switch button {
    font-size: 12px;
    border-radius: 6px;
    padding: 5px 9px;
    color: var(--muted);
  }
  .mini:enabled:hover,
  .switch button:hover {
    background: var(--hover);
    color: var(--text);
  }
  .mini.z-danger,
  .deleted {
    color: var(--danger);
  }
  .switch {
    margin: 0 14px;
    padding: 3px;
    gap: 3px;
    border-radius: 9px;
    background: var(--hover);
  }
  .switch button {
    flex: 1;
  }
  .switch button.chosen {
    color: var(--text);
    background: var(--raised);
    box-shadow: 0 1px 3px #0001;
  }
  code,
  pre,
  .source {
    font: 12px/1.65 var(--mono);
    user-select: text;
    tab-size: 2;
  }
  code {
    color: var(--accent);
  }
  pre {
    margin: 0;
    background: var(--bg);
    padding: 12px;
    overflow: auto;
    border-radius: 8px;
  }
  .sticky {
    position: sticky;
    top: 0;
    z-index: 2;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
    padding: 5px 0 9px;
  }
  .sticky small {
    display: block;
    margin: 0 15px;
  }
  .source {
    overflow-x: auto;
    min-height: 100%;
    background: var(--bg);
    padding: 6px 0;
  }
  .line {
    display: flex;
    min-width: 100%;
    width: max-content;
    white-space: pre;
  }
  .line button {
    position: sticky;
    left: 0;
    width: 52px;
    padding-right: 9px;
    text-align: right;
    color: var(--muted);
    background: var(--panel);
    margin-right: 9px;
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .line button:enabled:hover,
  .line.marked button {
    background: var(--accent);
    color: var(--bg);
  }
  .line.add {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
  }
  .line.del {
    background: color-mix(in srgb, var(--danger) 9%, transparent);
  }
  .line.hunk {
    color: var(--muted);
    background: var(--hover);
  }
  .line.marked {
    box-shadow: inset 0 0 0 100px color-mix(in srgb, var(--accent) 13%, transparent);
  }
  button:enabled:active {
    transform: translateY(1px);
  }
  @media (prefers-reduced-motion: reduce) {
    button:enabled:active {
      transform: none;
    }
  }
</style>
