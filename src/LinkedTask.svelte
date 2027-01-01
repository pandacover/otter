<script lang="ts">
  import { ArrowUpRight, GitFork, MessageSquare } from 'lucide-svelte'
  import { threadLabel, type Thread } from './session'
  let { child, open }: {child:Thread;open:(id:string)=>void} = $props()
</script>
<button role="menuitem" title={threadLabel(child)} onclick={()=>open(child.id)}>
  {#if child.forkTurnId}<GitFork size={16}/>{:else}<MessageSquare size={16}/>{/if}
  <span class="z-fill z-clip" dir="auto">{threadLabel(child)}</span>
  {#if child.forkTurnId}<small>Fork</small>{/if}
  <ArrowUpRight size={14}/>
</button>
<style>
  button {display:flex;align-items:center;gap:.625rem;border-radius:.5rem;width:100%;height:2rem;padding:0 .5rem;text-align:left;font-size:.875rem;font-weight:500}
  button:hover {background:var(--hover)}
  small,button :global(svg) {flex:none;color:var(--muted)}
  small {font-size:.6875rem}
</style>
