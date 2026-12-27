<script module lang="ts">
  import { FileText, Globe, Search, SquarePen, Terminal, Users, Wrench } from 'lucide-svelte'
  import { toolKind } from './history'

  const icons = { command: Terminal, edit: SquarePen, read: FileText, web: Globe, search: Search, agent: Users, tool: Wrench }
  export function toolIcon(item: import('../session').Message) {
    return icons[toolKind(item)]
  }
  export const clock = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' })
</script>

<script lang="ts">
  import ChevronRight from 'lucide-svelte/icons/chevron-right'
  import { GitFork, History, Pencil, Undo2 } from 'lucide-svelte'
  import Ellipsis from 'lucide-svelte/icons/ellipsis'
  import Flyout from '../Flyout.svelte'
  import Copy from 'lucide-svelte/icons/copy'
  import ListChecks from 'lucide-svelte/icons/list-checks'
  import Paperclip from 'lucide-svelte/icons/paperclip'
  import Video from 'lucide-svelte/icons/video'
  import { call } from '../bridge'
  import { isVideo, reason, type Message, type RewindMode } from '../session'
  import { toolFailed, toolRunning, toolStatus, toolTitle, type Page } from './history'
  import { streamedText } from './stream.svelte'
  import Markdown from './Markdown.svelte'

  let { branchAt, message, copy, preview, highlighted, pause, file, final = false }: {
    final?: boolean
    file: (href: string, anchor: HTMLElement) => void
    branchAt?: (message:Message,action:RewindMode|'fork')=>void
    message: Message
    copy: (text:string) => void
    preview: (html:string) => void
    highlighted: boolean
    pause: () => void
  } = $props()
  let article: HTMLElement
  const visibleText = streamedText(() => message, () => article)
  let menu = $state<HTMLElement>()
  let open = $state(false)
  const role = $derived(message.role)
  const buffered = $derived((role === 'assistant' || role === 'plan') && !visibleText())
  let retry = $state(0)
  const output = $derived.by(()=>{
    if (!open || !message.deferred) return message.text
    const {id,threadId,seq} = message
    void retry
    return call<Page>('session','history',{threadId,around:seq,limit:1}).then(page=>{
      const item = page.messages[0]
      if (item?.id!==id || item.threadId!==threadId) throw Error('This output is no longer available.')
      return item.text
    })
  })
  $effect(() => {
    if (highlighted) open = true
  })
</script>

<article bind:this={article} class={[role, { highlighted, buffered }]} aria-label={role === 'user' ? 'You' : role === 'assistant' ? 'Codex' : role}
  data-testid="message" data-thread-id={message.threadId} data-seq={message.seq}>
  {#if role === 'user'}
    {#if branchAt && message.runId && message.status!=='unconfirmed'}
      <button class="z-icon copy" aria-label="Message actions" aria-haspopup="menu" title="Message actions" onclick={e=>menu=menu?undefined:e.currentTarget}><Ellipsis size={16}/></button>
      {#if menu}
        <Flyout anchor={menu} label="Message actions" close={()=>menu=undefined} width={252}>
          <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>{menu=undefined;branchAt?.(message,'edit')}}><Pencil size={15}/>Edit from here</button>
          <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>{menu=undefined;branchAt?.(message,'editRevert')}}><Undo2 size={15}/>Edit and revert from here</button>
          <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>{menu=undefined;branchAt?.(message,'revert')}}><History size={15}/>Revert to here</button>
          <div class="divider"></div>
          <button class="z-row" role="menuitem" tabindex="-1" onclick={()=>{menu=undefined;branchAt?.(message,'fork')}}><GitFork size={15}/>Fork from here</button>
        </Flyout>
      {/if}
    {/if}
    <div class="question">
      {#if message.status==='unconfirmed'}<div class="z-danger">Delivery unconfirmed. Check the turn before retrying.</div>{/if}
      {#if message.attachments?.length}
        <div class="files">
          {#each message.attachments as path}
            <button title={'Copy path · ' + path} onclick={() => copy(path)}>
              {#if isVideo(path)}<Video size={13}/>{:else}<Paperclip size={13}/>{/if}<span class="z-clip">{path.split(/[\\/]/).pop()}</span>
            </button>
          {/each}
        </div>
      {/if}
      <div class="plain">{message.text}</div>
    </div>
  {:else if role === 'tool'}
    {const Icon = $derived(toolIcon(message))}
    {const title = $derived(toolTitle(message))}
    <details bind:open class={{failed:toolFailed(message), running:toolRunning(message)}}>
      <summary onclick={pause} title={message.toolLabel || title} aria-label={(message.toolLabel || title) + ' · ' + toolStatus(message)}>
        <Icon size={16}/>
        <span class="z-clip z-fill">{title}</span>
        {#if message.toolAt}<time>{clock.format(message.toolAt)}</time>{/if}
        <ChevronRight size={14} class="disclosure"/>
      </summary>
      {#if open}
        <div class="log">
          <div class="result">{toolStatus(message)}</div>
          {#if message.command}<pre class="command">{message.command}</pre>{/if}
          {#if message.cwd}<div class="z-mute">{message.cwd}</div>{/if}
          {#await output}
            <span role="status">Loading output…</span>
          {:then text}
            {#if message.truncated || text.length > 65536}
              <div class="z-mute">Output truncated</div>
            {/if}
            <pre>{text.slice(-65536) || 'No output recorded.'}</pre>
          {:catch error}
            <span role="alert">{reason(error)}</span>
            <button class="z-btn" onclick={()=>retry++}>Retry</button>
          {/await}
          {#if message.command && message.exitCode == null && message.status === 'completed'}<div class="z-mute">Exit code unavailable</div>{/if}
        </div>
      {/if}
    </details>
  {:else if role === 'system'}
    <div class="plain z-mute">{message.text}</div>
  {:else}
    {#if role === 'plan'}<div class="z-flex label"><ListChecks size={16}/>Plan</div>{/if}
    {#if visibleText().length > 131072 || role === 'plan'}
      <div class="plain">{visibleText()}</div>
    {:else}
      <Markdown {file} text={visibleText()} streaming={message.status === 'running' || message.status === 'inProgress'} {final} {preview} {copy}/>
    {/if}
    {#if message.truncated}<div class="z-mute">Message truncated</div>{/if}
  {/if}
  {#if final && message.text}
    <button class="z-icon copy" aria-label="Copy message" title="Copy message" onclick={() => copy(message.text)}>
      <Copy size={14}/>
    </button>
  {/if}
</article>

<style>
  /* The history window is bounded. Use real row heights to anchor prepended pages. */
  article { position:relative; min-width:0; overflow-wrap:anywhere; padding:11px 0; }
  /* Keep the full column width available to the line measurer. */
  article.buffered { height:0; padding:0; overflow:hidden; visibility:hidden }
  article.highlighted { background:color-mix(in srgb,var(--accent-soft) 55%,transparent); box-shadow:inset 3px 0 var(--accent); border-radius:6px; padding-left:14px; }
  .plain { white-space:pre-wrap }
  .user { display:flex; justify-content:flex-end; align-items:flex-end; gap:5px; padding:18px 0 12px }
  .divider {margin:4px 5px;border-top:1px solid var(--line)}
  .question { max-width:min(80%,600px); background:var(--hover); padding:10px 14px; border-radius:11px; }
  .question, .system { line-height:1.55; line-height:round(nearest, 1.55em, 1px) }
  .files { display:flex; flex-wrap:wrap; gap:6px; margin-bottom:6px }
  .files button { min-width:0; max-width:100%; display:flex; align-items:center; gap:5px; font-size:12px; background:var(--raised); border:1px solid var(--line); border-radius:7px; padding:4px 7px }
  .files button:hover { color:var(--accent) }
  .copy { height:25px; min-height:25px; width:25px; opacity:0; order:-1 }
  .assistant .copy { position:absolute; bottom:-10px; right:1px; background:var(--raised); border:1px solid var(--line) }
  .assistant:hover .copy, article:focus-within .copy, .user:hover .copy { opacity:1 }
  .copy:focus-visible { outline-offset:-2px }
  .tool { font-size:var(--reading); line-height:1.4; padding:0 }
  summary { display:flex; list-style:none; gap:10px; min-height:1.95em; align-items:center; cursor:pointer; color:var(--muted) }
  summary:hover,summary:focus-visible { color:var(--text) }
  summary:focus-visible { outline-offset:-2px }
  summary :global(svg) { flex:none; opacity:.75 }
  .failed summary :global(svg:first-child),.failed .result { color:var(--danger) }
  .running summary :global(svg:first-child) { opacity:1 }
  time,.result { font-size:12px; color:var(--muted) }
  .result { margin-bottom:6px }
  time { flex:none; white-space:nowrap }
  details:not([open]) summary:not(:hover,:focus-visible) :is(time,:global(.disclosure)) { display:none }
  details[open] :global(.disclosure) { transform:rotate(90deg) }
  .log { background:var(--panel); padding:12px 14px; border-radius:10px; margin:4px 0 8px }
  .log .z-mute { font-size:12px; margin-bottom:6px }
  pre { font:13px/1.6 var(--display); white-space:pre-wrap; margin:0; max-height:40vh; overflow:auto }
  pre.command { font-weight:600; margin-bottom:3px }
  .label { font-weight:600; margin-bottom:8px; font-size:14px; color:var(--muted) }
  .plan { padding:15px 0 15px 16px; border-left:2px solid var(--line); font-size:.94em }
</style>
