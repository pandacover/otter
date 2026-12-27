// A patch always describes the original GLB → current Blender state.
// glTF can duplicate vertices at seams. Map every copy before changing any.
const sources = new WeakMap()

/**
 * @param {{materials:Set<any>}} group
 * @param {import('./scene').Delta} change
 */
export function applyMaterials(group, {surface}) {
  if (!surface || group.materials.size !== 1) return
  const [material] = group.materials
  if (!material.map) material.color?.set(surface.color)
  if (!material.metalnessMap) material.metalness = surface.metallic
  if (!material.roughnessMap) material.roughness = surface.roughness
}

/**
 * @param {{meshes:any[], moved?:boolean}} group
 * @param {import('./scene').Delta} change
 */
export function applyGeometry(group, {geometry}) {
  if (!geometry || group.meshes.length !== 1) return
  const mesh = group.meshes[0], shape = mesh.geometry
  const attr = shape.getAttribute('position')
  const {before, after} = geometry
  if (!attr || before.length !== after.length || mesh.isSkinnedMesh) return
  let source = sources.get(shape)
  if (!source) {
    const index = new Map(before.map((p,i)=>[p.map(Math.fround).join(','),i]))
    if (index.size !== before.length) return
    const lookup = new Uint32Array(attr.count)
    for (let i=0;i<attr.count;i++){
      const slot = index.get([attr.getX(i),attr.getY(i),attr.getZ(i)].join(','))
      if (slot === undefined) return
      lookup[i] = slot
    }
    source = {lookup, last:before}
    sources.set(shape,source)
  }
  if (source.last === after) return
  for (let i=0;i<attr.count;i++){
    const [x,y,z] = after[source.lookup[i]]
    attr.setXYZ(i,x,y,z)
  }
  source.last = after
  attr.needsUpdate = true
  shape.computeVertexNormals()
  shape.computeBoundingBox()
  shape.computeBoundingSphere()
  group.moved = true
}
