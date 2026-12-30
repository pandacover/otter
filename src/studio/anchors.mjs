// @ts-nocheck
import { Triangle, Vector3 } from 'three'

// GLB is Y-up, Blender is Z-up. Both points and directions use this rotation.
const blenderXYZ = v => [v.x, -v.z, v.y]
const a = new Vector3(), b = new Vector3(), c = new Vector3()
export function surfaceAnchor(group, hit) {
  const mesh = hit.object
  if (!hit.face || mesh.isInstancedMesh || !Number.isInteger(hit.faceIndex)) return
  const {a:i, b:j, c:k} = hit.face
  const part = group.meshes.indexOf(mesh)
  if (part < 0 || hit.faceIndex < 0) return

  // Sample the posed triangle once. World edges preserve its winding through
  // nonuniform and mirrored transforms, even with no exported vertex normals.
  mesh.getVertexPosition(i, a).applyMatrix4(mesh.matrixWorld)
  mesh.getVertexPosition(j, b).applyMatrix4(mesh.matrixWorld)
  mesh.getVertexPosition(k, c).applyMatrix4(mesh.matrixWorld)
  const weights = Triangle.getBarycoord(hit.point, a, b, c, new Vector3())
  if (!weights || !Number.isFinite(weights.lengthSq())) return
  const normal = Triangle.getNormal(a, b, c, new Vector3())
  if (!(normal.lengthSq() > 0)) return
  return {
    name:group.name, part, vertices:mesh.geometry.attributes.position.count,
    triangle:hit.faceIndex, face:[i,j,k], weights:weights.toArray(),
    worldAtCapture:blenderXYZ(hit.point), normalAtCapture:blenderXYZ(normal),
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
