// @ts-nocheck
import {
  BufferAttribute, BufferGeometry, Color, DynamicDrawUsage, Group, LineBasicMaterial,
  LineSegments, Points, PointsMaterial, Vector3,
} from 'three'

const limit=64, lifetime=30_000, ringSteps=40
const tint={transparent:true,depthWrite:false,depthTest:false,vertexColors:true,toneMapped:false}
const circle=Array.from({length:ringSteps+1},(_,i)=>{
  const angle=i*2*Math.PI/ringSteps
  return [Math.cos(angle),Math.sin(angle)]
})

// Two draw calls regardless of the number of collaborators. Allocate only
// on first use, then upload just the occupied part of each buffer.
function batch(root,Type,material,capacity,order){
  const geo=new BufferGeometry()
  const xyz=new BufferAttribute(new Float32Array(capacity*3),3).setUsage(DynamicDrawUsage)
  const rgba=new BufferAttribute(new Float32Array(capacity*4),4).setUsage(DynamicDrawUsage)
  geo.setAttribute('position',xyz)
  geo.setAttribute('color',rgba)
  const object=new Type(geo,material)
  object.raycast=()=>{}
  object.frustumCulled=false
  object.renderOrder=order
  root.add(object)
  let size=0
  return {
    put(v,c,a){
      xyz.setXYZ(size,v.x,v.y,v.z)
      rgba.setXYZW(size,c.r,c.g,c.b,a)
      size++
    },
    flush(){
      object.visible=size>0
      geo.setDrawRange(0,size)
      if(size){
        xyz.clearUpdateRanges()
        rgba.clearUpdateRanges()
        xyz.addUpdateRange(0,3*size)
        rgba.addUpdateRange(0,4*size)
        xyz.needsUpdate=rgba.needsUpdate=true
      }
      size=0
    },
    dispose(){ geo.dispose(); material.dispose() },
  }
}

function convert(points){
  if(!Array.isArray(points)||!points.length||points.length>limit||
    !points.every(p=>Array.isArray(p)&&p.length===3&&p.every(Number.isFinite)))return
  return points.map(([x,y,z])=>new Vector3(x,z,-y))
}
function sample(event){
  const points=convert(event.points)
  if(!points)return
  const edit=event.phase==='applied'||event.phase==='external'
  const before=edit?convert(event.before):undefined
  const path=event.kind==='brush'||event.kind==='cursor'
  return {event,points,edit,path,color:new Color(event.color),
    before:before?.length===points.length&&!path?before:undefined}
}
function center(target,points){
  target.set(0,0,0)
  for(const p of points)target.add(p)
  return target.divideScalar(points.length)
}
const ease=t=>t*t*(3-2*t)

export function activity(scene){
  const root=new Group()
  root.name='Studio activity'
  scene.add(root)
  const right=new Vector3(),up=new Vector3(),toward=new Vector3()
  const a=new Vector3(),b=new Vector3(),tip=new Vector3(),base=new Vector3()
  const work=Array.from({length:limit},()=>new Vector3())
  let history=new Map(), lanes=new Map(), lines,dots

  // Events are immutable. Polls repeat a rolling window, so never restart
  // motion when only the scene revision or playback frame has changed.
  function update(events){
    const next=new Map(), actors=new Map()
    for(const event of events.slice(-limit)){
      const old=history.get(event.id)
      const item=old??sample(event)
      if(!item||next.has(event.id))continue
      next.set(event.id,item)
      const lane=actors.get(event.actor)??lanes.get(event.actor)??{
        cursor:new Vector3(),from:new Vector3(),sampled:new Vector3(),pending:[],shown:false,
      }
      actors.set(event.actor,lane)
      if(!old)lane.pending.push(item)
    }
    for(const lane of actors.values()){
      const pending=lane.pending.filter(x=>next.has(x.event.id))
      // Bound catch-up after a burst. Skipped edits still appear as trails.
      for(let i=0;i<pending.length-8;i++)pending[i].done=true
      lane.pending=pending.slice(-8)
      if(!next.has(lane.active?.event.id))lane.active=undefined
    }
    history=next
    lanes=actors
  }

  function segment(p,q,c,alpha){
    lines.put(p,c,alpha)
    lines.put(q,c,alpha)
  }
  function ring(point,radius,c,alpha){
    if(!(Number.isFinite(radius)&&radius>0))return
    a.copy(point).addScaledVector(right,radius)
    for(let i=1;i<=ringSteps;i++){
      b.copy(point).addScaledVector(right,radius*circle[i][0]).addScaledVector(up,radius*circle[i][1])
      segment(a,b,c,alpha)
      a.copy(b)
    }
  }
  function shape(item,points,n,alpha,live){
    const {event,color}=item
    if(event.kind==='bone'&&n===2){
      const length=points[0].distanceTo(points[1])
      base.lerpVectors(points[0],points[1],.24)
      a.subVectors(points[1],points[0]).cross(toward).normalize().multiplyScalar(length*.085)
      b.subVectors(base,a)
      a.add(base)
      segment(points[0],a,color,alpha)
      segment(points[0],b,color,alpha)
      segment(a,points[1],color,alpha)
      segment(b,points[1],color,alpha)
    }else{
      for(let i=1;i<n;i++)segment(points[i-1],points[i],color,alpha)
      if(event.kind==='face'&&n>2)segment(points[n-1],points[0],color,alpha)
    }
    if(!item.path){
      for(let i=0;i<n;i++)dots.put(points[i],color,alpha)
    }else{
      dots.put(points[n-1],color,alpha)
      if(event.kind==='brush'&&(live||n===1))ring(points[n-1],event.radius,color,alpha)
    }
  }

  function drawLane(lane,now,reduced,visible){
    const queue=lane.pending
    if(reduced||!lane.active||now>=lane.end){
      while(queue.length){
        if(lane.active)lane.active.done=true
        lane.active=queue.shift()
        const item=lane.active
        if(!queue.length||(!reduced&&now-item.event.at<2000&&visible(item.event.name)))break
      }
      if(lane.active&&!lane.active.started){
        const item=lane.active
        item.started=true
        lane.start=now
        const duration=item.path&&item.points.length>1?520:310
        lane.end=now+(now-item.event.at>2000?0:duration/(1+.6*queue.length))
        lane.glide=lane.shown
        lane.from.copy(lane.cursor)
      }
    }
    const item=lane.active
    lane.shown=!!item&&now-item.event.at<lifetime&&visible(item.event.name)
    if(!lane.shown)return queue.length>0
    if(reduced)lane.end=now
    const elapsed=now>=lane.end?1:Math.max(0,(now-lane.start)/(lane.end-lane.start))
    const {points,before,path}=item
    const arrival=lane.glide ? .32 : 0
    const progress=Math.max(0,(elapsed-arrival)/(1-arrival))
    const alpha=item.event.phase==='failed' ? .45 : item.edit ? 1 : .8
    if(path){
      const index=progress*(points.length-1), last=Math.floor(index)
      for(let i=0;i<=last;i++)work[i].copy(points[i])
      let n=last+1
      if(n<points.length){
        work[n].lerpVectors(points[last],points[n],index-last)
        n++
      }
      tip.copy(work[n-1])
      shape(item,work,n,alpha,true)
    }else{
      if(before){
        const t=ease(progress)
        for(let i=0;i<points.length;i++)work[i].lerpVectors(before[i],points[i],t)
        if(t<1)shape(item,before,points.length,.28,false)
        tip.set(0,0,0)
        for(let i=0;i<points.length;i++)tip.add(work[i])
        tip.divideScalar(points.length)
      }else center(tip,points)
      shape(item,before?work:points,points.length,alpha,true)
    }
    // Glide only the cursor between unrelated targets. Lines are recorded
    // strokes, mesh boundaries or the same edit's before/after displacement.
    lane.sampled.copy(tip)
    if(elapsed<arrival)lane.cursor.lerpVectors(lane.from,tip,ease(elapsed/arrival))
    else lane.cursor.copy(tip)
    return elapsed<1||queue.length>0
  }

  function draw(camera,now,enabled,trails,reducedMotion,visible){
    root.visible=enabled&&history.size>0
    if(!root.visible){
      for(const lane of lanes.values())lane.shown=false
      return false
    }
    // Worst case per sample is two 64-sided faces, or a 64-point
    // brush path and its 40-segment radius ring.
    lines??=batch(root,LineSegments,new LineBasicMaterial(tint),(4*limit+2)*limit,5)
    dots??=batch(root,Points,new PointsMaterial({...tint,size:5,sizeAttenuation:false}),2*limit*limit,6)
    right.set(1,0,0).applyQuaternion(camera.quaternion)
    up.set(0,1,0).applyQuaternion(camera.quaternion)
    toward.crossVectors(right,up)
    let animate=false
    for(const lane of lanes.values()){
      if(drawLane(lane,now,reducedMotion,visible))animate=true
    }
    if(trails)for(const item of history.values()){
      if(!item.edit||!visible(item.event.name))continue
      const lane=lanes.get(item.event.actor)
      const active=item===lane.active
      if(!item.done&&!active)continue
      if(!active||!lane.shown)shape(item,item.points,item.points.length,.32,false)
      if(item.before){
        center(a,item.before)
        if(active&&lane.shown) b.copy(lane.sampled)
        else center(b,item.points)
        segment(a,b,item.color,.35)
      }
    }
    lines.flush()
    dots.flush()
    return animate
  }
  return {
    update,draw,
    position(actor,target){
      const lane=lanes.get(actor)
      if(!lane?.shown)return false
      target.copy(lane.cursor)
      return true
    },
    current(actor){
      const lane=lanes.get(actor)
      return lane?.shown?lane.active?.event:undefined
    },
    dispose(){
      root.removeFromParent()
      lines?.dispose()
      dots?.dispose()
      lanes.clear()
      history.clear()
    },
  }
}
