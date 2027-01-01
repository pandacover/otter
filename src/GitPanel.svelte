<script module lang="ts">
  type Tab = 'Changes' | 'Files' | 'Git' | 'Worktrees' | 'PRs'
  type Mode = 'file' | 'turn' | 'live' | 'staged' | 'unstaged' | 'commit' | 'branch'
  type Scope = 'work' | 'turn' | 'branch' | 'commit'
  type Target = { path: string; mode: Mode; id?: number; line?:number; index?:number; expectedRevision?:string; liveHash?:string; baseId?:string; headId?:string }
  type View = Target & { text: string; revision: string; head: string }
  type Note = Target & { revision: string; range: string; body: string; head: string; threadId: string }
  type Position = {
    tab: Tab
    target?: Target
    folder: string
    top: number
    notes: Note[]
    id?: number
    scope: Scope
    reference: string
    baseRef: string
    collapsed: string[]
    folders: string[]
  }
  const positions = new Map<string, Position>()

  function stored(key: string) {
    try { return localStorage.getItem(key) } catch { return null }
  }
  function remember(key: string, value: string) {
    try { localStorage.setItem(key,value) } catch { /* session only */ }
  }
  function defaultScope(): Scope {
    const value = stored('t3code.diffDefaultScope')
    return value === 'work' || value === 'turn' ? value : 'branch'
  }
  const diffSession = $state({ ignoreWhitespace:true })
</script>

<script lang="ts">
  import Patch, { isTestChangedFile } from './Patch.svelte'
  import FileMenu from './FileMenu.svelte'
  import Flyout from './Flyout.svelte'
  import Picker from './Picker.svelte'
  import { onMount, tick, untrack } from 'svelte'
  import {
    ArrowLeft, ArrowRight, ArrowUp, ChevronDown, ChevronRight, ChevronsDownUp, ChevronsUpDown,
    Columns2, Ellipsis, FileText, FlaskConicalOff, Folder, FolderTree, GitBranch, GitCommitHorizontal,
    GitPullRequest, MessageSquarePlus, Pilcrow, RefreshCw, Rows3, Search, TextWrap, X
  } from 'lucide-svelte'
  import { call, on } from './bridge'

  let {
    cwd,
    checkpoint,
    threadId,
    busy,
    compose,
    notify,
    openWorkspace
  }: {
    cwd: string
    checkpoint?: {threadId:string; cwd:string; id?:number; file?:{path:string; line?:number}; reference?:string}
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
    liveHash?: string
    kind?: string
  }
  type Status = { branch: string; head: string; changes: Change[] }
  type History = { id: number; started: string; complete: boolean }
  type Turn = { rows: Change[]; complete: boolean }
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
  type Action = 'stage' | 'unstage' | 'commit' | 'worktree' | 'remove' | 'push' | 'pr'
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
  const labels: Record<Action, string> = {
    stage: 'Stage file',
    unstage: 'Unstage file',
    commit: 'Commit',
    worktree: 'Create worktree',
    remove: 'Remove worktree',
    push: 'Push',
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

  type DiffMode = Exclude<Mode,'file'>
  type Item = { target: Target & {mode: DiffMode}; key: string; label: string; test: boolean }
  type FolderNode = { children: Map<string,FolderNode>; files: Item[] }
  function treeFor(items: Item[]) {
    function node(): FolderNode { return {children:new Map(), files:[]} }
    const root = node()
    for (const item of items) {
      let current = root
      for (const segment of item.target.path.split('/').slice(0,-1)) {
        if (!current.children.has(segment)) current.children.set(segment,node())
        current = current.children.get(segment)!
      }
      current.files.push(item)
    }
    return root
  }
  let tab = $state<Tab>('Changes')
  let status = $state<Status>()
  let turns = $state<History[]>([])
  let turn = $state<Turn>()
  let scope = $state<Scope>('branch')
  let reference = $state('')
  let comparison = $state<{baseId:string; headId:string; rows:Change[]}>()
  let menu = $state<{path:string; anchor:HTMLElement; line?:number}>()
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
  let visibleLines = $state(3000)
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
  let version = $state(0)
  let serial = 0
  let ready = false
  let timer: ReturnType<typeof setTimeout>
  let refreshTimer: ReturnType<typeof setTimeout>
  let dirty = false
  let refreshing = false
  let staged = $derived(status?.changes.filter((x) => x.staged) ?? [])
  let unstaged = $derived(status?.changes.filter((x) => x.unstaged) ?? [])
  let locked = $derived(pending || writing || busy)
  let key = $derived(JSON.stringify([cwd, threadId]))
  let d = $derived(confirm?.data ?? {})
  let selectedPath = $derived(selected?.path ?? '')

  let baseRef = $state('')
  let refs = $state<string[]>([])
  let actions = $state<HTMLElement>()
  let collapsed = $state<string[]>([])
  let folders = $state<string[]>([])
  let focusKey = $state('')
  let split = $state(stored('t3code.diffLayout') === 'split')
  let wrap = $state(true)
  const ignoreWhitespace = $derived(diffSession.ignoreWhitespace)
  let treeOpen = $state(stored('t3code.diffFileTreeOpen') === 'true')
  let hideTests = $state(stored('t3code.diffHideTestFiles') === 'true')
  let treeWidth = $state(Number(stored('t3code:diff-file-tree-width')) || 0)
  let panel = $state<HTMLDivElement>()
  let totals = $state<Record<string, {added:number; removed:number}>>({})
  let previousTop = 0
  const reviewing = $derived(tab==='Changes' && !selected && !confirm)
  const scopes = $derived([
    {value:'branch',label:'Changes'},
    {value:'work',label:'Uncommitted'},
    ...turns.map((item,i)=>({
      value:'turn-'+item.id,
      label:i===0?'Latest turn':'Turn '+(turns.length-i),
      detail:new Date(item.started).toLocaleString()
    })),
    {value:'commit',label:'Commits'}
  ])
  const scopeValue = $derived(scope==='turn'?'turn-'+id:scope)
  const scopeLabel = $derived(scope==='commit'?'Commit':scopes.find(x=>x.value===scopeValue)?.label ?? 'Latest turn')
  const items = $derived.by(() => {
    const result: Item[] = []
    function append(rows: Change[],mode: DiffMode) {
      for (const row of rows) {
        const target: Item['target'] = {mode,path:row.path}
        if (mode==='turn' || mode==='live') {
          target.id = id
          target.liveHash = row.liveHash
        } else if (mode==='branch' || mode==='commit') {
          target.baseId = comparison?.baseId
          target.headId = comparison?.headId
        }
        const flag = row.kind || ''
        const label = mode==='staged'?'Staged':mode==='unstaged'?'Unstaged':descriptions[flag] ?? flag
        result.push({target,key:JSON.stringify(target),label,test:isTestChangedFile(row.path)})
      }
    }
    if (scope==='turn' && turn) append(turn.rows,turn.complete?'turn':'live')
    if ((scope==='branch'||scope==='commit') && comparison) append(comparison.rows,scope)
    if (scope==='work' || scope==='branch' && !baseRef) {
      append(staged,'staged')
      append(unstaged,'unstaged')
    }
    return result
  })
  const testCount = $derived(items.filter(item=>item.test).length)
  const shown = $derived(hideTests?items.filter(item=>!item.test):items)
  const tree = $derived(treeFor(shown))
  const allCollapsed = $derived(shown.every(item=>collapsed.includes(item.key)))
  const stats = $derived.by(() => {
    let added=0,removed=0
    for (const item of shown) {
      const counts = totals[item.key]
      if (!counts) return undefined
      added+=counts.added
      removed+=counts.removed
    }
    return {added,removed}
  })
  const short = (s?:string) => s?.slice(0,7) || 'HEAD'
  const basename = (s: string) => s.split('/').at(-1) ?? s
  const parent = (s: string) => s.split('/').slice(0, -1).join('/')
  const request = <T,>(action: string, p: Meta = {}) => call<T>('git', action, { ...p, cwd, threadId })


  function changeScope(value:string) {
    scope = value==='commit'?'commit':value==='branch'?'branch':value==='work'?'work':'turn'
    id = scope==='turn'?Number(value.slice(5)):undefined
    if (scope!=='commit' && (scope!=='turn'||id===turns[0]?.id)) remember('t3code.diffDefaultScope',scope)
    reference = scope==='commit'?'HEAD':''
    navigate('Changes')
  }
  function toggle(list:string[],value:string) {
    return list.includes(value)?list.filter(x=>x!==value):[...list,value]
  }
  function reveal(item:Item) {
    focusKey = item.key
    collapsed = collapsed.filter(x=>x!==item.key)
    void tick().then(()=>{
      const node = Array.from(scroll?.querySelectorAll<HTMLElement>('[data-key]') ?? []).find(el=>el.dataset.key===item.key)
      node?.scrollIntoView?.({block:'start'})
    })
  }
  function resizeTree(e:PointerEvent) {
    const element = e.currentTarget as HTMLElement
    if (!panel) return
    const rect = panel.getBoundingClientRect()
    element.setPointerCapture(e.pointerId)
    element.onpointermove = event => treeWidth = Math.round(Math.max(90,Math.min(rect.width*.65,rect.right-event.clientX)))
    element.onlostpointercapture = () => {
      element.onpointermove = null
      remember('t3code:diff-file-tree-width',String(treeWidth))
    }
  }
  function showTests(show:boolean) {
    hideTests = !show
    remember('t3code.diffHideTestFiles',String(hideTests))
  }
  function save(k: string) {
    positions.set(k, {
      tab,
      folder,
      id,
      scope, reference, baseRef, collapsed, folders,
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
      scope = prior?.scope ?? defaultScope()
      baseRef = prior?.baseRef ?? ''
      collapsed = prior?.collapsed ?? []
      folders = prior?.folders ?? []
      refs = []
      actions = undefined
      totals = {}
      previousTop = 0
      reference = prior?.reference ?? ''
      comparison = menu = undefined
      filter = message = branch = title = body = ''
      base = 'HEAD'
      targetBase = 'main'
      status = listing = view = turn = confirm = undefined
      turns = []
      trees = []
      prs = []
      ready = true
      if (!checkpoint || checkpoint.threadId !== threadId || checkpoint.cwd !== cwd)
        void load(prior?.top ?? 0)
    })
    return () => {
      save(k)
      ready = dirty = false
      clearTimeout(refreshTimer)
      serial++
      clearTimeout(timer)
    }
  })
  $effect(() => {
    const target = checkpoint
    if (!target || target.threadId !== threadId || target.cwd !== cwd) return
    untrack(() => {
      if (writing || confirm) {
        notify('Finish the current Git action before switching turns.')
        return
      }
      if (target.reference) {
        scope = 'branch'
        baseRef = target.reference
        navigate('Changes')
        return
      }
      if (target.file) {
        navigate('Files',{mode:'file',...target.file})
        return
      }
      id = target.id
      scope = 'turn'
      navigate('Changes')
    })
  })
  function scheduleRefresh() {
    clearTimeout(refreshTimer)
    if (dirty && !refreshing && !pending) refreshTimer = setTimeout(refresh, 240)
  }
  async function refresh() {
    if (!ready || !dirty || pending || refreshing || writing || confirm || selected) return
    const seq = serial
    dirty = false
    refreshing = true
    try {
      if (tab==='Files') {
        const result = await request<Listing>('files', { path: folder, filter })
        if (seq===serial) listing = result
      } else if (tab==='Worktrees') {
        const result = await request<Tree[]>('worktrees')
        if (seq===serial) trees = result
      } else if (tab==='PRs') {
        const result = await request<PR[]>('prs')
        if (seq===serial) prs = result
      } else {
        const result = await request<Status>('status')
        if (seq===serial) {
          status = result
          // A modified file may have new contents with the same git status.
          if (tab==='Changes') {
            version++
            totals = {}
            await readChanges(seq)
          }
        }
      }
    } catch (e) {
      if (seq===serial) error = String(e)
    } finally {
      refreshing = false
      scheduleRefresh()
    }
  }
  onMount(() => {
    const unsubscribe = on<{ cwd: string; action: string }>('git', (event) => {
      if (!ready || event.cwd !== cwd || confirm || writing || selected || event.action==='before') return
      if (tab==='Changes' && scope==='commit') return
      if (tab==='PRs' && event.action!=='pr' && event.action!=='push') return
      if (tab==='Worktrees' && event.action!=='worktree' && event.action!=='remove') return
      dirty = true
      scheduleRefresh()
    })
    return () => {
      void unsubscribe.then((stop) => stop()).catch(() => {})
    }
  })

  async function readChanges(seq:number) {
    const [history, branches] = await Promise.all([
      request<History[]>('history').catch(e=>{if (scope==='turn') throw e; return []}),
      scope==='branch' ? request<string[]>('branchRefs').catch(()=>[]) : Promise.resolve(refs)
    ])
    if (seq!==serial) return
    turns = Array.isArray(history)?history:[]
    refs = Array.isArray(branches)?branches:[]
    if (scope==='turn') {
      if (id && !turns.some(item=>item.id===id)) {
        turn = undefined
        throw Error('No patch available for this selection.')
      }
      id ??= turns[0]?.id
      const data = id ? await request<Turn>('turn',{id}) : undefined
      if (seq===serial) turn = data
    } else if (scope==='branch' || scope==='commit') {
      const automatic = ['origin/main','main','origin/master','master'].find(ref=>refs.includes(ref))
      const ref = scope==='branch' ? baseRef || automatic : reference.trim()
      if (!ref) {
        comparison = undefined
        return
      }
      const data = await request<{baseId:string;headId:string;rows:Change[]}>('compareRevision',{mode:scope,reference:ref})
      if (seq===serial) comparison = data
    }
  }
  async function load(top = 0) {
    clearTimeout(timer)
    clearTimeout(refreshTimer)
    dirty = false
    const seq = ++serial
    pending = true
    error = ''
    comment = ''
    first = last = undefined
    const target = selected
    visibleLines = Math.max(3000, (target?.index ?? target?.line ?? 0)+100)
    version++
    turn = comparison = undefined
    totals = {}
    try {
      if (target) {
        const { index, expectedRevision, ...params } = target
        const result = await request<View>(target.mode === 'file' ? 'read' : 'diff', params)
        if (seq === serial) {
          view = { ...params, ...result }
          if (expectedRevision && expectedRevision !== result.revision) {
            error = 'The diff changed. Select the line again to comment.'
          } else if (index !== undefined) first = last = index
        }
      } else if (tab === 'Files') {
        const data = await request<Listing>('files', { path: folder, filter })
        if (seq === serial) listing = data
      } else {
        const data = await request<Status>('status')
        if (seq !== serial) return
        status = data
        if (tab==='Changes') {
          await readChanges(seq)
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
          if(tab!=='Changes' || scope==='work') status = undefined
          listing = undefined
          turn = undefined
          trees = []
          prs = []
        }
      }
    } finally {
      if (seq === serial) {
        pending = false
        scheduleRefresh()
        await tick()
        if (scroll && seq === serial) {
          scroll.scrollTop = top
          if (first !== undefined) {
            const line = scroll.querySelectorAll<HTMLElement>('.source .line')[first]
            line?.scrollIntoView?.({block:'center'})
          }
          if (target?.line && target.mode==='file') {
            const line = scroll.querySelectorAll<HTMLElement>('.source .line')[target.line-1]
            line?.scrollIntoView?.({block:'center'})
          }
        }
      }
    }
  }
  function navigate(next: Tab, target?: Target) {
    actions = undefined
    menu = undefined
    const top = selected && next===tab && !target ? previousTop : 0
    if (target) previousTop = scroll?.scrollTop ?? 0
    if (writing) return
    tab = next
    confirm = undefined
    selected = target
    view = undefined
    void load(top)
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
      const result = await request<{ path?: string; url?: string }>(op, {
        ...args,
        token: data.token
      })
      notify(
        result.url ??
              {
                stage: 'File staged',
                unstage: 'File unstaged',
                commit: 'Changes committed',
                worktree: 'Worktree created',
                remove: 'Worktree removed. Branch retained.',
                push: 'Branch pushed',
                pr: 'Pull request created',
              }[op]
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
    const { text, ...detail } = view
    notes.push({ ...detail, threadId, range, body: comment.trim() })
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
                (n.id ? ', turn ' + n.id : '') +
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

{#snippet fileTools(path:string, line?:number)}
  <button class="z-icon" title="File actions" aria-haspopup="menu" aria-label={'File actions for '+basename(path)}
    onclick={e=>menu=menu?.anchor===e.currentTarget?undefined:{anchor:e.currentTarget,path,line}}><Ellipsis size={16}/></button>
{/snippet}
{#if menu}
  <FileMenu {cwd} path={menu.path} line={menu.line} anchor={menu.anchor} {notify} {compose}
    preview={selected?.mode==='file'?undefined:()=>menu && navigate('Files',{path:menu.path,mode:'file',line:menu.line})}
    close={()=>menu=undefined}/>
{/if}

{#snippet fileTree(node:FolderNode,prefix:string)}
  {#each Array.from(node.children) as [name,child] (name)}
    <button class="tree-row" aria-expanded={!folders.includes(prefix+name)} onclick={()=>folders=toggle(folders,prefix+name)}>
      {#if folders.includes(prefix+name)}<ChevronRight size={13}/>{:else}<ChevronDown size={13}/>{/if}
      <Folder size={13}/><span class="z-clip">{name}</span>
    </button>
    {#if !folders.includes(prefix+name)}
      <div class="indent">{@render fileTree(child,prefix+name+'/')}</div>
    {/if}
  {/each}
  {#each node.files as item (item.key)}
    <button class="tree-row" aria-current={focusKey===item.key?'true':undefined}
      title={item.target.path+' · '+item.label} onclick={()=>reveal(item)}>
      <FileText size={13}/><span class="z-clip">{basename(item.target.path)}</span>
      {#if item.target.mode==='staged'}<small>Staged</small>{/if}
    </button>
  {/each}
{/snippet}

{#snippet gitFiles(label:string, rows:Change[],mode:'staged'|'unstaged')}
  {#if rows.length}
    <h3>{label}<span>{rows.length}</span></h3>
    {#each rows as row (row.path)}
      <div class="row">
        <button class="z-row z-fill" title={row.path} onclick={()=>navigate('Git',{mode,path:row.path})}>
          <FileText size={14}/><span class="z-clip z-fill">{row.path}</span>
          <code aria-label={descriptions[row[mode]]} class={{deleted:row[mode]==='D'}}>{row[mode]}</code>
        </button>
        {#if !row.from && row.staged!=='U' && row.unstaged!=='U'}
          <button class="mini" disabled={locked} onclick={()=>review(mode==='staged'?'unstage':'stage',{path:row.path})}>{mode==='staged'?'Unstage':'Stage'}</button>
        {/if}
      </div>
    {/each}
  {/if}
{/snippet}

<section class="git-panel" aria-label="Workspace review">
  <nav aria-label="Review sections">
    {#if reviewing}
      <div class="selector">
        <Picker variant="inline" label={'Diff scope: '+scopeLabel} value={scopeValue} options={scopes} onchange={changeScope}>
          <span class="z-clip">{scopeLabel}</span>
        </Picker>
      </div>
      {#if scope==='branch' && status}
        <div class="refs">
          <span class="z-clip" title={status.branch}>{status.branch||'HEAD'}</span><ArrowRight size={14}/>
          <Picker variant="inline" label="Change comparison target" value={baseRef} searchable
            options={[{value:'',label:'Automatic'},...Array.from(new Set([baseRef,...refs].filter(Boolean))).map(value=>({value,label:value}))]}
            onchange={value=>{baseRef=value; void load()}}/>
        </div>
      {:else if scope==='commit' && comparison}
        <small>{short(comparison.headId)}</small>
      {/if}
    {:else}
      <button class="icon" aria-label="Changes" onclick={()=>navigate('Changes')} disabled={writing}><ArrowLeft size={14}/></button>
      <strong class="z-fill">{tab==='PRs'?'Pull requests':tab}</strong>
    {/if}
    <div class="tools">
      {#if reviewing && stats && (stats.added || stats.removed)}
        <span class="stats"><span>+{stats.added}</span> <span>−{stats.removed}</span></span>
      {/if}
      {#if !confirm}
        <button class="icon" aria-label={reviewing?(pending?'Refreshing diff':'Refresh diff'):tab==='Files'?'Refresh workspace files':'Refresh'}
          title="Refresh" disabled={pending||writing} onclick={()=>void load(scroll?.scrollTop)}><RefreshCw size={14}/></button>
      {/if}
      {#if reviewing}
        {#if shown.length}
          <button class="icon" aria-label={allCollapsed?'Expand all files':'Collapse all files'} title={allCollapsed?'Expand all files':'Collapse all files'}
            onclick={()=>collapsed=allCollapsed?collapsed.filter(k=>!shown.some(item=>item.key===k)):Array.from(new Set([...collapsed,...shown.map(item=>item.key)]))}>
            {#if allCollapsed}<ChevronsUpDown size={14}/>{:else}<ChevronsDownUp size={14}/>{/if}
          </button>
        {/if}
        <div role="group" aria-label="Diff layout" class="layout">
          <button class="icon" aria-label="Stacked diff view" title="Stacked diff view" aria-pressed={!split} onclick={()=>{split=false;remember('t3code.diffLayout','stacked')}}><Rows3 size={14}/></button>
          <button class="icon" aria-label="Split diff view" title="Split diff view" aria-pressed={split} onclick={()=>{split=true;remember('t3code.diffLayout','split')}}><Columns2 size={14}/></button>
        </div>
        <button class="icon" aria-label={wrap?'Disable diff line wrapping':'Enable diff line wrapping'} title={wrap?'Disable line wrapping':'Enable line wrapping'} aria-pressed={wrap} onclick={()=>wrap=!wrap}><TextWrap size={14}/></button>
        <button class="icon" aria-label={ignoreWhitespace?'Show whitespace changes':'Hide whitespace changes'} title={ignoreWhitespace?'Show whitespace changes':'Hide whitespace changes'} aria-pressed={ignoreWhitespace} onclick={()=>diffSession.ignoreWhitespace=!ignoreWhitespace}><Pilcrow size={14}/></button>
        {#if testCount}
          <button class="icon" aria-label="Hide test files" title={hideTests?'Show '+testCount+' hidden test '+(testCount===1?'file':'files'):'Hide test files'} aria-pressed={hideTests} onclick={()=>showTests(hideTests)}><FlaskConicalOff size={14}/></button>
        {/if}
        {#if shown.length}
          <button class="icon" aria-label={treeOpen?'Hide file tree':'Show file tree'} title={treeOpen?'Hide file tree':'Show file tree'} aria-pressed={treeOpen}
            onclick={()=>{treeOpen=!treeOpen;remember('t3code.diffFileTreeOpen',String(treeOpen))}}><FolderTree size={14}/></button>
        {/if}
      {/if}
      <button class="icon" aria-label="Git actions" aria-haspopup="menu" title="Git actions" disabled={writing||!!confirm} onclick={e=>actions=actions?undefined:e.currentTarget}><Ellipsis size={15}/></button>
    </div>
    {#if actions}
      <Flyout anchor={actions} label="Git actions" close={()=>actions=undefined} width={185}>
        <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>navigate('Changes')}><GitBranch size={14}/>Changes</button>
        <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>navigate('Files')}><Folder size={14}/>Files</button>
        <hr class="z-rule"/>
        <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>navigate('Git')}><GitCommitHorizontal size={14}/>Commit</button>
        <button role="menuitem" tabindex="-1" class="z-row" disabled={locked||!status?.head} onclick={()=>{actions=undefined;void review('push',{})}}><ArrowUp size={14}/>Push</button>
        <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>navigate('PRs')}><GitPullRequest size={14}/>Pull requests</button>
        <button role="menuitem" tabindex="-1" class="z-row" onclick={()=>navigate('Worktrees')}><GitBranch size={14}/>Worktrees</button>
      </Flyout>
    {/if}
  </nav>
  {#if reviewing && scope==='commit'}
    <form class="row ref-form" onsubmit={e=>{e.preventDefault();void load()}}>
      <input class="z-field z-fill" bind:value={reference} aria-label="Commit" placeholder="Commit hash or HEAD"
        oninput={()=>{comparison=undefined;error='';serial++;pending=false}}/>
      <button type="submit" class="z-btn" disabled={!reference.trim()||pending}>Compare</button>
    </form>
  {/if}
  {#if writing}<div role="status" class="progress">{confirm?labels[confirm.op]:''}…</div>{/if}
  {#if error}<div role="alert">{error}</div>{/if}
  <div class="panes" bind:this={panel}>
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
      {#if confirm.op==='remove'}<p>Remove this clean checkout and keep its branch.</p>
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
        {@render fileTools(selectedPath, Number(lines[from]?.label)>0 && first!==undefined ? Number(lines[from].label) : selected.line)}
      </div>
      <small>{selected.mode} {view?.head?' · '+short(view.head):''} {parent(selectedPath)?' · '+parent(selectedPath):''}</small>
    </div>
    {#if view}
      <div class="hint">Select a line number to comment. Shift-click to extend.</div>
      <div class={["source",{wrap}]}>
        {#each lines.slice(0,visibleLines) as line,i}
          <div class={['line',line.kind,{marked:first===undefined ? selected.line===i+1 : i>=from&&i<=to}]}>
            <button aria-label={'Comment on line '+line.label} title="Click a line number, then Shift-click to extend" disabled={!line.label} onclick={e=>annotate(i,e.shiftKey)}>{line.label}</button>
            <span>{line.code||' '}</span>
          </div>
        {/each}
      </div>
      {#if lines.length>visibleLines}<button class="mini" onclick={()=>visibleLines+=3000}>Show more</button>{/if}
      {#if !view.text}<p class="pad">No text to display.</p>{/if}
    {/if}
  {:else if tab==='Files'}
    <div class="pad stack">
      <label class="search"><Search size={15}/><input aria-label="Search files" placeholder="Search files" bind:value={filter} oninput={search}/></label>
      <div class="row">
        <button class="z-icon" aria-label="Parent folder" disabled={!folder} onclick={()=>browse(parent(folder))}><ArrowUp size={15}/></button>
        <button class="mini z-clip" title={cwd} onclick={()=>browse('')}>{folder||cwd}</button>
      </div>
    </div>
    {#each listing?.entries??[] as file}
      <div class="row">
        <button class="z-row z-fill" title={file.path} disabled={file.link} oncontextmenu={e=>{if (!file.folder&&!file.link){e.preventDefault();menu={path:file.path,anchor:e.currentTarget}}}} onclick={()=>file.folder?browse(file.path):navigate('Files',{path:file.path,mode:'file'})}>
          {#if file.folder}<Folder size={15}/>{:else}<FileText size={15}/>{/if}
          <span class="z-fill z-clip">{filter?file.path:file.name}</span>
          {#if file.link}<small>Linked</small>{:else if file.folder}<ChevronRight size={13}/>{:else}<small>{Math.ceil(file.size/1024)} KB</small>{/if}
        </button>
        {#if !file.link && !file.folder}
          {@render fileTools(file.path)}
        {/if}
      </div>
    {:else}
      {#if listing&&!pending}<p class="pad">{filter?'No matching names.':'This folder is empty.'}</p>{/if}
    {/each}
    {#if listing?.truncated||listing?.skipped}<p class="pad">Partial listing. Open a subfolder to narrow the results.</p>{/if}
  {:else if pending}
    <div class="skeleton" role="status" aria-label={scope==='work'?'Loading uncommitted changes...':scope==='commit'?'Loading commit...':'Loading changes...'}>
      <div></div><div></div><div></div><div></div><div></div>
    </div>
  {:else if status}
    {#if tab==='Changes'}
      {#if scope==='turn' && turn && !turn.complete}
        <p class="live">This turn is still being compared with the working tree. Later edits may be included.</p>
      {/if}
      {#each shown as item (item.key)}
        <Patch {cwd} {threadId} target={item.target} fileKey={item.key} label={item.label} {version}
          {split} {wrap} {ignoreWhitespace}
          open={!collapsed.includes(item.key)} toggle={()=>collapsed=toggle(collapsed,item.key)}
          report={(added,removed)=>totals[item.key]={added,removed}}
          notify={notify} fileMenu={anchor=>menu={anchor,path:item.target.path}}
          inspect={(index,expectedRevision)=>navigate('Changes',{...item.target,index,expectedRevision})}/>
      {:else}
        {#if !error}
          <div class="empty">
            {#if testCount}
              <p>{testCount} test {testCount===1?'file':'files'} hidden</p>
              <button onclick={()=>showTests(true)}>Show test files</button>
            {:else if scope==='turn' && !turns.length}
              <p>No completed turns yet.</p>
            {:else if scope==='commit' && !comparison}
              <p>No patch available for this selection.</p>
            {:else}
              <p>No net changes in this selection.</p>
            {/if}
          </div>
        {/if}
      {/each}
    {:else}
      <div class="revision pad"><GitBranch size={14}/><span class="z-fill z-clip">{status.branch||'(detached HEAD)'}</span><code>{short(status.head)}</code></div>
    {/if}
    {#if tab==='Git'}
      <div class="row file-count"><strong>Files</strong><small>({staged.length} of {status.changes.length})</small></div>
      {@render gitFiles('Staged',staged,'staged')}
      {@render gitFiles('Unstaged',unstaged,'unstaged')}
      {#if !status.changes.length}<p class="pad">No changes to commit.</p>{/if}
      <div class="pad stack">
        <label>Commit message<textarea class="z-field" rows="3" bind:value={message}></textarea></label>
        <div class="actions">
          <button class="z-btn" disabled={locked||!status.head} onclick={()=>review('push',{})}>Push</button>
          <button class="z-primary" disabled={locked||!staged.length||!message.trim()} onclick={()=>review('commit',{message})}>Commit</button>
        </div>
      </div>
    {:else if tab==='Worktrees'}
      <div class="pad stack">
        <h2>Create worktree</h2>
        <p>Start at a committed revision. Uncommitted edits stay here.</p>
        <label>New branch<input class="z-field" placeholder="feature/branch" bind:value={branch}/></label>
        <label>Base revision<input class="z-field" bind:value={base}/></label>
        <button class="z-primary" disabled={locked||!branch.trim()||!base.trim()} onclick={()=>review('worktree',{branch,base})}>Create worktree</button>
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
          <button class="z-primary" disabled={locked||!title.trim()||!targetBase.trim()} onclick={()=>review('pr',{title,body,base:targetBase})}>Create pull request</button>
        </div>
      {/each}
    {/if}
  {/if}
  </div>
  {#if treeOpen && reviewing && shown.length && !pending}
    <aside aria-label={scopeLabel+' files'} style:width={treeWidth?treeWidth+'px':'40%'}>
      <button class="handle" aria-label="Resize Changes files" onpointerdown={resizeTree}
        onkeydown={e=>{
          if (e.key!=='ArrowLeft' && e.key!=='ArrowRight') return
          e.preventDefault()
          treeWidth = Math.max(90,(e.currentTarget.parentElement?.offsetWidth??140)+(e.key==='ArrowLeft'?10:-10))
          remember('t3code:diff-file-tree-width',String(treeWidth))
        }}></button>
      <div class="tree">{@render fileTree(tree,'')}</div>
    </aside>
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
      <button class="z-primary" disabled={locked} onclick={bundle}>Add to chat</button>
    </div>
  {/if}
</section>
<style>
  .git-panel {
    container-type:inline-size;
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    color: var(--text);
    font-size: 13px;
    overflow-wrap: anywhere;
    background: var(--bg);
  }
  nav,
  .row,
  .revision,
  .actions,
  .search {
    display: flex;
    align-items: center;
    min-width: 0;
  }

  nav {
    flex-wrap:wrap;
    padding:4px 40px 4px 16px;
    min-height:var(--workspace-topbar-height,40px);
    gap:4px 8px;
    border-bottom:1px solid var(--line);
    font-size:12px;
  }
  .selector {background:var(--selected); border-radius:6px; min-width:0; max-width:100%}
  .selector :global(button.inline) {height:24px; padding:0 8px; gap:5px}
  .refs {flex:1 1 90px; display:flex; align-items:center; min-width:0; gap:6px; color:var(--muted)}
  .refs :global(svg),.tree-row :global(svg) {flex:none}
  .refs :global(button.inline) {background:var(--selected); padding:4px 6px; max-width:12rem}
  .tools,.layout {display:flex; align-items:center; gap:4px; flex-wrap:wrap}
  .tools {margin-left:auto}
  .layout {padding:2px; gap:0; background:var(--hover); border-radius:6px}
  .icon {display:inline-flex; align-items:center; justify-content:center; width:26px; height:26px; border-radius:5px; color:var(--muted)}
  .icon:enabled:hover,.icon[aria-pressed=true] {background:var(--hover); color:var(--text)}
  .layout .icon {height:22px}
  .layout .icon[aria-pressed=true] {background:var(--bg); box-shadow:0 1px 3px #0002}
  .stats {margin-right:4px; font-variant-numeric:tabular-nums; font-size:11px; color:light-dark(#1a7f37,#3fb950)}
  .stats span+span {color:light-dark(#cf222e,#f85149)}
  .ref-form {padding:7px 2px}
  .panes {flex:1; display:flex; min-height:0; min-width:0; overflow:hidden}
  aside {position:relative; flex:none; min-width:90px; max-width:65%; border-left:1px solid var(--line)}
  .handle {position:absolute; left:-3px; width:6px; height:100%; cursor:col-resize; touch-action:none}
  .handle:is(:hover,:focus-visible) {background:var(--accent-soft)}
  .tree {height:100%; overflow:auto; padding:6px}
  .indent {padding-left:12px}
  .tree-row {display:flex; align-items:center; width:100%; height:26px; padding:0 5px; text-align:left; gap:5px; border-radius:4px; font-size:12px}
  .tree-row:hover {background:var(--hover)}
  .tree-row[aria-current] {background:var(--selected)}
  .empty {height:100%; display:flex; align-items:center; justify-content:center; flex-wrap:wrap; gap:8px; padding:8px 12px; color:var(--muted); text-align:center; font-size:12px}
  .empty button {text-decoration:underline}
  .live {padding:6px 12px; background:var(--hover)}
  .skeleton {padding:10px 12px}
  .skeleton div {height:11px; margin-bottom:12px; background:var(--hover); border-radius:6px; width:60%}
  .skeleton div:nth-child(odd) {width:40%}
  .skeleton div:nth-child(3) {width:80%}
  .file-count {padding:6px 10px; border-block:1px solid var(--line)}
  @container (max-width:420px) {
    nav {padding-left:8px}
    .tools {gap:2px}
    .icon {width:24px}
  }
  .scroll {
    min-width:0;
    flex: 1;
    min-height: 0;
    overflow: auto;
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
  label {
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
  textarea {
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
    font: 11px var(--display);
  }
  strong {
    font-weight: 600;
  }
  .mini {
    font-size: 12px;
    border-radius: 6px;
    padding: 5px 9px;
    color: var(--muted);
  }
  .mini:enabled:hover {
    background: var(--hover);
    color: var(--text);
  }
  .mini.z-danger,
  .deleted {
    color: var(--danger);
  }
  .revision.pad {font-size:12px; color:var(--muted); padding:10px 14px}
  code,
  pre,
  .source {
    font: 12px/1.65 var(--font-mono,ui-monospace,Consolas,monospace);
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

  .source.wrap .line {white-space:pre-wrap; width:auto}
  .line button {flex:none}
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
</style>
