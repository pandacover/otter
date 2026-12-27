// @ts-nocheck
import { Object3D } from 'three'
import { TransformControls } from 'three/addons/controls/TransformControls.js'

// The control moves a proxy in Blender's native local coordinates. This keeps
// XYZ colors, signs and scale consistent with the inspector, even after rotation.
export function gizmo(scene, camera, canvas, basis, transform, schedule) {
  const world = new Object3D(), proxy = new Object3D()
  world.quaternion.copy(basis)
  world.add(proxy)
  // Route the pointer methods ourselves so orbit, pan and drag are exclusive.
  const controls = new TransformControls(camera, document.createElement('div'))
  controls.setSpace('local')
  controls.setSize(.85)
  const helper = controls.getHelper()
  scene.add(helper, world)
  controls.addEventListener('change', schedule)
  let group, source, channel, commit, pointer, value
  controls.addEventListener('objectChange', () => {
    value = channel === 'rotation'
      ? [proxy.rotation.x, proxy.rotation.y, proxy.rotation.z].map(n => n * 180 / Math.PI)
      : (channel === 'location' ? proxy.position : proxy.scale).toArray()
    transform(group, {[channel]:value})
  })
  function point(event) {
    return {x:event.offsetX / canvas.clientWidth * 2 - 1,
      y:1 - event.offsetY / canvas.clientHeight * 2, button:event.button}
  }
  function reset() {
    proxy.position.fromArray(source.location)
    proxy.rotation.set(...source.rotation.map(n => n * Math.PI / 180), 'ZYX')
    proxy.scale.fromArray(source.scale)
    world.updateMatrixWorld(true)
  }
  function cancel() {
    if (pointer === undefined) return
    pointer = undefined
    controls.pointerUp(null)
    transform(group, source)
    reset()
    value = undefined
    schedule()
  }
  function detach() {
    cancel()
    controls.detach()
    group = source = commit = undefined
    schedule()
  }
  return {
    attach(target, item, mode, apply) {
      detach()
      group = target
      source = item
      channel = mode
      commit = apply
      reset()
      controls.setMode({location:'translate',rotation:'rotate',scale:'scale'}[mode])
      controls.attach(proxy)
      schedule()
    },
    dragging(target) { return pointer !== undefined && (!target || target === group) },
    reconciled(target, change) {
      if (target !== group || pointer === undefined) return false
      for (const key of ['location','rotation','scale']) {
        if (source[key].some((n,i)=>n!==change[key][i])) {
          detach()
          return false
        }
      }
      return true
    },
    down(event) {
      if (pointer !== undefined) return true
      if (!group || event.shiftKey || event.button !== 0) return false
      const p = point(event)
      controls.pointerHover(p)
      controls.pointerDown(p)
      if (!controls.dragging) return false
      pointer = event.pointerId
      canvas.setPointerCapture(pointer)
      return true
    },
    move(event) {
      if (!group) return
      if (pointer === event.pointerId) controls.pointerMove(point(event))
      else if (pointer === undefined && !event.buttons) controls.pointerHover(point(event))
    },
    up(event) {
      if (event.pointerId !== pointer) return
      const result = value
      // Keep Blender authoritative. An interrupted or rejected edit never
      // becomes part of the rendered baseline or a future comparison.
      cancel()
      if (result?.every(Number.isFinite) && result.some((n,i)=>Math.abs(n-source[channel][i])>1e-7))
        commit({kind:channel,value:result})
    },
    lost(event) { if (event.pointerId === pointer) cancel() },
    cancel, detach,
    dispose() {
      detach()
      helper.removeFromParent()
      world.removeFromParent()
      controls.dispose()
    },
  }
}
