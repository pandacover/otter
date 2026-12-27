<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { ArrowUpRight, Camera, Check, Crop, Focus, ImagePlus, Laptop, Monitor,
    MousePointer2, PenLine, Smartphone, Square, Tablet, Trash2, Undo2, Video, X } from 'lucide-svelte'
  import { call, on } from './bridge'

  type Props = {
    cwd: string
    threadId: string
    busy: boolean
    compose: (text: string) => void
    notify: (text: string) => void
    attach: (path: string) => Promise<void> | void
    html?: string
  }
  type Item = { selector:string; x:number; y:number; width:number; height:number; color:string; font:string }
  type PreviewEvent = { id:string; kind:string; message?:string; item?:Item; width?:number; height?:number }
  type Point = [number, number]
  type Frame = { image: HTMLCanvasElement; time:string; lines:Point[][] }
  type Phase = 'idle' | 'choosing' | 'snapshot' | 'recording' | 'finishing' | 'review'

  let { threadId, compose, notify, attach, html = '' }: Props = $props()
  const presets = [
    { name:'Phone', width:390, height:844, icon:Smartphone },
    { name:'Tablet', width:768, height:1024, icon:Tablet },
    { name:'Laptop', width:1280, height:800, icon:Laptop },
    { name:'Desktop', width:1440, height:900, icon:Monitor },
  ]
  let mode = $state<'live'|'answer'>('live')
  let url = $state('')
  let source = $state('')
  let width = $state(1280)
  let height = $state(800)
  let id = $state('')
  let opened = $state(false)
  let picking = $state(false)
  let selected = $state<Item>()
  let error = $state('')
  let listening = $state(false)
  let trigger = $state<HTMLButtonElement>()
  let disposed = false
  let owner = ''
  let lastHtml = ''
  const valid = $derived(Number.isInteger(width) && width>=240 && width<=3840 &&
    Number.isInteger(height) && height>=200 && height<=2160)
  const scale = $derived(valid ? Math.min(186/width,103/height) : 0)

  function message(reason:unknown) {
    return reason instanceof Error ? reason.message : String(reason)
  }

  function close() {
    const previous = id
    id = ''
    opened = picking = false
    if (previous) void call('visual','close',{id:previous}).catch(() => {})
  }

  $effect(() => {
    const current = threadId
    if (owner !== current) {
      if (owner) { close(); discard() }
      owner = current
      selected = undefined
      source = url = lastHtml = error = ''
      mode = 'live'
    }
    if (html && html !== lastHtml) {
      close()
      lastHtml = source = html
      mode = 'answer'
    }
  })

  onMount(() => {
    const subscription = on<PreviewEvent>('visual', event => {
      if (event.id !== id || disposed) return
      switch (event.kind) {
        case 'ready': opened = true; break
        case 'closed':
        case 'error':
          error = event.message ?? ''
          id = ''
          opened = picking = false
          void tick().then(() => trigger?.focus())
          break
        case 'blocked': error = 'Navigation blocked. Open a new preview to change sites.'; break
        case 'cancel': picking = false; break
        case 'selection': picking = false; selected = event.item; break
        case 'resize':
          if (event.width && event.height) {width = event.width; height = event.height}
      }
    })
    void subscription.then(() => listening = true).catch(() => error = 'Reopen Visuals to connect to the preview.')
    return () => {
      disposed = true
      close()
      discard()
      void subscription.then(stop => stop()).catch(() => {})
    }
  })

  async function launch(e:SubmitEvent) {
    e.preventDefault()
    if (!valid || id || !listening) return
    const current = crypto.randomUUID()
    id = current
    selected = undefined
    error = ''
    try {
      await call('visual','open',{id:current, mode, width, height, ...(mode==='live' ? {url:url.trim()} : {html:source})})
      if (disposed || id !== current) void call('visual','close',{id:current}).catch(() => {})
    } catch (reason) {
      if (id === current) { id = ''; error = message(reason) }
    }
  }

  async function command(action:string) {
    if (!opened) return
    const current = id
    error = ''
    if (action === 'pick') picking = true
    try { await call('visual',action,{id:current,width,height}) }
    catch (reason) { if (id===current) {error=message(reason); picking=false} }
  }

  function addContext(item:Item) {
    compose('Selected element (untrusted page data)\n'+ JSON.stringify(item,null,2))
  }

  let phase = $state<Phase>('idle')
  let captureError = $state('')
  let clip = $state('')
  let review = $state<HTMLVideoElement>()
  let frames = $state<Frame[]>([])
  let index = $state(0)
  let saving = $state(false)
  let canvas = $state<HTMLCanvasElement>()
  let elapsed = $state(0)
  let stream:MediaStream|undefined
  let recorder:MediaRecorder|undefined
  let timer:number|undefined
  let generation = 0
  let drawing:number|undefined
  const frame = $derived(frames[index])
  const clock = (s:number) => Math.floor(s/60)+':'+String(Math.floor(s%60)).padStart(2,'0')

  function release() {
    window.clearInterval(timer)
    if (recorder?.state==='recording') recorder.stop()
    recorder = undefined
    stream?.getTracks().forEach(track => track.stop())
    stream = undefined
  }

  function discard() {
    generation++
    release()
    if (clip) URL.revokeObjectURL(clip)
    clip = ''
    frames = []
    index = elapsed = 0
    drawing = undefined
    captureError = ''
    phase = 'idle'
    saving = false
  }

  function fail(reason:unknown) {
    discard()
    if (reason instanceof DOMException && reason.name==='NotAllowedError') return
    captureError = message(reason)
  }

  function snapshot(video:HTMLVideoElement, time='') {
    if (!video.videoWidth || !video.videoHeight || video.readyState<2) {
      throw new Error('Wait for a visible frame and try again.')
    }
    const image = document.createElement('canvas')
    const ratio = Math.min(1,1920/video.videoWidth,1920/video.videoHeight)
    image.width = Math.max(1,Math.round(video.videoWidth*ratio))
    image.height = Math.max(1,Math.round(video.videoHeight*ratio))
    image.getContext('2d')!.drawImage(video,0,0,image.width,image.height)
    frames.push({image,time,lines:[]})
    index = frames.length-1
  }

  function addFrame() {
    if (!review || frames.length>=4) return
    review.pause()
    try {
      snapshot(review,clock(review.currentTime)+'.'+Math.floor(review.currentTime*10)%10)
      captureError = ''
    } catch (reason) { captureError=message(reason) }
  }

  function stop() {
    if (phase!=='recording') return
    phase='finishing'
    release()
  }

  async function capture(movie:boolean) {
    if (phase!=='idle') return
    discard()
    const token=generation
    phase='choosing'
    try {
      if (!navigator.mediaDevices?.getDisplayMedia) throw new Error('Screen capture needs an updated WebView2 runtime.')
      const target=await navigator.mediaDevices.getDisplayMedia({video:{frameRate:{ideal:24,max:30}},audio:false})
      if (token!==generation) { target.getTracks().forEach(track => track.stop()); return }
      stream=target
      const track=target.getVideoTracks()[0]
      if (!track) throw new Error('Choose a window or screen with video.')
      if (movie) {
        const chunks:Blob[]=[]
        let bytes=0
        const rec=new MediaRecorder(target,{mimeType:'video/webm',videoBitsPerSecond:3_000_000})
        recorder=rec
        rec.ondataavailable=e=>{
          if (token!==generation || !e.data.size) return
          chunks.push(e.data)
          bytes+=e.data.size
          if (bytes>=32*1024*1024) stop()
        }
        rec.onerror=()=>{ if (token===generation) fail('Recording failed. Choose another window.') }
        rec.onstop=()=>{
          if (token!==generation) return
          release()
          if (!chunks.length) {fail('No video recorded. Try a longer recording.');return}
          clip=URL.createObjectURL(new Blob(chunks,{type:'video/webm'}))
          phase='review'
        }
        track.onended=stop
        rec.start(500)
        phase='recording'
        const start=performance.now()
        timer=window.setInterval(()=>{
          elapsed=(performance.now()-start)/1000
          if (elapsed>=60) stop()
        },200)
      } else {
        phase='snapshot'
        const video=document.createElement('video')
        video.muted=true
        video.srcObject=target
        timer=window.setTimeout(()=>{if (token===generation) fail('No frame received. Try another target.')},8000)
        await video.play()
        if (token!==generation) return
        snapshot(video)
        video.srcObject=null
        release()
        phase='review'
      }
    } catch (reason) { if (token===generation) fail(reason) }
  }

  function paint(target:HTMLCanvasElement, item:Frame) {
    target.width=item.image.width
    target.height=item.image.height
    const ctx=target.getContext('2d')!
    ctx.drawImage(item.image,0,0)
    ctx.strokeStyle='#ff5537'
    ctx.lineWidth=Math.max(3,target.width/190)
    ctx.lineCap=ctx.lineJoin='round'
    for (const line of item.lines) {
      ctx.beginPath()
      for (const [x,y] of line) ctx.lineTo(x,y)
      ctx.stroke()
    }
  }

  $effect(() => { if (canvas && frame) paint(canvas,frame) })

  function draw(event:PointerEvent, start=false) {
    if (!canvas || !frame || saving || (!start && event.pointerId!==drawing)) return
    if (start) {
      if (event.button!==0 || !event.isPrimary) return
      drawing=event.pointerId
      canvas.setPointerCapture(drawing)
      frame.lines.push([])
    }
    const rect=canvas.getBoundingClientRect()
    frame.lines.at(-1)?.push([(event.clientX-rect.left)*canvas.width/rect.width,
      (event.clientY-rect.top)*canvas.height/rect.height])
  }

  function sheet() {
    const output=document.createElement('canvas')
    if (frames.length===1) {paint(output,frames[0]);return output}
    const cols=frames.length===2 ? 1 : 2
    const w=cols===1 ? 1440 : 960
    const h=Math.min(1000,Math.round(w*frames[0].image.height/frames[0].image.width))
    output.width=w*cols
    output.height=(h+42)*Math.ceil(frames.length/cols)
    const ctx=output.getContext('2d')!
    ctx.fillStyle='#202422'
    ctx.fillRect(0,0,output.width,output.height)
    ctx.font='22px "Inter Variable", "Segoe UI", sans-serif'
    ctx.fillStyle='#fefefd'
    const cell=document.createElement('canvas')
    frames.forEach((item,i)=>{
      paint(cell,item)
      const x=(i%cols)*w
      const y=Math.floor(i/cols)*(h+42)
      const ratio=Math.min(w/cell.width,h/cell.height)
      ctx.drawImage(cell,x+(w-cell.width*ratio)/2,y+(h-cell.height*ratio)/2,cell.width*ratio,cell.height*ratio)
      ctx.fillText(item.time,x+14,y+h+29)
    })
    return output
  }

  async function attachImage() {
    if (!frame || saving) return
    const token=generation
    saving=true
    captureError=''
    try {
      const png=sheet().toDataURL('image/png')
      if (!png.startsWith('data:image/png;base64,')) throw new Error('Unable to render this image.')
      if (png.length > 'data:image/png;base64,'.length + Math.ceil(8*1024*1024/3)*4) {
        throw new Error('Image exceeds 8 MiB. Keep fewer frames or choose a smaller target.')
      }
      await attach(png)
      if (generation!==token || disposed) return
      notify('Image added to the draft')
      discard()
    } catch (reason) {
      if (generation===token) {captureError=message(reason);saving=false}
    }
  }
</script>

<div class="visuals">
  <section aria-label="Preview">
    <header>
      <h3>Preview</h3>
      <div class="switch">
        <button disabled={!!id} aria-pressed={mode==='live'} onclick={()=>{mode='live';error=''}}>Website</button>
        <button disabled={!!id} aria-pressed={mode==='answer'} onclick={()=>{mode='answer';error=''}}>HTML</button>
      </div>
    </header>
    <form onsubmit={launch}>
      {#if mode==='live'}
        <input class="z-field source" type="url" aria-label="Website address" placeholder="http://localhost:3000" maxlength="4096" required disabled={!!id} bind:value={url}/>
      {:else}
        <textarea class="z-field source" aria-label="HTML answer" rows="5" placeholder="Paste HTML or an SVG diagram" spellcheck="false" required disabled={!!id} bind:value={source}></textarea>
      {/if}
      <div class="stage">
        {#if valid}
          <div class={['viewport',{active:opened}]} style:width={width*scale+'px'} style:height={height*scale+'px'}>
            <span></span><span></span><span></span><span></span>
          </div>
        {/if}
        <div class="presets">
          {#each presets as preset}
            <button type="button" title={preset.name+' · '+preset.width+' × '+preset.height} aria-label={preset.name}
              aria-pressed={width===preset.width && height===preset.height}
              onclick={()=>{width=preset.width;height=preset.height;void command('resize')}}>
              <preset.icon size={16}/>
            </button>
          {/each}
        </div>
      </div>
      <div class="dimensions">
        <label>W <input aria-label="Viewport width" type="number" min="240" max="3840" required bind:value={width}/></label>
        <label>H <input aria-label="Viewport height" type="number" min="200" max="2160" required bind:value={height}/></label>
        {#if opened}
          <button type="button" class="z-btn" disabled={!valid} onclick={()=>command('resize')}>Resize</button>
        {:else}
          <button bind:this={trigger} class="z-primary" disabled={!listening || !!id || !valid || !(mode==='live'?url:source).trim()}>
            {id?'Opening…':'Open'} <ArrowUpRight size={15}/>
          </button>
        {/if}
      </div>
      {#if !valid}
        <p>Width 240–3840 px, height 200–2160 px.</p>
      {:else if !opened}
        <p>{mode==='live'?'Opens in a private window. Navigation stays on this site.':'Offline preview supports CSS, SVG and form controls. Scripts and external resources are blocked.'}</p>
      {/if}
    </form>
    {#if id}
      <div class="tools">
        {#if opened && mode==='live'}
          <button class="z-btn" aria-pressed={picking} onclick={()=>command(picking?'cancel':'pick')}>
            <MousePointer2 size={15}/>{picking?'Cancel selection':'Pick element'}
          </button>
        {/if}
        <span class="z-fill"></span>
        {#if opened}<button class="z-icon" title="Focus preview" aria-label="Focus preview" onclick={()=>command('focus')}><Focus size={16}/></button>{/if}
        <button class="z-icon" title="Close preview" aria-label="Close preview" onclick={close}><X size={17}/></button>
      </div>
    {/if}
    {#if picking}<p role="status">Click an element in the preview. Escape cancels.</p>{/if}
    {#if error}<p class="problem" role="alert">{error}</p>{/if}
    {#if selected}
      <div class="selection">
        <code>{selected.selector}</code>
        <p>{selected.width} × {selected.height} px at {selected.x}, {selected.y}<br/>{selected.font} · {selected.color}</p>
        <div class="tools">
          <button class="z-btn" onclick={()=>selected && addContext(selected)}><Check size={15}/> Add to draft</button>
          <button class="z-icon" title="Discard selection" aria-label="Discard selection" onclick={()=>selected=undefined}><Trash2 size={15}/></button>
        </div>
      </div>
    {/if}
  </section>

  <section aria-label="Capture" class={{recording:phase==='recording'}}>
    <header><h3>Capture</h3>
      {#if phase==='recording'}<strong>Recording {clock(elapsed)}</strong>
      {:else if phase==='idle'}<span>Video only · 60 s max</span>{/if}
    </header>
    {#if phase==='idle'}
      <div class="tools launch">
        <button class="z-btn" onclick={()=>capture(false)}><Camera size={16}/> Screenshot</button>
        <button class="z-btn" onclick={()=>capture(true)}><Video size={16}/> Record</button>
      </div>
      <p>Choose a window or screen, then review it here. Closing this panel discards unsaved captures.</p>
    {:else if phase==='review'}
      {#if clip}
        <video bind:this={review} src={clip} muted controls playsinline aria-label="Review recording"></video>
        <div class="tools">
          <button class="z-btn" disabled={saving || frames.length>=4} onclick={addFrame}><ImagePlus size={15}/> Keep frame</button>
          <a href={clip} download="Zero recording.webm">Save WebM</a>
        </div>
        <p>Keep up to four frames for Codex. The video stays local.</p>
        {#if frames.length}
          <div class="times">
            {#each frames as item,i}
              <button disabled={saving} aria-pressed={i===index} onclick={()=>index=i}>{item.time}</button>
            {/each}
          </div>
        {/if}
      {/if}
      {#if frame}
        <canvas bind:this={canvas} aria-label="Draw on the image to annotate" onpointerdown={event=>draw(event,true)}
          onpointermove={event=>draw(event)} onlostpointercapture={()=>drawing=undefined}></canvas>
        <div class="tools">
          <span class="hint"><PenLine size={14}/> Draw to annotate</span>
          <span class="z-fill"></span>
          <button class="z-icon" title="Undo stroke" aria-label="Undo stroke" disabled={saving || !frame.lines.length} onclick={()=>frame.lines.pop()}><Undo2 size={16}/></button>
          {#if clip}
            <button class="z-icon" title="Remove frame" aria-label="Remove frame" disabled={saving}
              onclick={()=>{frames.splice(index,1);index=Math.max(0,index-1)}}><Trash2 size={16}/></button>
          {/if}
        </div>
      {/if}
      <div class="tools">
        <button class="z-btn" disabled={saving} onclick={discard}>Discard</button>
        {#if frame}
          <button class="z-primary" disabled={saving} onclick={attachImage}>{saving?'Attaching…':frames.length>1?'Attach '+frames.length+' frames':'Attach image'}</button>
        {/if}
      </div>
    {:else}
      <div class="tools">
        {#if phase==='recording'}
          <button class="z-btn stop" onclick={stop}><Square size={13} fill="currentColor"/> Stop and review</button>
        {:else}
          <span role="status" class="hint"><Crop size={15}/> {phase==='choosing'?'Choose a target…':phase==='snapshot'?'Capturing…':'Preparing video…'}</span>
        {/if}
        <button class="z-btn" onclick={discard}>Discard</button>
      </div>
    {/if}
    {#if captureError}<p class="problem" role="alert">{captureError}</p>{/if}
  </section>
</div>

<style>
  .visuals { height:100%; min-width:0; overflow:auto; font-size:13px; color:var(--text); }
  section { padding:18px 17px 20px; }
  section+section { border-top:1px solid var(--line); }
  .recording { position:sticky; bottom:0; background:var(--panel); z-index:1; }
  header,.tools,.dimensions,.times,.hint { display:flex; align-items:center; gap:8px; }
  header,.tools { justify-content:space-between; flex-wrap:wrap; }
  header { margin-bottom:14px; }
  h3 { font:600 16px/1.25 var(--display); margin:0; letter-spacing:-.025em; }
  header span,.hint,p { color:var(--muted); font-size:12px; }
  p { margin:9px 0 0; line-height:1.55; overflow-wrap:anywhere; }
  .problem,strong,.stop { color:var(--danger); }
  strong { font:600 13px var(--display); }
  .switch,.times { display:flex; padding:3px; background:var(--hover); border-radius:8px; gap:2px; }
  .switch button,.times button { padding:4px 9px; font-size:12px; border-radius:6px; color:var(--muted); }
  button:enabled:hover { color:var(--text); }
  button:enabled:active { transform:translateY(1px); }
  .switch button[aria-pressed=true],.times button[aria-pressed=true] { background:var(--raised); color:var(--text); box-shadow:0 1px 3px #0001; opacity:1; }
  .z-primary:enabled:hover { color:var(--bg); }
  .source { display:block; width:100%; }
  textarea { font:12px/1.5 var(--display); resize:vertical; min-height:70px; }
  .stage { position:relative; display:grid; place-items:center; height:142px; margin:12px 0 10px; padding-right:38px;
    border:1px solid var(--line); border-radius:10px;
    background:linear-gradient(90deg,var(--grid) 1px,transparent 1px) center/14px 14px,
    linear-gradient(var(--grid) 1px,transparent 1px) center/14px 14px,var(--panel);
    --grid:color-mix(in srgb,var(--text) 4%, transparent); }
  .viewport { position:relative; border:1px solid var(--accent); background:color-mix(in srgb,var(--accent-soft) 69%,transparent);
    transition:width .19s,height .19s; }
  .viewport.active { box-shadow:inset 0 0 0 2px var(--raised); background:var(--accent-soft); }
  .viewport span { position:absolute; width:6px; height:6px; border:1px solid var(--accent); background:var(--raised); }
  .viewport span:nth-child(odd) { left:-3px; }
  .viewport span:nth-child(even) { right:-3px; }
  .viewport span:nth-child(-n+2) { top:-3px; }
  .viewport span:nth-child(n+3) { bottom:-3px; }
  .presets { display:grid; position:absolute; right:8px; padding:2px; border:1px solid var(--line); background:var(--raised); border-radius:8px; }
  .presets button { display:grid; place-items:center; width:30px; height:29px; color:var(--muted); border-radius:5px; }
  .presets button:enabled:hover { background:var(--hover); }
  .presets button[aria-pressed=true],.tools button[aria-pressed=true] { color:var(--accent); background:var(--accent-soft); }
  .dimensions label { display:flex; align-items:center; gap:5px; min-width:0; flex:1; padding:7px 9px; color:var(--muted); font:12px var(--display); background:var(--bg); border:1px solid var(--line); border-radius:8px; }
  .dimensions label:focus-within { border-color:var(--accent); }
  .dimensions input { font:13px var(--display); min-width:0; width:100%; color:var(--text); background:none; border:none; outline:none; padding:0; }
  .tools { margin-top:12px; }
  .launch button { flex:1; }
  .selection { background:var(--bg); border:1px solid var(--line); padding:12px; margin-top:14px; border-radius:10px; }
  code { overflow-wrap:anywhere; font:12px/1.45 var(--display); }
  canvas,video { display:block; width:100%; height:auto; border-radius:6px; box-shadow:0 0 0 1px var(--line); margin-top:12px; }
  canvas { cursor:crosshair; touch-action:none; }
  video { max-height:250px; background:#151817; }
  a { color:var(--accent); text-underline-offset:3px; }
  .times { margin-top:14px; }
  .times button { flex:1;  padding-inline:4px; }
</style>
