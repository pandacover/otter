import { expect, it } from 'vitest'
// @ts-expect-error Three is a JS-only dependency of the lazy renderer.
import { PerspectiveCamera, Scene, Vector3 } from 'three'
import { activity } from './activity.mjs'

it('plays a batch once, keeps unrelated brush samples separate, and clears stale cursors',()=>{
  const scene=new Scene(), camera=new PerspectiveCamera(), point=new Vector3()
  const layer=activity(scene)
  const first={actor:'sculptor',name:'Head',at:1000,phase:'applied',kind:'brush',
    color:'#7ce8bc',id:'one',points:[[1,2,3],[2,2,3]]}
  const second={...first,id:'two',kind:'vertex',before:[[9,2,3]],points:[[10,2,3]]}
  const draw=(at:number,reduce=false)=>layer.draw(camera,at,true,true,reduce,()=>true)
  layer.update([first,second])
  expect(draw(1000)).toBe(true)
  expect(layer.position(first.actor,point)).toBe(true)
  expect(point.toArray()).toEqual([1,3,-2])
  layer.update([first,second])
  draw(1170)
  layer.position(first.actor,point)
  expect(point.x).toBeGreaterThan(1)
  expect(point.x).toBeLessThan(2)
  draw(1330)
  expect(draw(1370)).toBe(true)
  layer.position(first.actor,point)
  expect(point.x).toBeGreaterThan(2)
  expect(point.x).toBeLessThan(9)
  // The pointer can cross empty space. Recorded lines cannot.
  const lines=scene.children[0].children[0].geometry
  for(let i=0;i<lines.drawRange.count;i+=2){
    expect(Math.abs(lines.attributes.position.getX(i)-lines.attributes.position.getX(i+1))).toBeLessThanOrEqual(1)
  }
  expect(draw(1371,true)).toBe(false)
  layer.position(first.actor,point)
  expect(point.toArray()).toEqual([10,3,-2])
  draw(32000)
  expect(layer.position(first.actor,point)).toBe(false)
  expect(lines.drawRange.count).toBeGreaterThan(0)
  layer.update([])
  expect(draw(32001)).toBe(false)
  expect(scene.children[0].visible).toBe(false)
  layer.dispose()
  expect(scene.children).toHaveLength(0)
})
