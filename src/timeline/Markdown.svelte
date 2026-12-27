<script lang="ts">
  import Code from './Code.svelte'
  import { renderBlocks } from './markdown'
  import { call } from '../bridge'

  let { text, preview, copy, file, streaming = false, final = false }: {
    file: (href: string, anchor: HTMLElement) => void
    text: string
    streaming?: boolean
    final?: boolean
    preview: (html: string) => void
    copy: (text: string) => void
  } = $props()

  function links(node: HTMLElement) {
    const handle = (event: MouseEvent) => {
      const button = event.target instanceof Element && event.target.closest('button')
      if (!button || !button.title) return
      const path = button.title
      if (/^https:\/\//i.test(path)) {
        void call('shell', 'open', { path }).catch(() => copy(path))
      } else if (/^(?![a-z]:[\\/])[a-z][a-z\d+.\-]*:|^#/i.test(path)) copy(path)
      else file(path, button)
    }
    node.addEventListener('click', handle)
    return () => node.removeEventListener('click', handle)
  }
</script>

<div class="markdown">
  {#each renderBlocks(text) as block}
    {#if block.kind === 'code'}
      <Code language={block.language} text={block.text} {preview} {copy} {streaming} {final}/>
    {:else}
      <div class="prose" {@attach links}>
        {#each block.parts as part}{@html part}{/each}
      </div>
    {/if}
  {/each}
</div>

<style>
  .markdown { display:grid; grid-template-columns:minmax(0,1fr); gap:1em; overflow-wrap:anywhere; }
  .prose :global(:is(h1,h2,h3,h4,h5,h6)) { font-family:var(--display); line-height:1.3; font-size:1.05em; font-weight:630; letter-spacing:-.015em; margin:1.35em 0 .5em; }
  .prose :global(h1) { font-size:1.35em }
  .prose :global(h2) { font-size:1.18em }
  .prose :global(strong) { font-weight:630 }
  .prose :global(:is(p,ul,ol,blockquote,pre,table)) { margin:.78em 0; }
  .prose :global(:is(ul,ol)) { padding-left:1.45em }
  .prose :global(li + li) { margin-top:.3em }
  .prose :global(li::marker) { color:var(--muted) }
  .prose :global(li > p) { margin:.24em 0 }
  .prose :global(code) { font:.88em/1.55 var(--display); background:var(--panel); border-radius:5px; padding:.12em .29em; }
  .prose :global(pre) { background:var(--panel); border-radius:9px; padding:12px 15px; overflow:auto; }
  .prose :global(blockquote) { padding-left:1em; border-left:3px solid var(--line); color:var(--muted) }
  .prose :global(hr) { margin:1.5em 0; border:none; border-top:1px solid var(--line) }
  .prose :global(table) { display:block; overflow:auto; border-collapse:collapse; text-align:left; font-size:.92em }
  .prose :global(:is(td,th)) { padding:.45em .85em; border-bottom:1px solid var(--line); min-width:6em; }
  .prose :global(th) { background:var(--panel); font-weight:600 }
  .prose :global(button) { user-select:text; color:var(--accent); text-decoration:underline; text-decoration-color:var(--line); text-underline-offset:3px; text-align:inherit; }
  .prose :global(button.workspace-file) {text-decoration:none; border:1px solid var(--line); border-radius:6px; padding:2px 7px; background:var(--panel); font-size:.91em; max-width:100%; overflow-wrap:anywhere}
  .prose :global(button.workspace-file)::after {content:'⌄'; display:inline-block; margin-left:7px; transform:translateY(-2px)}
  .prose :global(button.workspace-file:hover) {background:var(--hover); color:var(--text)}
  .prose :global(button:hover) { text-decoration-color:currentColor }
  .prose > :global(:first-child) { margin-top:0 }
  .prose > :global(:last-child) { margin-bottom:0 }
</style>
