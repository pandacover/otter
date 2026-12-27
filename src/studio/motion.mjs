// @ts-nocheck
import {
  Group, Mesh, BufferGeometry, BufferAttribute, MeshBasicMaterial, DoubleSide,
  Line, LineBasicMaterial, Points, PointsMaterial, Vector3
} from 'three'

// Two poses, one animated object, no duplicate model or extra render loop.
// Reuse buffers while scrubbing and exclude tracking geometry from picking.
export function motionOverlay(scene) {
  const root = new Group()
  const point = new Vector3(), center = new Vector3()
  let settings, model, meshes, lastFrame, poses, line, samples, vertexCount
  function clear(){
    root.removeFromParent()
    const materials = new Set(), geometries = new Set()
    root.traverse(n=>{
      if(n.material)materials.add(n.material)
      if(n.geometry)geometries.add(n.geometry)
    })
    materials.forEach(m=>m.dispose())
    geometries.forEach(g=>g.dispose())
    root.clear()
    model = meshes = lastFrame = poses = line = undefined
  }
  function pose(color){
    const group = new Group()
    const material = new MeshBasicMaterial({color, side:DoubleSide, transparent:true,
      opacity:.24, depthWrite:false, forceSinglePass:true})
    for(const mesh of meshes){
      const geo = new BufferGeometry()
      const xyz = new Float32Array(3*mesh.geometry.attributes.position.count)
      geo.setAttribute('position',new BufferAttribute(xyz,3))
      // Never let disposal of an onion skin release the live model's GPU index.
      if(mesh.geometry.index)geo.setIndex(mesh.geometry.index.clone())
      const skin = new Mesh(geo,material)
      skin.frustumCulled=false
      group.add(skin)
    }
    root.add(group)
    return group
  }
  function writePose(group,n){
    group.visible = n>=settings.start && n<=settings.end
    if(!group.visible)return
    model.seek(n)
    meshes.forEach((mesh,i)=>{
      const positions = group.children[i].geometry.attributes.position
      for(let j=0;j<positions.count;j++){
        mesh.getVertexPosition(j,point).applyMatrix4(mesh.matrixWorld)
        positions.setXYZ(j,point.x,point.y,point.z)
      }
      positions.needsUpdate = true
    })
  }
  function sampleTrail(){
    const {start,end}=settings
    const count=Math.min(49,end-start+1)
    const path=[]
    // Include skin and morph deformation. An object origin alone can be
    // stationary throughout a walk cycle. Use a fixed sample of the surface.
    for(let i=0;i<count;i++){
      model.seek(Math.round(start+(end-start)*i/(count-1)))
      center.set(0,0,0)
      let k=0
      for(const mesh of meshes){
        const n=mesh.geometry.attributes.position.count, step=Math.max(1,Math.ceil(n/32))
        for(let j=0;j<n;j+=step){
          center.add(mesh.getVertexPosition(j,point).applyMatrix4(mesh.matrixWorld))
          k++
        }
      }
      path.push(center.clone().divideScalar(k))
    }
    const geometry = new BufferGeometry().setFromPoints(path)
    const style={color:0xffdc8c, depthTest:false, depthWrite:false, transparent:true}
    line = new Line(geometry,new LineBasicMaterial(style))
    const dots = new Points(geometry,new PointsMaterial({...style,size:4,sizeAttenuation:false}))
    dots.renderOrder=line.renderOrder=4
    root.add(line,dots)
  }
  function update(current,split,targetMeshes){
    root.visible = !!(settings && current.seek && !split)
    if(!root.visible)return
    const visible=(targetMeshes(settings.name)??[]).filter(m=>m.layers.isEnabled(0)&&!m.isInstancedMesh)
    if(visible.length>64)visible.length=0
    if(model!==current || meshes.length!==visible.length || visible.some((m,i)=>meshes[i]!==m)){
      clear()
      model=current
      meshes=visible
      vertexCount=meshes.reduce((n,m)=>n+m.geometry.attributes.position.count,0)
      const indices=meshes.reduce((n,m)=>n+(m.geometry.index?.count??0),0)
      samples=settings.onion && vertexCount<=60000 && indices<=360000
      if(!meshes.length)settings.message('No visible mesh for this target, or more than 64 primitives.')
      else settings.message(settings.onion&&!samples?'Select a smaller mesh for onion skins.':'')
      scene.add(root)
    }
    if(!meshes.length || lastFrame===current.frame)return
    const frame=current.frame
    try {
      if(settings.trail&&!line)sampleTrail()
      if(samples){
        poses??=[pose(0x61ccff),pose(0xff9667)]
        writePose(poses[0],frame-settings.step)
        writePose(poses[1],frame+settings.step)
      }
      lastFrame=frame
    } catch(e) {
      settings.message('Unable to sample this preview.')
      settings=undefined
      clear()
    } finally {
      // Restore the authoritative preview before projection, picking or capture.
      if(current.frame!==frame)current.seek(frame)
    }
  }
  return {clear,update,configure(options){clear();settings=options}}
}
