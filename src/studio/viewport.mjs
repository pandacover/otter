// @ts-nocheck
import { activity } from './activity.mjs'
// Lazy-loaded by Studio only. A single WebGL context renders both sides of a comparison.
import {
  BufferGeometry, Points, PointsMaterial, Line, LineBasicMaterial, LineLoop,
  AnimationMixer, Box3, Box3Helper, DirectionalLight, GridHelper, HemisphereLight, LoadingManager, LoopOnce,
  Euler, PerspectiveCamera, Quaternion, Raycaster, Scene, TextureLoader, Vector3, WebGLRenderer,
} from 'three'
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js'
import { anchorPoint, surfaceAnchor } from './anchors.mjs'
import { annotationPicker } from './annotation.mjs'
import { motionOverlay } from './motion.mjs'
import { shaderPreview } from './shader.mjs'
import { applyMaterials, applyGeometry } from './materials.mjs'

// Calculate a geometric normal on the actual posed triangle in world space.
// Transforming the three positions also handles nonuniform scale and mirroring.
function withNormal(group, anchor) {
  if (!anchor || anchor.normalAtCapture) return anchor
  const mesh = group?.meshes[anchor.part]
  if (!mesh) return anchor
  const [a,b,c] = anchor.face.map(i => mesh.getVertexPosition(i, new Vector3()).applyMatrix4(mesh.matrixWorld))
  const n = b.sub(a).cross(c.sub(a)).normalize()
  if (n.lengthSq() > 0) anchor.normalAtCapture = [n.x, -n.z, n.y]
  return anchor
}

const COMPARE_BYTES = 96 * 1024 * 1024
const MAX_PIXELS = 1_600_000

// Blender's glTF export maps Z up to Y up. Pose channels are local XYZ
// values in degrees and must be converted as a rotation, not by swapping angles.
const basis = new Quaternion().setFromAxisAngle(new Vector3(1,0,0), -Math.PI/2)
const inverseBasis = basis.clone().invert()
function transform(group, { location, rotation, scale }) {
  const node = group.owner
  if (location) node.position.set(location[0], location[2], -location[1])
  if (scale) node.scale.set(scale[0], scale[2], scale[1])
  if (rotation) {
    const [x,y,z] = rotation.map(n => n * Math.PI/180)
    node.quaternion.setFromEuler(new Euler(x,y,z,'ZYX')).premultiply(basis).multiply(inverseBasis)
  }
  node.updateMatrixWorld(true)
  group.moved = true
}

async function decode(buffer, timing, frame) {
  if (buffer.byteLength < 20 || new DataView(buffer).getUint32(0, true) !== 0x46546c67)
    throw Error('Expected a binary GLB or VRM preview.')
  const manager = new LoadingManager()
  manager.setURLModifier(url => {
    if (!/^(blob:|data:)/i.test(url)) throw Error('External model resources are disabled.')
    return url
  })
  const loader = new GLTFLoader(manager)
  loader.register(parser => ({
    name: 'zero_embedded_only',
    beforeRoot() {
      // WebView2's image policy permits embedded PNGs; connect-src blocks
      // the default ImageBitmapLoader's fetch(blob:) and fetch(data:).
      parser.textureLoader = new TextureLoader(manager)
      for (const item of [...(parser.json.images || []), ...(parser.json.buffers || [])]) {
        if (item.uri !== undefined && !/^data:/i.test(item.uri))
          throw Error('Use a model with embedded textures and buffers.')
      }
    },
  }))
  const { scene: root, parser, animations } = await loader.parseAsync(buffer, '')
  let seek, mixer
  if (timing && animations.length && timing.end > timing.start && timing.fps > 0) {
    mixer = new AnimationMixer(root)
    const action = mixer.clipAction(animations[0])
    action.setLoop(LoopOnce, 1).play()
    action.clampWhenFinished = true
    action.paused = true
    // Drive the clip by Blender frame, including the last sample. Let the
    // transport handle looping instead of wrapping at the last key.
    seek = n => {
      action.time = (Math.min(timing.end, Math.max(timing.start, n)) - timing.start) / timing.fps
      mixer.update(0)
      root.updateMatrixWorld(true)
    }
    seek(frame)
    root.traverse(o => { if (o.isSkinnedMesh) o.frustumCulled = false })
  }
  const json = parser.json
  const format = json.extensions?.VRMC_vrm ? 'VRM 1.0' : json.extensions?.VRM ? 'VRM 0.x' : 'GLB'
  if (format === 'VRM 0.x') root.rotation.y = Math.PI
  // A glTF node may have several material primitives or be a parent of
  // other Blender objects. Group just its own primitives. Preserve exact
  // source names because Three cleans up punctuation and whitespace.
  const model = indexModel(root, format, mesh => {
    for (let p = mesh; p; p = p.parent) {
      const node = json.nodes?.[parser.associations.get(p)?.nodes]
      if (node?.mesh !== undefined) return [p, node.name]
    }
    return [mesh]
  })
  // An agent can inspect a rig or parent that has no geometry of its own.
  // Retain just its node reference. Gather descendant meshes on first use.
  model.parents = new Map()
  root.traverse(node => {
    const source = json.nodes?.[parser.associations.get(node)?.nodes]
    if (source?.name && source.mesh === undefined && node.children.length)
      model.parents.set(source.name, model.parents.has(source.name) ? null : {node})
  })
  if (seek) {
    model.frame = frame
    model.seek = n => {
      seek(n)
      model.frame = n
      for (const group of model.groups) group.moved = true
    }
    for (const clip of animations) for (const track of clip.tracks)
      model.memory += track.times.byteLength + track.values.byteLength
    const dispose = model.dispose
    model.dispose = () => { mixer.stopAllAction(); mixer.uncacheRoot(root); dispose() }
  }
  return model
}

function boundsFor(group) {
  if (group.moved) {
    group.bounds.makeEmpty()
    for (const mesh of group.meshes) {
      if (mesh.isSkinnedMesh) mesh.computeBoundingBox()
      const box = mesh.isSkinnedMesh || mesh.isInstancedMesh ? mesh : mesh.geometry
      group.bounds.union(box.boundingBox.clone().applyMatrix4(mesh.matrixWorld))
    }
    group.moved = false
  }
  return group.bounds
}

function indexModel(root, format, identify) {
  root.updateMatrixWorld(true)

  const geometries = new Set(), materials = new Set(), textures = new Set(), skeletons = new Set()
  const groups = [], owners = new Map(), instances = [], bytes = new Set()
  const bounds = new Box3(), names = new Map()
  let memory = 0
  root.traverse(o => {
    // Use Studio's fixed lighting instead of including lights exported by the DCC.
    if (o.isLight || o.isPoints || o.isLine) o.visible = false
    if (o.skeleton) skeletons.add(o.skeleton)
    if (o.geometry) geometries.add(o.geometry)
    if (o.material) for (const m of [].concat(o.material)) materials.add(m)
    if (!o.isMesh) return

    if (o.isInstancedMesh) instances.push(o)
    const [owner, sourceName] = identify(o)
    let group = owners.get(owner)
    if (!group) {
      const name = sourceName || owner.name || 'Mesh ' + (groups.length + 1)
      group = { name, owner, index: groups.length, bounds: new Box3(), meshes: [], materials: new Set(), triangles: 0 }
      groups.push(group)
      owners.set(owner, group)
      if (names.has(name)) names.get(name).ambiguous = group.ambiguous = true
      names.set(name, group)
    }
    group.meshes.push(o)
    owners.set(o, group)
    for (const material of [].concat(o.material)) group.materials.add(material)
    const geometry = o.geometry
    group.triangles += Math.floor((geometry.index?.count ?? geometry.attributes.position.count) / 3)
      * (o.isInstancedMesh ? o.count : 1)
    const box = o.isSkinnedMesh || o.isInstancedMesh ? o : geometry
    if (!box.boundingBox) box.computeBoundingBox()
    group.bounds.union(box.boundingBox.clone().applyMatrix4(o.matrixWorld))
    bounds.union(group.bounds)
  })

  // Release the node lookup, which holds the parser and the original GLB buffer.
  identify = null
  // Estimate decoded resources, including shared, interleaved attribute buffers.
  for (const g of geometries) {
    for (const a of [g.index, ...Object.values(g.attributes), ...Object.values(g.morphAttributes).flat()])
      if (a?.array?.buffer) bytes.add(a.array.buffer)
  }
  for (const b of bytes) memory += b.byteLength
  for (const m of materials) for (const t of Object.values(m)) if (t?.isTexture) textures.add(t)
  for (const t of textures) memory += (t.image?.width ?? 0) * (t.image?.height ?? 0) * 4 * (t.generateMipmaps ? 4/3 : 1)
  for (const instance of instances) memory += instance.instanceMatrix.array.byteLength

  function dispose() {
    root.removeFromParent()
    for (const collection of [geometries, materials, textures, skeletons, instances])
      for (const object of collection) object.dispose()
    for (const t of textures) t.image?.close?.()
  }
  if (bounds.isEmpty() || !Number.isFinite(bounds.getSize(new Vector3()).length())) {
    dispose()
    throw Error('No visible mesh found in the Blender preview.')
  }
  return { root, groups, owners, names, bounds, memory, format, dispose, materials }
}

export function viewport(canvas, pick, stats) {
  const renderer = new WebGLRenderer({ canvas, alpha: true, antialias: true })
  const scene = new Scene(), camera = new PerspectiveCamera(30)
  const ray = new Raycaster()
  scene.add(new HemisphereLight(0xfff9ff, 0xffe2ed, 1.5))
  for (const [x,y,z,color,power] of [[-4,7,4,0xfff2e1,2.05], [4,1,3,0xccdcff,.65], [3,3,-4,0xbbdcff,3.2]]) {
    const light = new DirectionalLight(color, power)
    light.position.set(x,y,z)
    scene.add(light)
  }
  const grid = new GridHelper(24, 80, 0xc2cee0, 0x8898b6)
  grid.material.transparent = true
  grid.material.opacity = .18
  grid.material.depthWrite = false
  grid.material.onBeforeCompile = shader => {
    shader.vertexShader = 'varying vec2 gridPoint;\n' + shader.vertexShader.replace(
      '#include <begin_vertex>', '#include <begin_vertex>\ngridPoint = position.xz;')
    shader.fragmentShader = 'varying vec2 gridPoint;\n' + shader.fragmentShader.replace(
      '#include <color_fragment>', '#include <color_fragment>\ndiffuseColor.a *= 1. - smoothstep(1., 10., length(gridPoint));')
  }
  const outline = new Box3Helper(new Box3(), 0x90c6ff)
  outline.material.transparent = true
  outline.material.opacity = .85
  outline.material.depthWrite = false
  outline.renderOrder = 1
  scene.add(grid, outline)
  const motion = motionOverlay(scene)
  // Keep the cage marker outside the model to exclude it from picking,
  // bounds and the GLB resource cache. The point list is bounded by Blender.
  let cage
  function clearCage(){
    for (const part of cage?.parts??[]) {
      part.removeFromParent()
      part.geometry.dispose()
      part.material.dispose()
    }
    cage=undefined
  }
  function updateCage(){
    if(!cage)return
    const group=visibleGroup(cage.name)
    for(const part of cage.parts) {
      part.visible=!!group&&!draft&&!compare
      if(!part.visible)continue
      part.matrix.copy(group.owner.matrixWorld)
      part.matrixWorldNeedsUpdate=true
    }
  }

  let current, previous, width = 0, height = 0, requested = 0, generation = 0, disposed = false
  let selected = -1, hidden = new Set(), compare = false, wire = false
  let draft
  let manipulator, toolVersion = 0
  const target = new Vector3(), fitSize = new Vector3()
  let extent = 0
  let yaw = .395, pitch = .17, zoom = 1, drag
  const trace = activity(scene)
  const reduced = window.matchMedia?.('(prefers-reduced-motion: reduce)')
  const traceVisible = name => !hidden.has(name)
  let overlay, tracking, transition
  const boxes = [], point = new Vector3(), meshBox = new Box3()

  function visibleGroup(name) {
    const group = current.names.get(name)
    return hidden.has(name) || group?.ambiguous ? undefined : group
  }
  function targetMeshes(name) {
    if (current.names.has(name)) return visibleGroup(name)?.meshes
    const parent = current.parents?.get(name)
    if (!parent) return
    if (!parent.meshes) {
      parent.meshes = []
      parent.node.traverse(node => { if (node.isMesh) parent.meshes.push(node) })
    }
    return parent.meshes
  }
  function followTarget(agent, box) {
    if (drag || manipulator?.dragging()) { transition = undefined; return }
    if (tracking?.actor !== agent.actor || tracking?.name !== agent.name || tracking?.angle !== agent.angle) {
      const from = {target:target.clone(), size:fitSize.clone(), yaw, pitch, zoom}
      // Match Blender view.py's inspection directions in glTF Y-up space.
      const angle = {front:[0,0],side:[Math.PI/2,0],top:[0,1.565],
        iso:[Math.atan2(1,2), Math.atan2(1,Math.sqrt(5))]}[agent.angle]
      if (angle) [yaw,pitch] = angle
      fit(box)
      const turn = yaw - from.yaw
      transition = {from, size:fitSize.clone(), pitch, turn:Math.atan2(Math.sin(turn),Math.cos(turn)), start:performance.now()}
    }
    box.getCenter(target)
    if (!transition) return
    const {from,size,turn,start} = transition
    const t = reduced?.matches ? 1 : Math.min(1,(performance.now()-start)/340)
    const eased = t*t*(3-2*t)
    target.lerp(from.target,1-eased)
    fitSize.lerpVectors(from.size,size,eased)
    yaw = from.yaw + turn*eased
    pitch = from.pitch + (transition.pitch-from.pitch)*eased
    zoom = from.zoom + (1-from.zoom)*eased
    if (t<1) schedule()
    else transition = undefined
  }

  function updatePresence() {
    // Keep a bounded pool, so polling never allocates new GL resources.
    for (const box of boxes) if (box) box.visible = false
    if (!overlay || draft || compare) { tracking = transition = undefined; return }
    let following
    for (const [index, agent] of overlay.agents.entries()) {
      const meshes = targetMeshes(agent.name)
      if (!meshes?.length) continue
      let box = boxes[index]
      if (!box) {
        box = boxes[index] = new Box3Helper(new Box3())
        box.material.transparent = true
        box.material.opacity = .7
        box.material.depthWrite = false
        scene.add(box)
      }
      box.material.color.set(agent.color)
      // Transform cached local bounds. Reskinning every vertex for every
      // participant on every animation frame would stall large characters.
      box.box.makeEmpty()
      for (const mesh of meshes) {
        if (!mesh.layers.isEnabled(0)) continue
        const source = mesh.isSkinnedMesh || mesh.isInstancedMesh ? mesh : mesh.geometry
        box.box.union(meshBox.copy(source.boundingBox).applyMatrix4(mesh.matrixWorld))
      }
      if (box.box.isEmpty()) continue
      box.visible = true
      if (agent.actor === overlay.follow) {
        following = agent
        followTarget(agent, box.box)
      }
    }
    if (!following) transition = undefined
    tracking = following
  }

  function projectMarkers() {
    if (!overlay || draft || compare) return
    function project(key, valid) {
      if (valid) point.project(camera)
      const visible = valid && Math.abs(point.z) <= 1 && Math.abs(point.x) <= 1 && Math.abs(point.y) <= 1
      // The reference pane can move the canvas to the right half of the viewport.
      overlay.position(key, visible, canvas.offsetLeft+(point.x+1)*width/2, canvas.offsetTop+(1-point.y)*height/2)
    }
    overlay.agents.forEach((agent,i) => {
      const box = boxes[i]
      const event = agent.recorded && trace.current(agent.actor)
      const exact = event && trace.position(agent.actor, point)
      if (!exact && box?.visible) box.box.getCenter(point)
      project(agent.actor, exact || box?.visible)
      if (exact) overlay.describe(agent.actor, event)
    })
    for (const pin of overlay.pins)
      project('pin-'+pin.id, anchorPoint(visibleGroup(pin.name), pin, point))
  }

  function drawSide(model, x, w, selection) {
    current.root.visible = current === model
    if (previous) previous.root.visible = previous === model
    outline.visible = !!selection && !hidden.has(selection.name)
    if (outline.visible) outline.box.copy(boundsFor(selection))
    renderer.setViewport(x, 0, w, height)
    renderer.setScissor(x, 0, w, height)
    renderer.render(scene, camera)
  }

  function render() {
    requested = 0
    if (!current || !width || !height || disposed) return
    updateCage()
    motion.update(current, !!(draft||compare), targetMeshes)
    updatePresence()
    const split = draft || compare && previous, w = split ? width / 2 : width
    camera.aspect = w / height
    // Fit the front face with room for the object's depth. Both sides share
    // one world-space camera so movement between snapshots stays visible.
    const span = Math.max(fitSize.x / camera.aspect, fitSize.y, fitSize.z * .6, 1e-5)
    const distance = (span * 2.2 + fitSize.z * .5) / zoom
    camera.near = distance / 1000
    camera.far = distance + Math.max(fitSize.length(), extent) * 16
    camera.updateProjectionMatrix()
    camera.position.set(Math.sin(yaw)*Math.cos(pitch), Math.sin(pitch), Math.cos(yaw)*Math.cos(pitch))
      .multiplyScalar(distance).add(target)
    camera.lookAt(target)
    if (trace.draw(camera, Date.now(), !!overlay && !draft && !compare,
        overlay?.trails, reduced?.matches, traceVisible)) schedule()
    const selection = current.groups[selected]
    renderer.setScissorTest(!!split)
    if (draft) {
      // Draw twice without duplicating geometry. Restore the untouched model
      // even if the second render fails, so capture and the next proposal agree.
      drawSide(current, 0, w, draft.group)
      try {
        draft.apply()
        drawSide(current, w, w, draft.group)
      } finally { draft.restore() }
    } else {
      if (split) drawSide(previous, 0, w, previous.names.get(selection?.name))
      drawSide(current, split ? w : 0, w, selection)
    }
    projectMarkers()
  }
  function schedule() {
    if (!disposed && current && !requested) requested = requestAnimationFrame(render)
  }
  function resize() {
    width = canvas.clientWidth
    height = canvas.clientHeight
    if (!width || !height) return
    const ratio = Math.min(devicePixelRatio, 2, Math.sqrt(MAX_PIXELS / (width * height)))
    renderer.setDrawingBufferSize(width, height, ratio)
    schedule()
  }
  const observer = new ResizeObserver(resize)
  observer.observe(canvas)
  resize()

  function updateModel(model) {
    for (const group of model.groups) {
      // Hiding a mesh via object.visible also hides all its child objects.
      // Layers keep child objects independently selectable and visible.
      for (const mesh of group.meshes) mesh.layers.set(hidden.has(group.name) ? 1 : 0)
    }
    for (const material of model.materials) if ('wireframe' in material) material.wireframe = wire
  }
  function fit(box) {
    box.getCenter(target)
    box.getSize(fitSize)
    // Project the bounding box once at fit time. Orbiting then keeps a
    // constant camera distance, even for wide objects viewed from the side.
    const {x,y,z} = fitSize
    const cy = Math.abs(Math.cos(yaw)), sy = Math.abs(Math.sin(yaw))
    const cp = Math.abs(Math.cos(pitch)), sp = Math.abs(Math.sin(pitch))
    const depth = x * sy + z * cy
    fitSize.set(x * cy + z * sy, y * cp + depth * sp, y * sp + depth * cp)
    zoom = 1
    schedule()
  }
  function reset(side = .395, angle = .17) {
    overlay?.navigate()
    yaw = side
    pitch = angle
    if (current) fit(current.bounds)
  }
  function portrait() {
    if (!current) return
    reset(.395, .093)
    current.bounds.getSize(fitSize)
    target.y += fitSize.y * .151
    fitSize.set(fitSize.x * 1.1, fitSize.y * .74, 0)
  }
  function scale(by) {
    overlay?.navigate()
    transition = undefined
    zoom = Math.max(.04, Math.min(150, zoom * by))
    schedule()
  }

  const events = new AbortController()
  const on = (name, fn) => canvas.addEventListener(name, fn, {signal: events.signal, passive:false})
  on('webglcontextrestored', schedule)
  on('contextmenu', e => e.preventDefault())
  on('wheel', e => {
    e.preventDefault()
    if (manipulator?.dragging()) return
    scale(Math.exp(-e.deltaY * (e.deltaMode ? .03 : .001)))
  })
  on('pointerdown', e => {
    if (!current || drag) return
    // Take over immediately, even for a click or a gizmo drag without orbiting.
    overlay?.navigate()
    if (manipulator?.down(e)) return
    canvas.setPointerCapture(e.pointerId)
    drag = { id:e.pointerId, x:e.clientX, y:e.clientY, yaw, pitch, pan:e.shiftKey || e.button !== 0,
      target:target.clone(), units:camera.position.distanceTo(target) * .536 / height }
  })
  on('pointermove', e => {
    if (!drag) manipulator?.move(e)
    if (drag?.id !== e.pointerId) return
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y
    if (drag.pan) {
      const direction = new Vector3(-dx, dy, 0).applyQuaternion(camera.quaternion)
      target.copy(drag.target).addScaledVector(direction, drag.units)
    } else {
      yaw = drag.yaw - dx * .008
      pitch = Math.min(1.565, Math.max(-1.565, drag.pitch + dy * .006))
    }
    schedule()
  })
  on('lostpointercapture', e => {
    manipulator?.lost(e)
    if (drag?.id === e.pointerId) drag = null
  })
  window.addEventListener('blur', () => manipulator?.cancel(), {signal:events.signal})
  window.addEventListener('keydown', e => {
    if (e.key === 'Escape' && manipulator?.dragging()) {
      e.preventDefault()
      e.stopPropagation()
      manipulator.cancel()
    }
  }, {signal:events.signal, capture:true})
  on('pointerup', e => {
    manipulator?.up(e)
    if (drag?.id !== e.pointerId) return
    const click = !drag.pan && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 5
    drag = null
    if (!click || draft) return
    const split = compare && previous, w = split ? width / 2 : width
    const model = split && e.offsetX < w ? previous : current
    if (model.seek) for (const group of model.groups) for (const mesh of group.meshes) {
      if (mesh.isSkinnedMesh) {
        mesh.computeBoundingSphere()
        mesh.computeBoundingBox()
      }
    }
    ray.setFromCamera({ x:e.offsetX % w / w * 2 - 1, y:1 - e.offsetY / height * 2 }, camera)
    const hit = ray.intersectObject(model.root).find(h => h.object.isMesh)
    const group = model.owners.get(hit?.object)
    if (overlay?.place && !split) {
      overlay.place(group && !group.ambiguous && withNormal(group, surfaceAnchor(group, hit)))
      return
    }
    if (group) {
      const index = model === current ? group.index : current.names.get(group.name)?.index
      if (index !== undefined) {
        // Use the bind position for skinned and morphed vertices so the
        // nearest-element lookup uses Blender's original editable mesh.
        const anchor=!split&&!group.ambiguous&&surfaceAnchor(group,hit)
        let local
        if (anchor) {
          const p=new Vector3(), v=new Vector3()
          anchor.face.forEach((idx,i)=>p.addScaledVector(v.fromBufferAttribute(
            hit.object.geometry.attributes.position,idx),anchor.weights[i]))
          local={name:group.name,point:[p.x,-p.z,p.y]}
        }
        pick(index,local)
      }
    }
  })

  function show(next, keepView) {
    clearCage()
    motion.clear()
    toolVersion++
    manipulator?.detach()
    draft = undefined
    previous?.dispose()
    const retain = keepView && current && current.memory + next.memory <= COMPARE_BYTES
    previous = retain ? current : undefined
    if (!retain) current?.dispose()
    current = next
    scene.add(current.root)
    const size = current.bounds.getSize(new Vector3())
    extent = size.length()
    current.bounds.getCenter(grid.position)
    grid.position.y = current.bounds.min.y
    grid.scale.setScalar(Math.max(size.x,size.y,size.z) / 3)
    if (!keepView || !fitSize.lengthSq()) reset()
    updateModel(current)
    stats(current.groups.map(g => ({name:g.name, triangles:g.triangles, materials:g.materials.size})),
      current.materials.size)
    schedule()
    return current.format
  }

  return {
    sample(root) {
      if (disposed) throw Error('Studio viewport closed.')
      generation++
      const order = ['Jacket', 'Hair', 'Headset', 'Face', 'Base layer', 'Boots']
      const owners = new Set(order.map(name => root.getObjectByName(name)))
      const sample = indexModel(root, 'Sample', mesh => {
        for (let p = mesh; p; p = p.parent) if (owners.has(p)) return [p]
        return [mesh]
      })
      sample.groups.sort((a,b) => order.indexOf(a.name) - order.indexOf(b.name))
      sample.groups.forEach((g,i) => g.index = i)
      show(sample, false)
      portrait()
    },
    /** @param {import('./scene').Playback | null} [timing] */
    async load(data, keepView = false, timing = null, frame = 1) {
      if (disposed) throw Error('Studio viewport closed.')
      const seq = ++generation
      const next = await decode(data, timing, frame)
      if (seq !== generation) {
        next.dispose()
        throw new DOMException('Preview superseded.', 'AbortError')
      }
      return show(next, keepView)
    },
    canCompare: () => !!previous,
    canPlay: () => !!current?.seek,
    cage(name, coords, closed=true){
      clearCage()
      if(!disposed&&coords.length){
        const points=coords.map(([x,y,z])=>new Vector3(x,z,-y))
        const style={color:0xffbd53,depthTest:false,depthWrite:false,transparent:true}
        const geometry=()=>new BufferGeometry().setFromPoints(points)
        const parts=[new Points(geometry(),new PointsMaterial({...style,size:8,sizeAttenuation:false}))]
        if(points.length>1){
          const Edge=points.length===2||!closed?Line:LineLoop
          parts.push(new Edge(geometry(),new LineBasicMaterial(style)))
        }
        for(const part of parts){
          part.matrixAutoUpdate=false
          part.renderOrder=9
          scene.add(part)
        }
        cage={name,parts}
      }
      schedule()
    },
    motion(options) { motion.configure(options); schedule() },
    shader(name, material, graph, commit=false) {
      const available=shaderPreview(current,name,material,graph,wire,commit)
      schedule()
      return available
    },
    stopFollowing() { overlay?.navigate() },
    presence(options) {
      if (overlay?.events !== options?.events) trace.update(options?.events ?? [])
      overlay = options
      canvas.style.cursor = options?.place ? 'crosshair' : ''
      schedule()
    },
    focusPin(pin) {
      const group = current && visibleGroup(pin.name)
      if (!group || !anchorPoint(group, pin, point)) return false
      overlay?.navigate()
      fit(boundsFor(group))
      target.copy(point)
      return true
    },
    async tool(item, channel, apply) {
      const version = ++toolVersion
      manipulator?.detach()
      if (!item || !channel || disposed) return
      const group = current?.names.get(item.name)
      if (!group || group.owner.parent !== current.root || !item.plain)
        throw Error('Edit this object in the inspector.')
      if (!manipulator) {
        const {gizmo} = await import('./gizmo.mjs')
        if (disposed || version !== toolVersion) return
        manipulator = gizmo(scene, camera, canvas, basis, transform, schedule)
      }
      manipulator.attach(group, item, channel, apply)
    },
    /** Apply cumulative transform deltas for this exact snapshot. */
    deltas(changes) {
      if (!current || !changes.length) return
      for (const change of changes) {
        const group = current.names.get(change.name)
        if (!group) continue
        applyMaterials(group, change)
        applyGeometry(group, change)
        if (!manipulator?.reconciled(group, change)) transform(group, change)
      }
      current.bounds.makeEmpty()
      for (const group of current.groups) current.bounds.union(boundsFor(group))
      extent = current.bounds.getSize(new Vector3()).length()
      schedule()
    },
    variant(op) {
      draft = undefined
      schedule()
      const group = op && current?.names.get(op.name)
      if (!group) return false
      const {kind, value, bone} = op.edit
      const node = group.owner
      if (['roughness','metallic'].includes(kind) && group.materials.size === 1) {
        const [material] = group.materials
        const key = kind === 'metallic' ? 'metalness' : kind
        if (!(key in material) || material[key+'Map']) return false
        const original = material[key]
        draft = {group, apply: () => material[key] = value, restore: () => material[key] = original}
      } else if (kind === 'color' && group.materials.size === 1) {
        const [material] = group.materials
        if (!material.color) return false
        const original = material.color.clone()
        draft = {group, apply: () => material.color.set(value), restore: () => material.color.copy(original)}
      } else if (!bone && ['location','rotation','scale'].includes(kind) && !current.seek &&
                 node.parent === current.root && group.meshes.every(m => !m.isSkinnedMesh)) {
        const {position, quaternion, scale} = node
        const p = position.clone(), q = quaternion.clone(), s = scale.clone()
        draft = {group, apply: () => transform(group, {[kind]:value}), restore: () => {
          position.copy(p)
          quaternion.copy(q)
          scale.copy(s)
          node.updateMatrixWorld(true)
          group.moved = true
        }}
      }
      return !!draft
    },
    seek(frame) {
      if (!current?.seek) return
      current.seek(frame)
      schedule()
    },
    update(state) {
      selected = state.selected
      grid.visible = state.grid
      wire = state.wire
      compare = state.compare
      if (!current) return
      hidden = new Set(state.hidden.map(i => current.groups[i]?.name))
      updateModel(current)
      if (previous) updateModel(previous)
      schedule()
    },
    reset, scale, portrait,
    focus() {
      overlay?.navigate()
      fit(current?.groups[selected] ? boundsFor(current.groups[selected]) : current?.bounds ?? new Box3())
    },
    annotationPicker() {
      const model = current, frame = model.frame
      const pick = annotationPicker(model, camera, draft ? 'proposal' : compare && previous ? 'previous' : '')
      return marks => {
        if (disposed || current !== model || model.frame !== frame)
          throw Error('The viewport changed. Capture the scene again.')
        return pick(marks).map(pin => pin && withNormal(model.names.get(pin.name), pin))
      }
    },
    capture() {
      if (!current || disposed || !width || !height) throw Error('Open a scene to capture it.')
      // Render synchronously for this copy only. No preserveDrawingBuffer on normal frames.
      cancelAnimationFrame(requested)
      render()
      const image = document.createElement('canvas')
      image.width = canvas.width
      image.height = canvas.height
      const ctx = image.getContext('2d')
      ctx.fillStyle = '#363d49'
      ctx.fillRect(0, 0, image.width, image.height)
      ctx.drawImage(canvas, 0, 0)
      return image.toDataURL('image/png')
    },
    destroy() {
      if (disposed) return
      disposed = true
      trace.dispose()
      generation++
      observer.disconnect()
      events.abort()
      clearCage()
      motion.clear()
      manipulator?.dispose()
      cancelAnimationFrame(requested)
      previous?.dispose()
      current?.dispose()
      current = previous = undefined
      grid.dispose()
      outline.dispose()
      for (const box of boxes) box?.dispose()
      renderer.dispose()
    },
  }
}
