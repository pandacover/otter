<script lang="ts">
  import { untrack } from 'svelte'
  import { Gamepad2, X, Play, Pause, Unlink } from 'lucide-svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene } from './scene'

  let {scene,threadId,busy,frame,seek,close}:{
    scene:Scene;threadId:string;busy:boolean;frame:number;seek:(n:number)=>void;close:()=>void
  }=$props()
  type Clip={name:string;seconds:number;tracks:number;samples:number}
  type Report={snapshot:string;engine:string;meshes:number;rigs:number;clips:Clip[]}
  type Feedback={time:number;clip:string;issue:string;playing:boolean}
  type Preview={path?:string;report:Report;feedback?:Feedback}
  type Action='connect'|'validate'|'publish'|'unlink'|'control'
  let result=$state.raw<Preview|null>(null)
  let pending=$state(''), error=$state(''), clip=$state(''), auto=$state(false)
  let serial=0, polling=false
  const ticket=$derived(scene.ticket)
  const locked=$derived(busy||!!pending)
  const report=$derived(result?.report)
  const selection=$derived(report?.clips.find(c=>c.name===clip))
  const stale=$derived(!!report&&(scene.snapshot!==report.snapshot||!!scene.deltas?.length))
  const feedback=$derived(result?.feedback)
  const fps=$derived(scene.playback?.fps??24)
  const start=$derived(scene.playback?.start??scene.start)
  const gameFrame=$derived(Math.round((feedback?.time??0)*fps)+start)

  function request(action:string, playing=false){
    const {session,file,snapshot}=scene
    return call<Preview|null>('studio','godot',{threadId,session,ticket,file,scene:scene.scene,
      snapshot,action,clip,time:(frame-start)/fps,playing})
  }
  function show(value:Preview|null){
    result=value
    if(!value?.report.clips.some(c=>c.name===clip))clip=value?.report.clips[0]?.name??''
  }
  async function poll(initial=false){
    if(polling||pending||(!initial&&!result?.path))return
    const token=serial
    polling=true
    try{
      const value=await request('status')
      if(token===serial)show(value)
    }catch(e){
      if(token===serial&&initial)error=reason(e)
    }finally{
      if(token===serial)polling=false
    }
  }
  async function run(action:Action,playing=false){
    if(pending)return
    const token=++serial
    pending=action
    polling=false
    error=''
    if(action==='unlink')auto=false
    try{
      const value=await request(action,playing)
      if(token===serial&&(value||action==='unlink'))show(value)
    }catch(e){
      if(token===serial){error=reason(e);auto=false}
    }finally{
      if(token===serial)pending=''
    }
  }
  $effect(()=>{
    if(!ticket)return
    untrack(()=>{
      serial++
      polling=auto=false
      pending=error=''
      show(null)
      void poll(true)
    })
    const timer=setInterval(()=>void poll(),650)
    return ()=>{serial++;clearInterval(timer)}
  })
  $effect(()=>{
    if(!auto||!result?.path||locked||!stale)return
    // Wait for a burst of edits to settle before asking Blender to bake them.
    const revision=scene.revision
    const timer=setTimeout(()=>{if(scene.revision===revision)void run('publish')},1200)
    return ()=>clearTimeout(timer)
  })
</script>

<aside class="sw-creation" aria-label="Godot preview">
  <div class="sw-title sw-line">
    <Gamepad2/><span class="z-fill">Godot preview</span>
    <button class="sw-icon" aria-label="Close Godot preview" onclick={close}><X/></button>
  </div>
  <div class="body">
    {#if result?.path}
      <div class="sw-line">
        <strong class="z-fill">{feedback?'Game connected':'Waiting for game'}</strong>
        <button disabled={!!pending} onclick={()=>run('unlink')} title="Stop the link and keep the preview files"><Unlink/>Unlink</button>
      </div>
      <p>Instance this scene in a local debug game.</p>
      <code>{result.path}</code>
      <div class="sw-line">
        <button class="sw-primary" disabled={locked} onclick={()=>run('publish')}>Update preview</button>
        <label class="sw-line" title="Publish validated changes while this panel is open">
          <input type="checkbox" bind:checked={auto}/>Auto-update
        </label>
      </div>
      {#if auto}<p>Changes publish while this panel is open.</p>{/if}
    {:else}
      <strong>Test in Godot 4</strong>
      <p>Check meshes and play animation samples in a temporary headless project.</p>
      <button class="sw-primary" disabled={locked} onclick={()=>run('validate')}>Validate preview</button>
      <hr/>
      <strong>Live game preview</strong>
      <p>Choose project.godot to add a new folder with a scene, playback script and model. The project settings stay unchanged.</p>
      <button class="sw-btn" disabled={locked} onclick={()=>run('connect')}>Choose project and link</button>
    {/if}
    {#if pending}<p role="status">{pending==='connect'?'Linking project…':pending==='validate'||pending==='publish'?'Checking preview in Godot…':'Sending…'}</p>{/if}
    {#if error||feedback?.issue}<div role="alert">{error||feedback?.issue}</div>{/if}
    {#if report}
      <hr/>
      <strong>{stale?'Preview out of date':'Checked in Godot '+report.engine}</strong>
      <div class="sw-detail"><span>Meshes</span><b>{report.meshes}</b></div>
      <div class="sw-detail"><span>Skeletons</span><b>{report.rigs}</b></div>
      {#if selection}
        <select aria-label="Godot animation" bind:value={clip}>
          {#each report.clips as c}<option value={c.name}>{c.name}</option>{/each}
        </select>
        <p>{selection.seconds.toFixed(2)} s · {selection.tracks} tracks · {selection.samples} poses</p>
        {#if result?.path}
          <div class="sw-line">
            <button class="sw-btn" disabled={locked||stale} onclick={()=>run('control',true)}><Play/>Play from {frame}</button>
            <button class="sw-btn" disabled={locked||stale} onclick={()=>run('control',false)}><Pause/>Hold at {frame}</button>
          </div>
          {#if feedback?.clip}
            <p>{feedback.clip} · {feedback.playing?'Playing':'Stopped'} at frame {gameFrame}</p>
            <button class="sw-btn" disabled={locked||stale||!scene.playback} onclick={()=>seek(gameFrame)}>Use game frame</button>
          {/if}
        {/if}
      {:else}
        <p>Static model · No animation in this preview.</p>
      {/if}
    {/if}
  </div>
</aside>

<style>
  aside{width:304px;display:flex;flex-direction:column;min-height:0;background:var(--sw-panel);border-left:1px solid var(--sw-line)}
  .body{display:grid;grid-template-columns:minmax(0,1fr);align-content:start;gap:11px;overflow:auto;padding:14px;overscroll-behavior:contain;font-size:12px;line-height:1.45;overflow-wrap:anywhere}
  p{margin:0}
  code{user-select:text;font:11px/1.5 var(--mono);color:var(--sw-blue)}
  select{color:inherit;background:#242933;border:1px solid var(--sw-line);padding:6px;border-radius:6px}
  hr{border:0;border-top:1px solid var(--sw-line);width:100%;margin:2px 0}
  [role=alert]{color:#ffabab}
</style>
