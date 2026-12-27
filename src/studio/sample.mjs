// @ts-nocheck
// The starter model is created only when an empty Studio is opened.
import { Scene, BoxGeometry, BufferGeometry, CanvasTexture, CatmullRomCurve3, CylinderGeometry, Float32BufferAttribute, Group, Mesh, MeshBasicMaterial, MeshStandardMaterial, SphereGeometry, SRGBColorSpace, TubeGeometry, Vector3 } from 'three'
import { avatar } from '../game-prototype/avatar.mjs'

export function sample(){
  const model=avatar({BoxGeometry, BufferGeometry, CanvasTexture, CatmullRomCurve3, CylinderGeometry, Float32BufferAttribute, Group, Mesh, MeshBasicMaterial, MeshStandardMaterial, SphereGeometry, SRGBColorSpace, TubeGeometry, Vector3})
  model.orange.name='Accent'
  model.head.rotation.y=-.142
  model.head.rotation.z=.045
  return model
}

// Export on demand only. Batch the parts into six named meshes so inspection,
// selection and agent references survive the round trip through Blender.
export async function sampleBytes(color){
  const [{GLTFExporter},{mergeGeometries}]=await Promise.all([
    import('three/addons/exporters/GLTFExporter.js'),import('three/addons/utils/BufferGeometryUtils.js')])
  const {root,orange}=sample()
  orange.color.set(color)
  root.updateMatrixWorld()
  const scene=new Scene()
  try{
    for(const name of ['Jacket','Hair','Headset','Face','Base layer','Boots']){
      const sets=new Map()
      root.getObjectByName(name).traverse(o=>{
        if(!o.isMesh)return
        const geo=o.geometry.clone().applyMatrix4(o.matrixWorld)
        if(!geo.attributes.uv)geo.setAttribute('uv',new Float32BufferAttribute(new Float32Array(geo.attributes.position.count*2),2))
        if(!sets.has(o.material))sets.set(o.material,[])
        sets.get(o.material).push(geo)
      })
      const materials=[...sets.keys()].sort((a,b)=>Number(b===orange)-Number(a===orange))
      const parts=materials.map(m=>mergeGeometries(sets.get(m)))
      const mesh=new Mesh(mergeGeometries(parts,true),materials)
      mesh.name=name
      scene.add(mesh)
      parts.forEach(g=>g.dispose())
      for(const list of sets.values())list.forEach(g=>g.dispose())
    }
    return await new GLTFExporter().parseAsync(scene,{binary:true})
  }finally{
    root.traverse(o=>{o.geometry?.dispose();o.material?.map?.dispose();o.material?.dispose()})
    scene.traverse(o=>o.geometry?.dispose())
  }
}
