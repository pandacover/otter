<script lang="ts">
  import ShieldQuestion from 'lucide-svelte/icons/shield-question-mark'
  import { call } from '../bridge'
  import { reason, type PendingRequest, type Thread } from '../session'
  import { describe, response } from './request'
  import { permissionLabel } from '../permissions'

  let { request, thread, refresh }: {
    request: PendingRequest
    thread: Thread
    refresh: () => void
  } = $props()

  const info = $derived(describe(request))
  let values = $state<string[]>([])
  let sending = $state('')
  let error = $state('')
  let opened = $state(false)
  const labels = $derived<Record<string, string>>({
    accept: info.url ? 'Done' : info.permission ? 'Allow for this turn' : info.files && info.scope ? 'Allow write access' : 'Allow once',
    acceptForSession: 'Allow for session',
    submit: info.mcp && !info.questions.length ? 'Confirm' : 'Send answers',
    decline: 'Decline', cancel: info.mcp || info.canSubmit ? 'Cancel' : 'Stop turn'
  })
  async function openLink() {
    try {
      await call('shell', 'open', { path: info.url })
      opened = true
      error = ''
    } catch (err) { error = reason(err) }
  }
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
  <div class="z-mute">{thread.title} · {permissionLabel(thread)}</div>
  {#if request.agent}<b title={request.agent.id}>Subagent · {request.agent.name}</b>{/if}
  <div class="path">{info.cwd || request.agent?.cwd || thread.cwd}</div>
  {#if info.reason}<p>{info.reason}</p>{/if}
  {#if info.destination}<pre>{info.destination}</pre>{/if}
  {#if info.process}<div>Process item · {info.process}</div>{/if}
  {#if info.command}<pre>{info.command}</pre>{/if}
  {#if info.url}
    <pre>{info.url}</pre>
    <button class="z-btn" disabled={!!sending || !!request.blockedReason} onclick={openLink}>Open in browser</button>
  {/if}
  {#if info.scope}<pre>{info.scope}</pre>{/if}
  {#if info.changes}<pre>{info.changes}</pre>{/if}
  {#if info.files && info.scope}<p>Codex requests write access under this folder for the rest of the session.</p>{/if}
  {#if info.sessionScope}<p class="z-mute">{info.sessionScope}</p>{/if}
  {#if request.blockedReason}<p>{request.blockedReason}</p>{/if}
  {#if info.canSubmit}
    {#each info.questions as question, i}
      <fieldset disabled={!!sending}>
        {#if question.header !== question.text}<legend>{question.header}</legend>{/if}
        <label for={'answer-' + request.requestId + '-' + i}>{question.text}{question.optional ? ' (optional)' : ''}</label>
        {#each question.options as option, n}
          <button class="choice" aria-pressed={values[i] === option.label} onclick={() => values[i] = option.label}>
            <span class="number" aria-hidden="true">{n+1}</span><strong>{option.label}</strong>
            {#if option.description}<span class="z-mute">{option.description}</span>{/if}
          </button>
        {/each}
        <input class="z-field" id={'answer-' + request.requestId + '-' + i} autocomplete="off" spellcheck="false"
          type={question.secret ? 'password' : 'text'} bind:value={values[i]}
          placeholder={question.type || (question.options.length ? 'Or write an answer' : 'Your answer')}/>
      </fieldset>
    {/each}
  {:else}
    <details><summary>Request details</summary><pre>{JSON.stringify(request.params, null, 2)}</pre></details>
  {/if}
  {#each info.decisions.filter(d => info.rules.has(d)) as rule}
    <details>
      <summary>{info.rules.get(rule)}…</summary>
      <p>This updates Codex policy beyond this session.</p>
      <button class="z-btn" disabled={!!sending || thread.status === 'stopping'} onclick={() => answer(rule)}>Save permanent rule</button>
    </details>
  {/each}
  {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
  <div class="actions">
    {#each info.decisions.filter(d => !info.rules.has(d)) as decision}
      <button class={decision === 'accept' || decision === 'submit' ? 'z-primary' : 'z-btn'}
        disabled={!!sending || thread.status === 'stopping' || (decision === 'accept' && !!info.url && !opened) || !response(request, decision, values)}
        onclick={() => answer(decision)}>
        {sending === decision ? 'Sending…' : labels[decision]}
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
  .path { font:12px/1.5 var(--display); margin-top:5px; color:var(--muted) }
  pre { white-space:pre-wrap; unicode-bidi:plaintext; max-height:36vh; overflow:auto; font:13px/1.6 var(--display); background:var(--panel); padding:12px; border-radius:8px; }
  p { margin:12px 0; white-space:pre-wrap }
  details { margin-top:12px; }
  summary { cursor:pointer; color:var(--muted); font-size:13px }
  fieldset { border:none; padding:0; margin:16px 0; min-width:0 }
  legend { padding:0; font-weight:600 }
  label { display:block; margin-bottom:10px }
  .choice, input { display:block; width:100%; margin-top:7px }
  .choice { display:grid; grid-template-columns:24px 1fr; column-gap:10px; padding:8px 10px; border-radius:8px; text-align:left; border:1px solid var(--line) }
  .choice:hover { background:var(--hover) }
  .choice .number {grid-row:1/3; align-self:center; text-align:center; border-radius:5px; border:1px solid var(--edge); font:12px/22px var(--display)}
  .choice strong {font-weight:550}
  .actions .z-primary {order:1}
  .choice[aria-pressed=true] { background:var(--accent-soft); border-color:var(--accent) }
  .actions { display:flex; justify-content:flex-end; flex-wrap:wrap; gap:8px; margin-top:16px }
</style>
