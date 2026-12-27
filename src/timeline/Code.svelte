<script lang="ts">
  import Copy from 'lucide-svelte/icons/copy'
  import PanelsTopLeft from 'lucide-svelte/icons/panels-top-left'
  import type { ThemedTokenWithVariants } from 'shiki'
  let { language, text, preview, copy, streaming, final }: {
    language: string
    text: string
    preview: (html: string) => void
    copy: (text: string) => void
    streaming: boolean
    final: boolean
  } = $props()

  let visible = $state(false)
  let lines = $state.raw<ThemedTokenWithVariants[][]>()
  function observe(node: HTMLElement) {
    if (typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(([entry]) => { visible = entry.isIntersecting })
    observer.observe(node)
    return () => observer.disconnect()
  }
  $effect(() => {
    lines = undefined
    if (streaming || !visible || !language || text.length > 12000) return
    const source = text
    const lang = language
    let disposed = false
    const timer = setTimeout(async () => {
      try {
        const { highlight } = await import('./highlight')
        if (disposed) return
        const result = await highlight(lang, source)
        if (!disposed) lines = result
      } catch {
        // Plain text is always usable, even for grammars unsupported on this runtime.
      }
    }, 180)
    return () => { disposed = true; clearTimeout(timer) }
  })
</script>

<div class="fence" {@attach observe}>
  <div class="toolbar">
    <span class="z-fill">{language || 'Text'}</span>
    {#if language === 'html'}
      <button class="z-btn" onclick={() => preview(text)}><PanelsTopLeft size={14}/>Preview</button>
    {/if}
    {#if final && !streaming}
      <button class="z-icon" title="Copy code" aria-label="Copy code" onclick={() => copy(text)}><Copy size={14}/></button>
    {/if}
  </div>
  <pre><code>{#if lines}{#each lines as line, i}{#if i > 0}{'\n'}{/if}{#each line as token}<span style:color={`light-dark(${token.variants.light.color},${token.variants.dark.color})`}>{token.content}</span>{/each}{/each}{:else}{text}{/if}</code></pre>
</div>

<style>
  .fence { border-radius: 12px; background: var(--panel); border: 1px solid var(--line); overflow: hidden; }
  .toolbar { display:flex; align-items:center; min-height:37px; gap:4px; padding: 4px 6px 4px 16px; font-size:12px; font-weight:500; color:var(--muted); }
  .z-btn { font-size:12px; padding:4px 8px; min-height:26px }
  pre { margin:0; padding:3px 16px 16px; overflow:auto; max-height: 48vh; }
  code { font: .87em/1.55 var(--mono); tab-size: 4 }
</style>
