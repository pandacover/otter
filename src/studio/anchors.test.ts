import { expect, it } from 'vitest'
// @ts-expect-error Three is a JS-only dependency of the lazy renderer.
import { Bone, BufferGeometry, Float32BufferAttribute, Group, Mesh, OrthographicCamera, Raycaster, Skeleton, SkinnedMesh, Uint16BufferAttribute, Vector3 } from 'three'
import { anchorPoint, surfaceAnchor } from './anchors.mjs'
import { annotationPicker } from './annotation.mjs'

it('maps all six image markers through the captured camera and ignores hidden and missed surfaces',()=>{
  const geo=new BufferGeometry()
  geo.setAttribute('position',new Float32BufferAttribute([-1,-1,0, 1,-1,0, 0,1,0],3))
  const mesh=new Mesh(geo), blocker=new Mesh(geo), root=new Group()
  mesh.position.z=-2
  blocker.position.z=-1
  blocker.layers.set(1)
  root.add(mesh,blocker)
  root.updateMatrixWorld(true)
  const group={name:'Head',meshes:[mesh]}
  const camera=new OrthographicCamera(-1,1,1,-1,.01,10)
  const pick=annotationPicker({root,owners:new Map([[mesh,group]])},camera,'')
  camera.position.x=5
  camera.updateMatrixWorld()
  const marks=Array.from({length:6},(_,i)=>({marker:i+1,x:(45+i)/100,y:.75}))
  const result=pick([...marks,{marker:7,x:.05,y:.05}])
  expect(result.filter(Boolean)).toHaveLength(6)
  expect(result[5]).toMatchObject({name:'Head',marker:6,worldAtCapture:[0,2,-.5],normalAtCapture:[0,-1,0],face:[0,1,2]})
  expect(result[6]).toBeUndefined()
})

it('tracks a picked triangle through deformation and rejects a reindexed surface',()=>{
  const geometry=new BufferGeometry()
  geometry.setAttribute('position',new Float32BufferAttribute([0,0,0, 1,0,0, 0,1,0],3))
  geometry.setIndex([0,1,2])
  geometry.morphAttributes.position=[new Float32BufferAttribute([0,0,0, 1,0,0, 0,1,4],3)]
  const mesh=new Mesh(geometry), group={name:'Sleeve',meshes:[mesh]}
  const ray=new Raycaster(new Vector3(.25,.5,1),new Vector3(0,0,-1))
  const pin=surfaceAnchor(group,ray.intersectObject(mesh)[0])
  mesh.morphTargetInfluences[0]=1
  mesh.position.x=3
  mesh.updateMatrixWorld()
  const point=new Vector3()
  expect(anchorPoint(group,{...pin,normalAtCapture:undefined},point)).toBe(true)
  expect(point.toArray()).toEqual([3.25,.5,2])
  geometry.setIndex([2,1,0])
  expect(anchorPoint(group,pin,point)).toBe(false)
})

it('freezes Blender XYZ and the posed face normal through mirrored nonuniform transforms',()=>{
  const geometry=new BufferGeometry()
  geometry.setAttribute('position',new Float32BufferAttribute([0,0,0, 1,0,0, 0,1,0],3))
  geometry.morphAttributes.position=[new Float32BufferAttribute([0,0,0, 1,0,0, 0,1,2],3)]
  const mesh=new Mesh(geometry), root=new Group(), group={name:'Collar',meshes:[mesh]}
  root.add(mesh)
  root.scale.set(-2,3,4)
  root.position.set(5,6,7)
  mesh.morphTargetInfluences[0]=.5
  root.updateMatrixWorld(true)
  const ray=new Raycaster(new Vector3(4.5,7.5,12),new Vector3(0,0,-1))
  const hit=ray.intersectObject(mesh)[0]
  const pin=surfaceAnchor(group,hit)!
  mesh.morphTargetInfluences[0]=0
  const point=new Vector3()
  expect(anchorPoint(group,pin,point)).toBe(true)
  expect(point.toArray()).toEqual([4.5,7.5,7])
  expect(pin.worldAtCapture).toEqual([4.5,-9,7.5])
  expect(pin.normalAtCapture).toEqual([0,expect.closeTo(.6),expect.closeTo(.8)])
  // A collapsed triangle has no usable barycentric coordinates or normal.
  root.scale.x=0
  root.updateMatrixWorld(true)
  expect(surfaceAnchor(group,hit)).toBeUndefined()
})

it('uses the deformed skin rather than the bind pose or vertex normals',()=>{
  const geometry=new BufferGeometry()
  geometry.setAttribute('position',new Float32BufferAttribute([0,0,0, 1,0,0, 0,1,0],3))
  geometry.setAttribute('skinIndex',new Uint16BufferAttribute([0,0,0,0, 0,0,0,0, 1,0,0,0],4))
  geometry.setAttribute('skinWeight',new Float32BufferAttribute([1,0,0,0, 1,0,0,0, 1,0,0,0],4))
  const mesh=new SkinnedMesh(geometry), base=new Bone(), tip=new Bone()
  mesh.add(base)
  base.add(tip)
  mesh.bind(new Skeleton([base,tip]))
  tip.position.z=1
  mesh.updateMatrixWorld(true)
  const ray=new Raycaster(new Vector3(.25,.5,2),new Vector3(0,0,-1))
  const pin=surfaceAnchor({name:'Sleeve',meshes:[mesh]},ray.intersectObject(mesh)[0])!
  expect(pin.worldAtCapture).toEqual([.25,-.5,.5])
  expect(pin.normalAtCapture).toEqual([0,expect.closeTo(-Math.SQRT1_2),expect.closeTo(-Math.SQRT1_2)])
})
