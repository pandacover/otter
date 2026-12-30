<script lang="ts">
  import { onDestroy } from 'svelte'
  import { Columns2, Images, Layers, X } from 'lucide-svelte'

  let {frame,start,fps,playing,speed,hidden,notify}:{
    frame:number;start:number;fps:number;playing:boolean;speed:number;hidden:boolean;notify:(s:string)=>void
  }=$props()
  let url=$state(''), video=$state(false), side=$state(true)
  let opacity=$state(.5), offset=$state(0), duration=$state(0)
  let input=$state<HTMLInputElement>()!, player=$state<HTMLVideoElement>()
  function clear(){
    if(url) URL.revokeObjectURL(url)
    url=''
    duration=offset=0
  }
  onDestroy(clear)
  function load(){
    const file=input.files?.[0]
    if(!file)return
    clear()
    video=file.type.startsWith('video/')
    url=URL.createObjectURL(file)
    input.value=''
  }
  function failed(){
    if(!url)return
    clear()
    notify('Cannot decode this reference. Try a PNG or H.264 MP4.')
  }
  $effect(()=>{
    const clip=player
    if(!video||!url||!clip||!duration)return
    const requested=(frame-start)/fps+(offset||0)
    const time=Math.min(Math.max(0,requested),duration)
    if(hidden||!playing||requested<0||requested>=duration){
      clip.pause()
      clip.currentTime=time
      return
    }
    clip.playbackRate=speed
    if(Math.abs(clip.currentTime-time)>1/fps||clip.paused)clip.currentTime=time
    if(clip.paused)void clip.play().catch(()=>{})
  })
</script>

<input hidden type="file" accept="image/*,video/*" bind:this={input} onchange={load}/>
{#if url&&!hidden}
  <div class={['media',{side}]} style:opacity={side?1:opacity}>
    {#key url}
      {#if video}
        <video bind:this={player} src={url} muted playsinline preload="auto" onerror={failed}
          onloadedmetadata={e=>duration=e.currentTarget.duration}></video>
      {:else}
        <img src={url} alt="Animation reference" onerror={failed}/>
      {/if}
    {/key}
  </div>
{/if}
<div class={['reference',{open:!!url}]} style:display={hidden?'none':undefined}>
  <button title="Open a reference image or video" onclick={()=>input.click()}><Images size={15}/>{#if !url}Reference{/if}</button>
  {#if url}
    <button aria-pressed={side} title="Side by side" onclick={()=>side=true}><Columns2 size={15}/></button>
    <button aria-pressed={!side} title="Transparent overlay" onclick={()=>side=false}><Layers size={15}/></button>
    {#if !side}
      <input aria-label="Reference opacity" type="range" min="0" max="1" step=".01" bind:value={opacity}/>
    {/if}
    {#if video}
      <label title="Video time at the first animation frame">Offset
        <input type="number" aria-label="Reference offset in seconds" step={1/fps} max={duration} bind:value={offset}/> s
      </label>
    {/if}
    <button title="Close reference" onclick={clear}><X size={15}/></button>
  {/if}
</div>

<style>
  .media{position:absolute;inset:0;pointer-events:none}
  .media.side{right:50%;background:#121418;border-right:1px solid var(--sw-line)}
  .media>*{display:block;object-fit:contain;width:100%;height:100%}
  :global(.sw-viewport):has(.media.side)>:global(canvas){width:50%;left:50%}
  .reference{position:absolute;right:12px;bottom:12px;display:flex;align-items:center;gap:2px;flex-wrap:wrap;
    background:#1b1f28e8;border:1px solid var(--sw-line);border-radius:9px;color:#e9ebf0;padding:3px;font-size:11px}
  .open{z-index:1;max-width:calc(100% - 24px)}
  .reference button,label{display:flex;align-items:center;gap:5px;padding:6px;border-radius:6px}
  .reference button:hover,.reference button[aria-pressed=true]{background:#ffffff16;color:var(--sw-blue)}
  input[type=range]{width:70px;accent-color:var(--sw-blue)}
  input[type=number]{width:54px;background:#121418;color:inherit;font:inherit;padding:3px;border-radius:4px}
</style>
