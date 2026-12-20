<script lang="ts">
  import ChevronRight from 'lucide-svelte/icons/chevron-right'
  import Copy from 'lucide-svelte/icons/copy'
  import ListChecks from 'lucide-svelte/icons/list-checks'
  import Paperclip from 'lucide-svelte/icons/paperclip'
  import SquareTerminal from 'lucide-svelte/icons/square-terminal'
  import type { Message } from '../session'
  import { toolStatus, toolTitle } from './history'
  import Markdown from './Markdown.svelte'

  let { message, copy, preview, highlighted, pause }: {
    message: Message
    copy: (text:string) => void
    preview: (html:string) => void
    highlighted: boolean
    pause: () => void
  } = $props()
  let open = $state(false)
  const role = $derived(message.role)
  const output = $derived(message.text.slice(-65536))
  $effect(() => {
    if (highlighted) open = true
  })
</script>

<article class={[role, { highlighted }]} aria-label={role === 'user' ? 'You' : role === 'assistant' ? 'Codex' : role}
  data-testid="message" data-thread-id={message.threadId} data-seq={message.seq}>
  {#if role === 'user'}
    <div class="question">
      {#if message.attachments?.length}
        <div class="files">
          {#each message.attachments as path}
            <button title={'Copy path · ' + path} onclick={() => copy(path)}>
              <Paperclip size={13}/><span class="z-clip">{path.split(/[\\/]/).pop()}</span>
            </button>
          {/each}
        </div>
      {/if}
      <div class="plain">{message.text}</div>
    </div>
  {:else if role === 'tool'}
    <details bind:open class={{ failed: !!message.exitCode || message.status === 'failed' }}>
      <summary onclick={pause}>
        <SquareTerminal size={16}/>
        <span class="z-clip">{toolTitle(message)}</span>
        <span class="result">{toolStatus(message)}</span>
        <ChevronRight size={14} class="disclosure"/>
      </summary>
      {#if open}
        <div class="log">
          {#if message.command}<pre class="command">{message.command}</pre>{/if}
          <div class="z-mute">{message.cwd || 'Working folder unavailable'}</div>
          {#if message.truncated || output.length < message.text.length}
            <div class="z-mute">Output truncated</div>
          {/if}
          <pre>{output || 'No output recorded.'}</pre>
          {#if message.exitCode == null}<div class="z-mute">Exit code unavailable</div>{/if}
        </div>
      {/if}
    </details>
  {:else if role === 'system'}
    <div class="plain z-mute">{message.text}</div>
  {:else}
    {#if role === 'plan'}<div class="z-flex label"><ListChecks size={16}/>Plan</div>{/if}
    {#if message.text.length > 131072 || role === 'plan'}
      <div class="plain">{message.text}</div>
    {:else}
      <Markdown text={message.text} {preview} {copy}/>
    {/if}
    {#if message.truncated}<div class="z-mute">Message truncated</div>{/if}
  {/if}
  {#if (role === 'assistant' || role === 'user') && message.text}
    <button class="z-icon copy" aria-label="Copy message" title="Copy message" onclick={() => copy(message.text)}>
      <Copy size={14}/>
    </button>
  {/if}
</article>

<style>
  article { position:relative; min-width:0; overflow-wrap:anywhere; padding:11px 0; content-visibility:auto; contain-intrinsic-block-size:auto 84px; }
  article.highlighted { background:color-mix(in srgb,var(--accent-soft) 55%,transparent); box-shadow:inset 3px 0 var(--accent); border-radius:6px; padding-left:14px; content-visibility:visible; }
  .plain { white-space:pre-wrap }
  .user { display:flex; justify-content:flex-end; align-items:flex-end; gap:5px; padding:24px 0 16px }
  .question { max-width:min(90%,600px); background:var(--panel); padding:12px 17px; border-radius:17px 17px 5px 17px; line-height:1.55 }
  .files { display:flex; flex-wrap:wrap; gap:6px; margin-bottom:6px }
  .files button { min-width:0; max-width:100%; display:flex; align-items:center; gap:5px; font-size:12px; background:var(--raised); border:1px solid var(--line); border-radius:7px; padding:4px 7px }
  .files button:hover { color:var(--accent) }
  .copy { height:25px; min-height:25px; width:25px; opacity:0; order:-1 }
  .assistant .copy { position:absolute; bottom:1px; right:1px; background:var(--raised); border:1px solid var(--line) }
  .assistant:hover .copy, article:focus-within .copy, .user:hover .copy { opacity:1 }
  .copy:focus-visible { outline-offset:-2px }
  .tool { font-size:13px; line-height:1.5; padding:2px 0; contain-intrinsic-block-size:auto 36px; }
  summary { display:flex; list-style:none; gap:8px; min-height:30px; align-items:center; border-radius:6px; cursor:pointer; color:var(--muted) }
  summary:hover { color:var(--text) }
  summary:focus-visible { outline-offset:-2px }
  summary :global(svg) { flex-shrink:0; }
  summary .z-clip { font-family:var(--mono) }
  .result { flex:none; font:12px/1.4 var(--mono) }
  .failed .result { color:var(--danger) }
  details[open] :global(.disclosure) { transform:rotate(90deg) }
  .log { background:var(--panel); padding:12px 14px; border-radius:10px; margin:4px 0 8px }
  .log .z-mute { font-size:12px; margin-bottom:6px }
  pre { font:13px/1.6 var(--mono); white-space:pre-wrap; margin:0; max-height:40vh; overflow:auto }
  pre.command { font-weight:600; margin-bottom:3px }
  .label { font-weight:600; margin-bottom:8px; font-size:14px; color:var(--muted) }
  .plan { padding:15px 0 15px 16px; border-left:2px solid var(--line); font-size:.94em }
</style>
