// @ts-nocheck
import { Raycaster } from 'three'
import { surfaceAnchor } from './anchors.mjs'

// Pin coordinates are fractions of the captured image. The live camera can
// move or resize while the user draws, so use its captured projection.
export function annotationPicker(model, camera, split) {
  const view = camera.clone()
  return marks => {
    const ray = new Raycaster()
    // Animated bounds may still describe the previous pose. Refresh once
    // for the batch, never once per marker or on every animation tick.
    if (model.seek) for (const group of model.groups) for (const mesh of group.meshes) {
      if (mesh.isSkinnedMesh && mesh.layers.test(ray.layers)) {
        mesh.computeBoundingSphere()
        mesh.computeBoundingBox()
      }
    }
    return marks.map(({x,y,marker}) => {
      // Only the current side can carry an anchor into the live scene.
      if (split === 'previous') x = 2*x - 1
      if (split === 'proposal') x *= 2
      if (x < 0 || x > 1) return
      ray.setFromCamera({x:2*x - 1, y:1 - 2*y}, view)
      const hit = ray.intersectObject(model.root).find(h => h.object.isMesh)
      const group = model.owners.get(hit?.object)
      if (!group || group.ambiguous) return
      const anchor = surfaceAnchor(group, hit)
      if (!anchor) return
      return {...anchor, marker}
    })
  }
}
