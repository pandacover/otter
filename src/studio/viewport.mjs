// @ts-nocheck
import { activity } from './activity.mjs'
// Lazy-loaded by Studio only. A single WebGL context renders both sides of a comparison.
import {
  AnimationMixer, Box3, Box3Helper, DirectionalLight, GridHelper, HemisphereLight, LoadingManager, LoopOnce,
  Euler, OrthographicCamera, Quaternion, Raycaster, Scene, TextureLoader, Vector3, WebGLRenderer,
} from 'three'
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js'
import { anchorPoint, surfaceAnchor } from './anchors.mjs'
import { annotationPicker } from './annotation.mjs'
import { shaderPreview } from './shader.mjs'
import { applyMaterials, applyGeometry } from './materials.mjs'

// Blender view.projection expressed in glTF's Y-up coordinates. A saved
// lens already includes orbit, pan and zoom. Its center is in Blender XYZ.
const angles = {
  front:[0,0], back:[Math.PI,0], side:[Math.PI/2,0], right:[Math.PI/2,0],
  left:[-Math.PI/2,0], top:[0,Math.PI/2], bottom:[0,-Math.PI/2],
  iso:[Math.atan2(1,2), Math.atan2(1,Math.sqrt(5))],
}
const radians = Math.PI / 180
function frameBox(box, center, size, yaw, pitch, view) {
  const lens = view?.lens
  if (lens?.scale > 0 && lens.center) {
    const [x,y,z] = lens.center
    center.set(x,z,-y)
    size.set(lens.scale,lens.scale,0)
    return
  }
  box.getCenter(center)
  const {x,y,z} = box.getSize(size)
  const cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch)
  const w = Math.abs(x*cy) + Math.abs(z*sy)
  const h = Math.abs(y*cp) + (Math.abs(x*sy) + Math.abs(z*cy))*Math.abs(sp)
  if (!view) {
    size.set(w*1.12,h*1.12,0)
    return
  }
  // Fit Blender's square observation inside either a wide or tall canvas.
  const span = 1.075 * Math.max(w,h,1e-5) / (view.zoom || 1)
  const [dx,dy] = view.pan ?? [0,0]
  center.x += (dx*cy - dy*sy*sp)*span
  center.y += dy*cp*span
  center.z -= (dx*sy + dy*cy*sp)*span
  size.set(span,span,0)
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
  const scene = new Scene(), camera = new OrthographicCamera()
  const ray = new Raycaster()
  scene.add(new HemisphereLight(0xfff9ff, 0xffe2ed, 1.5))
  for (const [x,y,z,color,power] of [[-4,7,4,0xfff2e1,2.05], [4,1,3,0xccdcff,.65], [3,3,-4,0xbbdcff,3.2]]) {
    const light = new DirectionalLight(color, power)
    light.position.set(x,y,z)
    scene.add(light)
  }
  const grid = new GridHelper(24, 80, 0xc2cee0, 0x8898b6)
  grid.visible = false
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

  let current, previous, width = 0, height = 0, requested = 0, generation = 0, disposed = false
  let selected = -1, hidden = new Set(), compare = false, wire = false
  const target = new Vector3(), fitSize = new Vector3()
  let extent = 0
  let yaw = .395, pitch = .17, zoom = 1, drag
  const trace = activity(scene)
  const reduced = window.matchMedia?.('(prefers-reduced-motion: reduce)')
  const traceVisible = name => !hidden.has(name)
  let overlay, directed, lastMove
  const goal = new Vector3(), goalSize = new Vector3(), viewBox = new Box3()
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
  function meshBounds(meshes, bounds) {
    bounds.makeEmpty()
    // Reuse local bounds during playback. Reskinning an entire rig for
    // each cursor on each display frame would interrupt the animation.
    for (const mesh of meshes ?? []) {
      if (!mesh.layers.isEnabled(0)) continue
      const source = mesh.isSkinnedMesh || mesh.isInstancedMesh ? mesh : mesh.geometry
      bounds.union(meshBox.copy(source.boundingBox).applyMatrix4(mesh.matrixWorld))
    }
    return !bounds.isEmpty()
  }

  function followTarget(view, box) {
    const lens = view.lens
    const [azimuth,elevation] = angles[lens?.angle ?? view.angle] ?? (directed ? angles.iso : [yaw,pitch])
    const [dx,dy] = lens?.orbit ?? view.orbit ?? [0,0]
    const toYaw = azimuth + dx*radians, toPitch = elevation + dy*radians
    frameBox(box, goal, goalSize, toYaw, toPitch, directed)

    // Dampen toward a moving target. Repeated polls and model replacements
    // never restart the motion, and a long idle gap doesn't cause a jump.
    const now = performance.now()
    const turn = a => Math.atan2(Math.sin(a),Math.cos(a))
    const horizontal = turn(toYaw-yaw), vertical = turn(toPitch-pitch)
    fitSize.divideScalar(zoom)
    zoom = 1
    const threshold = Math.max(goalSize.lengthSq(), 1e-10) * 1e-7
    const settled = Math.abs(horizontal)+Math.abs(vertical) < .0003 &&
      target.distanceToSquared(goal) < threshold && fitSize.distanceToSquared(goalSize) < threshold
    const dt = lastMove === undefined ? 16 : Math.min(48,now-lastMove)
    const t = reduced?.matches || settled ? 1 : 1-Math.exp(-dt/64)
    target.lerp(goal,t)
    fitSize.lerp(goalSize,t)
    yaw += horizontal*t
    pitch += vertical*t
    lastMove = t < 1 ? now : undefined
    if (t < 1) schedule()
  }

  function updatePresence() {
    for (const box of boxes) if (box) box.visible = false
    if (compare) return
    let following
    for (const [index, agent] of (overlay?.agents ?? []).entries()) {
      const meshes = targetMeshes(agent.name)
      if (!meshes?.length) continue
      let box = boxes[index]
      if (!box) {
        box = boxes[index] = new Box3Helper(new Box3())
        box.material.transparent = true
        box.material.opacity = .45
        box.material.depthWrite = false
        scene.add(box)
      }
      box.material.color.set(agent.color)
      box.visible = meshBounds(meshes, box.box)
      if (box.visible && agent.actor === overlay.follow) following = {agent,box:box.box}
    }
    if (drag) return
    if (directed) {
      const found = !directed.lens && meshBounds(targetMeshes(directed.name),viewBox)
      followTarget(directed, found ? viewBox : current.bounds)
    } else if (following) followTarget(following.agent, following.box)
    else lastMove = undefined
  }

  function projectMarkers() {
    if (!overlay || compare) return
    function project(key, valid) {
      if (valid) point.project(camera)
      const visible = valid && Math.abs(point.z) <= 1 && Math.abs(point.x) <= 1 && Math.abs(point.y) <= 1
      // The reference pane can move the canvas to the right half of the viewport.
      overlay.position(key, visible, canvas.offsetLeft+(point.x+1)*width/2, canvas.offsetTop+(1-point.y)*height/2, width, height)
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
    updatePresence()
    const split = compare && previous, w = split ? width / 2 : width
    const aspect = w / height
    const half = Math.max(fitSize.x / aspect, fitSize.y, 1e-8) / (2*zoom)
    camera.left = -half*aspect
    camera.right = half*aspect
    camera.top = half
    camera.bottom = -half
    // Distance affects clipping only. Leave room for geometry on either
    // side of an off-center lens, including at high inspection zoom.
    const distance = current.bounds.getCenter(point).distanceTo(target) + Math.max(.1, extent*8)
    camera.near = .001
    camera.far = distance * 2
    camera.updateProjectionMatrix()
    camera.rotation.set(-pitch,yaw,0,'YXZ')
    camera.position.set(0,0,distance).applyQuaternion(camera.quaternion).add(target)
    if (trace.draw(camera, Date.now(), !!overlay && !compare,
        overlay?.trails, reduced?.matches, traceVisible)) schedule()
    const selection = current.groups[selected]
    renderer.setScissorTest(!!split)
    if (split) drawSide(previous, 0, w, previous.names.get(selection?.name))
    drawSide(current, split ? w : 0, w, selection)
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
    frameBox(box, target, fitSize, yaw, pitch)
    zoom = 1
    schedule()
  }
  function navigate() {
    directed = lastMove = undefined
    overlay?.navigate()
  }
  function reset(side = .395, angle = .17) {
    navigate()
    yaw = side
    pitch = angle
    if (current) fit(current.bounds)
  }
  function scale(by) {
    navigate()
    zoom = Math.max(.04, Math.min(150, zoom * by))
    schedule()
  }

  const events = new AbortController()
  const on = (name, fn) => canvas.addEventListener(name, fn, {signal: events.signal, passive:false})
  on('webglcontextrestored', schedule)
  on('contextmenu', e => e.preventDefault())
  on('wheel', e => {
    e.preventDefault()
    scale(Math.exp(-e.deltaY * (e.deltaMode ? .03 : .001)))
  })
  on('pointerdown', e => {
    if (!current || drag) return
    canvas.setPointerCapture(e.pointerId)
    drag = { id:e.pointerId, x:e.clientX, y:e.clientY, yaw, pitch, pan:e.shiftKey || e.button !== 0,
      target:target.clone(), units:(camera.top-camera.bottom) / height }
  })
  on('pointermove', e => {
    if (drag?.id !== e.pointerId) return
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y
    if (!drag.moved) {
      if (Math.hypot(dx,dy) < 5) return
      drag.moved = true
      navigate()
    }
    if (drag.pan) {
      const direction = new Vector3(-dx, dy, 0).applyQuaternion(camera.quaternion)
      target.copy(drag.target).addScaledVector(direction, drag.units)
    } else {
      yaw = drag.yaw - dx * .008
      pitch = drag.pitch + dy * .006
    }
    schedule()
  })
  on('lostpointercapture', e => {
    if (drag?.id === e.pointerId) {
      drag = null
      schedule()
    }
  })
  on('pointerup', e => {
    if (drag?.id !== e.pointerId) return
    const click = !drag.pan && !drag.moved && Math.hypot(e.clientX-drag.x,e.clientY-drag.y) < 5
    drag = null
    schedule()
    if (!click) return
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
      overlay.place(group && !group.ambiguous ? surfaceAnchor(group, hit) : undefined)
      return
    }
    if (group) {
      const index = model === current ? group.index : current.names.get(group.name)?.index
      if (index !== undefined) pick(index)
    }
  })

  function show(next, keepView) {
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
    if (!keepView || !fitSize.lengthSq()) {
      yaw = .395
      pitch = .17
      lastMove = undefined
      fit(current.bounds)
    }
    updateModel(current)
    stats(current.groups.map(g => ({name:g.name, triangles:g.triangles, materials:g.materials.size})),
      current.materials.size)
    schedule()
    return current.format
  }

  return {
    /** @param {import('./scene').Playback | null} [timing] */
    async load(data, keepView = false, timing = null, frame = 1, isCurrent = () => true) {
      if (disposed) throw Error('Studio viewport closed.')
      const seq = ++generation
      const next = await decode(data, timing, frame)
      if (seq !== generation || !isCurrent()) {
        next.dispose()
        throw new DOMException('Preview superseded.', 'AbortError')
      }
      return show(next, keepView)
    },
    canCompare: () => !!previous,
    canPlay: () => !!current?.seek,
    /** Studio owns the timeline. Camera updates must never rewind it.
     * @param {import('./scene').DirectorView | null} [view] */
    director(view) {
      directed = view
      schedule()
    },
    shader(name, material, graph, commit=false) {
      const available=shaderPreview(current,name,material,graph,wire,commit)
      schedule()
      return available
    },
    stopFollowing: navigate,
    presence(options) {
      if (overlay?.events !== options?.events) trace.update(options?.events ?? [])
      overlay = options
      canvas.style.cursor = options?.place ? 'crosshair' : ''
      schedule()
    },
    focusPin(pin) {
      const group = current && visibleGroup(pin.name)
      if (!group || !anchorPoint(group, pin, point)) return false
      navigate()
      fit(boundsFor(group))
      target.copy(point)
      return true
    },
    /** Apply cumulative transform deltas for this exact snapshot. */
    deltas(changes) {
      if (!current || !changes.length) return
      for (const change of changes) {
        const group = current.names.get(change.name)
        if (!group) continue
        applyMaterials(group, change)
        applyGeometry(group, change)
        transform(group, change)
      }
      current.bounds.makeEmpty()
      for (const group of current.groups) current.bounds.union(boundsFor(group))
      extent = current.bounds.getSize(new Vector3()).length()
      schedule()
    },
    seek(frame) {
      if (!current?.seek) return
      current.seek(frame)
      schedule()
    },
    update(state) {
      selected = state.selected
      grid.visible = !!state.grid
      wire = state.wire
      compare = state.compare
      if (!current) return
      hidden = new Set((state.hidden ?? []).map(i => current.groups[i]?.name))
      updateModel(current)
      if (previous) updateModel(previous)
      schedule()
    },
    reset, scale,
    focus() {
      navigate()
      fit(current?.groups[selected] ? boundsFor(current.groups[selected]) : current?.bounds ?? new Box3())
    },
    annotationPicker() {
      const model = current, frame = model.frame
      const pick = annotationPicker(model, camera, compare && previous ? 'previous' : '')
      return marks => {
        if (disposed || current !== model || model.frame !== frame)
          throw Error('The viewport changed. Capture the scene again.')
        return pick(marks)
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
