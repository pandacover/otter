<script lang="ts">
  import { ChevronRight, FileCode2, MessageSquarePlus } from 'lucide-svelte'
  import { untrack } from 'svelte'
  import { call } from './bridge'
  import { reason } from './session'

  let { cwd, threadId, target, version, label, expanded, inspect, restore, locked }: {
    cwd: string
    threadId: string
    target: { mode: 'turn' | 'live' | 'branch' | 'commit' | 'staged' | 'unstaged'; path: string; id?: number }
    version: number
    label: string
    expanded: boolean
    inspect: () => void
    restore?: () => void
    locked: boolean
  } = $props()

  const name = $derived(target.path.split('/').at(-1)!)
  const directory = $derived(target.path.slice(0, -name.length))
  let open = $state(untrack(() => expanded))
  // The parent keys this preview by checkout, task, revision and file.
  // Fetch only on expansion and keep the full comment editor separate.
  async function read() {
    const result = await call<{text:string}>('git','diff',{cwd,threadId,...target})
    const lines: {number:string; code:string; kind:string}[] = []
    let before = 0, after = 0, added = 0, removed = 0, hunks = 0, total = 0
    for (const code of result.text.split(/\r?\n/)) {
      const hunk = code.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/)
      let number = '', kind = ''
      if (hunk) {
        before = Number(hunk[1])
        after = Number(hunk[2])
        if (!hunks++) continue
        kind = 'hunk'
      } else if (!hunks || !code) continue
      else if (code.startsWith('+')) {
        added++
        kind = 'add'
        number = String(after++)
      } else if (code.startsWith('-')) {
        removed++
        kind = 'remove'
        number = String(before++)
      } else if (code.startsWith(' ')) {
        before++
        number = String(after++)
      }
      total++
      if (lines.length < 100) lines.push({code,number,kind})
    }
    const language = target.path.split('.').pop()?.toLowerCase() ?? ''
    const tokens = await import('./timeline/highlight')
      .then(({highlight}) => highlight(language, lines.map(line => line.code.slice(1)).join('\n')))
      .catch(() => undefined)
    return {lines,added,removed,total,tokens}
  }
  let patch = $state.raw<ReturnType<typeof read>>()
  let loaded = -1
  $effect(() => {
    if (!open || loaded === version) return
    const current = version
    const next = untrack(read)
    // Keep the previous diff visible until its replacement is ready.
    let cancelled = false
    if (loaded < 0) patch = next
    const publish = () => {
      if (!cancelled) {
        loaded = current
        patch = next
      }
    }
    void next.then(publish,publish)
    return () => { cancelled = true }
  })
</script>

<div class="patch">
  <div class="bar z-flex">
    <button class="toggle z-flex z-fill" title={target.path} aria-expanded={open} onclick={()=>open=!open}>
      <ChevronRight size={13}/><FileCode2 size={14}/>
      <span class="z-flex z-fill"><span class="z-clip">{name}</span>{#if directory}<small class="z-clip">{directory}</small>{/if}</span>
      {#if open && patch}
        {#await patch then data}
          {#if data.added || data.removed}
            <span class="plus">+{data.added}</span><span class="minus">−{data.removed}</span>
          {/if}
        {:catch}{/await}
      {:else}
        <small>{label}</small>
      {/if}
    </button>
    {#if restore}<button class="restore" disabled={locked} onclick={restore}>Restore</button>{/if}
    <button class="z-icon" title="Full diff and line comments" aria-label={'Review and comment on '+target.path} onclick={inspect}><MessageSquarePlus size={14}/></button>
  </div>
  {#if open && patch}
    {#await patch}
      <p>Loading diff…</p>
    {:then data}
      {#if data.lines.length}
        <div class="code">
          {#each data.lines as line, i}
            {const tokens = $derived(data.tokens?.[i])}
            <div class={line.kind}><span class="num">{line.number}</span><span class="sign">{line.code[0]}</span>{#if tokens}{#each tokens as token}<span style:color={`light-dark(${token.variants.light.color},${token.variants.dark.color})`}>{token.content}</span>{/each}{:else}{line.code.slice(1)}{/if}</div>
          {/each}
        </div>
        {#if data.total>data.lines.length}<button class="more" onclick={inspect}>View full diff</button>{/if}
      {:else}
        <p>No text changes to preview.</p>
      {/if}
    {:catch error}
      <p class="z-danger">{reason(error)}</p>
    {/await}
  {/if}
</div>

<style>
  .patch {border:1px solid var(--line); border-radius:9px; overflow:hidden; margin:0 10px 12px 14px}
  .bar {background:var(--panel); gap:0; padding-right:4px}
  .toggle {padding:10px; font-size:12px; font-weight:550; text-align:left}
  .toggle[aria-expanded=true] :global(svg:first-child) {transform:rotate(90deg)}
  .toggle:hover {background:var(--hover)}
  .toggle:focus-visible {outline-offset:-2px}
  small,p,.more {font-size:12px; font-weight:400}
  small {color:var(--muted)}
  p,.more {margin:10px}
  .more:hover {text-decoration:underline}
  .code {font:12px/1.85 var(--display); overflow:auto; white-space:pre; padding:6px 0; tab-size:2}
  .code div {width:max-content; min-width:100%; padding-right:10px}
  .restore {font-size:12px;color:var(--muted);padding:4px 6px;border-radius:5px}
  .restore:enabled:hover {background:var(--hover);color:var(--text)}

  .sign {display:inline-block;width:1.45em;color:var(--muted);text-align:center}
  .num {position:sticky; left:0; display:inline-block; width:3.6em; text-align:right; padding-right:.65em; background:var(--bg); color:var(--muted); user-select:none}
  .add {background:#24bb651d}
  .add .num {box-shadow:inset 3px 0 #33a565;background:light-dark(#d5f0de,#1a3f2a)}
  .remove .num {box-shadow:inset 3px 0 #e45252;background:light-dark(#f8dcdc,#482526)}
  .remove .sign {color:var(--danger)}
  .add .sign {color:light-dark(#177442,#79d598)}
  .remove {background:#eb514b18}
  .hunk {color:var(--muted);background:var(--hover)}
  .plus,.minus {font:12px var(--display)}
  .plus {color:light-dark(#177442,#79d598)}
  .minus {color:var(--danger)}
</style>
