// @ts-nocheck
import { Triangle, Vector3 } from 'three'

// Keep a capture-time XYZ for agent handoff. Moving markers always use
// triangle coordinates. GLB is Y-up, Blender is Z-up.
// getVertexPosition accounts for morph targets and skinning at the current frame.
const a = new Vector3(), b = new Vector3(), c = new Vector3()
export function surfaceAnchor(group, hit) {
  const mesh = hit.object
  if (!hit.face || mesh.isInstancedMesh || !Number.isInteger(hit.faceIndex)) return
  const {a:i, b:j, c:k} = hit.face
  const point = mesh.worldToLocal(hit.point.clone())
  const weights = Triangle.getBarycoord(point, mesh.getVertexPosition(i, a),
    mesh.getVertexPosition(j, b), mesh.getVertexPosition(k, c), new Vector3())
  if (!weights || !Number.isFinite(weights.lengthSq())) return
  return {
    name:group.name, part:group.meshes.indexOf(mesh), vertices:mesh.geometry.attributes.position.count,
    triangle:hit.faceIndex, face:[i,j,k], weights:weights.toArray(),
    worldAtCapture:[hit.point.x,-hit.point.z,hit.point.y],
  }
}

export function anchorPoint(group, pin, point) {
  const mesh = group?.meshes[pin.part]
  if (!mesh || mesh.isInstancedMesh || mesh.geometry.attributes.position.count !== pin.vertices) return false
  const index = mesh.geometry.index
  const first = pin.triangle * 3
  // A changed export can reorder triangles even if the vertex count is identical.
  if (first < 0 || first + 2 >= (index?.count ?? pin.vertices)) return false
  for (let n = 0; n < 3; n++) {
    if (pin.face[n] !== (index ? index.getX(first + n) : first + n)) return false
  }
  const [i,j,k] = pin.face
  point.copy(mesh.getVertexPosition(i, a)).multiplyScalar(pin.weights[0])
    .addScaledVector(mesh.getVertexPosition(j, b), pin.weights[1])
    .addScaledVector(mesh.getVertexPosition(k, c), pin.weights[2])
    .applyMatrix4(mesh.matrixWorld)
  return Number.isFinite(point.lengthSq())
}
