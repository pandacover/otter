<script lang="ts">
  import ShieldQuestion from 'lucide-svelte/icons/shield-question-mark'
  import { call } from '../bridge'
  import { reason, type PendingRequest, type Thread } from '../session'
  import { describe, response } from './request'

  let { request, thread, refresh }: {
    request: PendingRequest
    thread: Thread
    refresh: () => void
  } = $props()

  const info = $derived(describe(request))
  let values = $state<string[]>([])
  let sending = $state('')
  let error = $state('')
  const labels: Record<string, string> = { accept: 'Allow once', submit: 'Send answers', decline: 'Decline', cancel: 'Cancel' }
  async function answer(decision: string) {
    if (sending || request.threadId !== thread.id || thread.status === 'stopping') return
    const payload = response(request, decision, values)
    if (!payload) return
    sending = decision
    error = ''
    try {
      await call('session', 'answer', payload)
    } catch (err) {
      error = reason(err)
      sending = ''
    }
    refresh()
  }
</script>

<section aria-label={info.title} aria-busy={!!sending}>
  <div class="z-flex heading"><ShieldQuestion size={18}/>{info.title}</div>
  <div class="z-mute">{thread.title} · {thread.readOnly ? 'Read only' : 'Workspace write'}</div>
  <div class="path">{info.cwd || thread.cwd}</div>
  {#if info.reason}<p>{info.reason}</p>{/if}
  {#if info.command}<pre>{info.command}</pre>{/if}
  {#if info.scope}<pre>{info.scope}</pre>{/if}
  {#if info.permission}<p>Access applies to this turn only.</p>{/if}
  {#if info.files && !info.scope}<p>Codex has not supplied a destination. Review the request details before allowing edits.</p>{/if}
  {#if info.canSubmit}
    {#each info.questions as question, i}
      <fieldset disabled={!!sending}>
        <legend>{question.header}</legend>
        <label for={'answer-' + request.requestId + '-' + i}>{question.text}</label>
        {#each question.options as option}
          <button class="choice" aria-pressed={values[i] === option.label} onclick={() => values[i] = option.label}>
            <strong>{option.label}</strong>
            {#if option.description}<span class="z-mute">{option.description}</span>{/if}
          </button>
        {/each}
        <input class="z-field" id={'answer-' + request.requestId + '-' + i} autocomplete="off" spellcheck="false"
          type={question.secret ? 'password' : 'text'} bind:value={values[i]}
          placeholder={question.options.length ? 'Or write an answer' : 'Your answer'}/>
      </fieldset>
    {/each}
  {:else}
    <details><summary>Request details</summary><pre>{JSON.stringify(request.params, null, 2)}</pre></details>
  {/if}
  {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
  <div class="actions">
    {#each info.decisions as decision}
      <button class={decision === 'accept' || decision === 'submit' ? 'z-primary' : 'z-btn'}
        disabled={!!sending || thread.status === 'stopping' || !response(request, decision, values)}
        onclick={() => answer(decision)}>
        {sending === decision ? 'Sending…' : info.permission && decision === 'accept' ? 'Allow for this turn' : labels[decision]}
      </button>
    {:else}
      <span class="z-mute">No supported response. Stop this run to dismiss the request.</span>
    {/each}
  </div>
</section>

<style>
  section { border:1px solid color-mix(in srgb,var(--accent) 32%,var(--line)); background:var(--raised); padding:18px; border-radius:15px; font-size:14px; line-height:1.55; overflow-wrap:anywhere; animation:z-in .14s ease-out }
  .heading { font-size:16px; font-weight:600; margin-bottom:4px }
  .heading :global(svg) { color:var(--accent) }
  .path { font:12px/1.5 var(--mono); margin-top:5px; color:var(--muted) }
  pre { white-space:pre-wrap; unicode-bidi:plaintext; max-height:36vh; overflow:auto; font:13px/1.6 var(--mono); background:var(--panel); padding:12px; border-radius:8px; }
  p { margin:12px 0; white-space:pre-wrap }
  details { margin-top:12px; }
  summary { cursor:pointer; color:var(--muted); font-size:13px }
  fieldset { border:none; padding:0; margin:16px 0; min-width:0 }
  legend { padding:0; font-weight:600 }
  label { display:block; margin-bottom:10px }
  .choice, input { display:block; width:100%; margin-top:7px }
  .choice { padding:8px 10px; border-radius:8px; text-align:left; border:1px solid var(--line) }
  .choice:hover { background:var(--hover) }
  .choice span { display:block }
  .choice[aria-pressed=true] { background:var(--accent-soft); border-color:var(--accent) }
  .actions { display:flex; flex-wrap:wrap; gap:8px; margin-top:16px }
</style>
