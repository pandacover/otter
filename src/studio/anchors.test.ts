import { expect, it } from 'vitest'
// @ts-expect-error Three is a JS-only dependency of the lazy renderer.
import { BufferGeometry, Float32BufferAttribute, Mesh, Raycaster, Vector3 } from 'three'
import { anchorPoint, surfaceAnchor } from './anchors.mjs'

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
  expect(anchorPoint(group,pin,point)).toBe(true)
  expect(point.toArray()).toEqual([3.25,.5,2])
  geometry.setIndex([2,1,0])
  expect(anchorPoint(group,pin,point)).toBe(false)
})
