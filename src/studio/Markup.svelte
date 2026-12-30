<script lang="ts">
  import { onMount } from 'svelte'
  import { ArrowUpRight, MapPin, Pencil, Undo2, X } from 'lucide-svelte'

  let {image,save,close}:{
    image:string
    save:(image:string,notes:string,pins:{marker:number;x:number;y:number}[],note:string)=>Promise<void>
    close:()=>void
  }=$props()

  const tools = { Pin: MapPin, Draw: Pencil, Arrow: ArrowUpRight }
  type Tool = keyof typeof tools
  type Point = {x:number,y:number}
  type Mark = {kind:Tool, points:Point[]}
  let mode = $state<Tool>('Pin')
  let canvas:HTMLCanvasElement
  let base:HTMLImageElement
  let marks = $state.raw<Mark[]>([])
  let active:Mark|undefined
  let ready = $state(false), saving = $state(false), error = $state(''), note = $state('')
  let redraw = 0

  onMount(()=>{
    base = new Image()
    base.onload=()=>{
      canvas.width=base.naturalWidth
      canvas.height=base.naturalHeight
      paint()
      ready=true
    }
    base.onerror=()=>error='Could not open the viewport capture.'
    base.src=image
    return ()=>{base.onload=null; base.onerror=null; cancelAnimationFrame(redraw)}
  })

  // Keep all marks in original capture pixels, including after a panel resize.
  function point(e:PointerEvent){
    const box=canvas.getBoundingClientRect()
    const scale=Math.min(box.width/canvas.width,box.height/canvas.height)
    return {
      x:Math.round((e.clientX-box.left-box.width/2)/scale+canvas.width/2),
      y:Math.round((e.clientY-box.top-box.height/2)/scale+canvas.height/2)
    }
  }
  function paint(){
    redraw=0
    const ctx=canvas.getContext('2d')!
    ctx.drawImage(base,0,0)
    const unit=Math.max(0.75,Math.min(canvas.width,canvas.height)/600)
    ctx.lineCap='round'
    ctx.lineJoin='round'
    ctx.textAlign='center'
    ctx.textBaseline='middle'
    ctx.font='bold '+Math.round(unit*15)+'px sans-serif'
    const all=active?[...marks,active]:marks
    all.forEach(({kind,points},i)=>{
      const from=points[0], to=points[points.length-1]
      ctx.beginPath()
      if(kind==='Pin'||points.length===1){
        ctx.arc(to.x,to.y,12*unit,0,2*Math.PI)
        ctx.fillStyle='#ffdc73'
        ctx.fill()
        ctx.lineWidth=2*unit
        ctx.strokeStyle='#191a21'
        ctx.stroke()
        ctx.fillStyle='#191a21'
        ctx.fillText(String(i+1),to.x,to.y+unit)
        return
      }
      ctx.moveTo(from.x,from.y)
      if(kind==='Draw'){
        for(const p of points)ctx.lineTo(p.x,p.y)
      }else{
        ctx.lineTo(to.x,to.y)
        const angle=Math.atan2(to.y-from.y,to.x-from.x)
        for(const a of [angle-.5,angle+.5]){
          ctx.moveTo(to.x,to.y)
          ctx.lineTo(to.x-19*unit*Math.cos(a),to.y-19*unit*Math.sin(a))
        }
      }
      ctx.strokeStyle='#191a21'
      ctx.lineWidth=6*unit
      ctx.stroke()
      ctx.strokeStyle='#ffdc73'
      ctx.lineWidth=3*unit
      ctx.stroke()
    })
  }
  function start(e:PointerEvent){
    if(!ready||saving||active||e.button!==0||marks.length>=32)return
    const p=point(e)
    if(p.x<0||p.x>canvas.width||p.y<0||p.y>canvas.height)return
    canvas.setPointerCapture(e.pointerId)
    active={kind:mode,points:[p]}
    paint()
  }
  function move(e:PointerEvent){
    if(!active||!canvas.hasPointerCapture(e.pointerId))return
    const p=point(e)
    p.x=Math.max(0,Math.min(canvas.width,p.x))
    p.y=Math.max(0,Math.min(canvas.height,p.y))
    const pts=active.points, last=pts[pts.length-1]
    if(last.x===p.x&&last.y===p.y)return
    if(active.kind==='Pin')pts[0]=p
    else if(active.kind==='Arrow')pts[1]=p
    else if(pts.length<4096)pts.push(p)
    if(!redraw)redraw=requestAnimationFrame(paint)
  }
  function finish(e:PointerEvent){
    if(!active||!canvas.hasPointerCapture(e.pointerId))return
    move(e)
    if(e.type==='pointerup')marks=[...marks,active]
    active=undefined
    cancelAnimationFrame(redraw)
    paint()
  }
  async function submit(){
    if(active||saving||!ready)return
    saving=true
    try{
      const positions=marks.map(({kind,points},i)=>{
        const p=points[points.length-1]
        const location=Math.round(p.x*100/canvas.width)+'% across, '+Math.round(p.y*100/canvas.height)+'% down'
        if(points.length===1)return 'Pin '+(i+1)+' at '+location
        return kind==='Arrow'?'Arrow to '+location:'Freehand mark'
      })
      const pins=marks.flatMap(({points},i)=>points.length===1?[{
        marker:i+1,x:points[0].x/canvas.width,y:points[0].y/canvas.height,
      }]:[])
      await save(canvas.toDataURL('image/png'),[positions.join(' · '),note.trim()].filter(Boolean).join('\n'),pins,note.trim())
    }catch(e){error=String(e)}
    finally{saving=false}
  }
</script>

<div class="markup">
  <div class="tools">
    {#each Object.entries(tools) as [label, Icon]}
      <button class="sw-icon" title={label} aria-label={label} aria-pressed={mode===label}
        onclick={()=>mode=label as Tool}><Icon/></button>
    {/each}
    <button class="sw-icon" title="Undo mark" aria-label="Undo mark" disabled={!marks.length||saving}
      onclick={()=>{marks=marks.slice(0,-1);paint()}}><Undo2/></button>
    <span class="z-fill"></span>
    <small>{marks.length}/32</small>
    <button class="sw-icon" aria-label="Cancel annotation" title="Cancel" onclick={close} disabled={saving}><X/></button>
  </div>
  <div class="sheet">
    <canvas bind:this={canvas} aria-label="Mark the captured viewport" onpointerdown={start}
      onpointermove={move} onpointerup={finish} onpointercancel={finish}></canvas>
  </div>
  {#if error}<p role="alert">{error}</p>{/if}
  <div class="tools bottom">
    <input class="z-fill" aria-label="Annotation instructions" placeholder="What should change?" bind:value={note} maxlength="1000"/>
    <button class="sw-primary" disabled={!ready||saving||!marks.length} onclick={submit}>{saving?'Sending…':'Send feedback'}</button>
  </div>
</div>

<style>
  .markup{position:absolute;inset:0;z-index:2;display:flex;flex-direction:column;background:#101116}
  .sheet{min-height:0;flex:1;position:relative}
  .sheet canvas{position:absolute;inset:0;object-fit:contain;width:100%;height:100%;touch-action:none;cursor:crosshair}
  .tools{display:flex;align-items:center;gap:4px;padding:7px 10px;background:var(--sw-panel)}
  .tools :global(button[aria-pressed=true]){color:var(--sw-blue);background:var(--sw-accent)}
  .bottom{gap:8px;flex-wrap:wrap}
  input{min-width:90px;padding:7px 9px;border-radius:6px;background:#14151b;color:inherit;border:1px solid var(--sw-line)}
  p{padding:0 10px}
</style>
