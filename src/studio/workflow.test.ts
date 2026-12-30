import { expect, it, vi } from 'vitest'
import { call } from '../bridge'
import { bindRecipe, recipe } from './recipes'
import { initial, type Thread } from '../session'
import { Workflow } from './workflow.svelte'

vi.mock('../bridge',()=>({call:vi.fn()}))

it('rebinds parallel prerequisites without reusing grants or silently changing reviewers',()=>{
  const {workflow,scene}=plan()
  workflow.steps[0].brief='Study {object} for {goal}'
  workflow.steps[0].request={permission:'full'}
  const saved=recipe('Check',workflow.steps,scene.collab)
  expect(JSON.stringify(saved)).not.toContain('permission')
  workflow.steps=bindRecipe(saved,['paint','model','review'],scene.collab,{...scene,active:'{goal}',frame:3},'fit')
  expect(workflow.steps[0].brief).toBe('Study {goal} for fit')
  expect(workflow.steps[2]).toMatchObject({after:['paint','model'],hold:true})
  scene.collab.assignments=[]
  workflow.start(scene,'')
  expect(call).not.toHaveBeenCalled()
  expect(workflow.issue).toContain('Reviewer')
})

function plan(){
  const threads=['model','paint','review'].map(id=>({
    id,title:id,projectId:'p',readOnly:id==='review',status:'idle',revision:3
  } as Thread))
  const data={...initial,threads}
  const scene={session:'s',ticket:'scene-1',file:'test.blend',scene:'Main',owner:'owner',collab:{
    epoch:'approved',live:false,protected:[],guests:threads.map(t=>t.id),
    assignments:[{task:'review',role:'Reviewer',objects:[]}]
  }}
  const workflow=new Workflow({data,refresh:async()=>{}},vi.fn())
  workflow.bind(scene)
  for(const t of threads)workflow.add(t.id,'Work on '+t.title)
  workflow.steps[2].after=['model','paint']
  vi.mocked(call).mockReset().mockImplementation(async(_,action,payload)=>{
    const id=String(payload?.threadId)
    if(action==='send'){
      Object.assign(threads.find(t=>t.id===id)!,{status:'running',runId:id+'-run'})
      return {runId:id+'-run'}
    }
    return {messages:[
      {role:'assistant',runId:id+'-run',text:id+' updated'},
      {role:'assistant',runId:'unrelated',text:'wrong turn'},
    ]}
  })
  return {workflow,scene,data,threads}
}

it('dispatches each step once and gates a read-only review on matching, approved reports',async()=>{
  const {workflow,scene,data,threads}=plan()
  threads.push({id:'other',status:'waiting'} as Thread)
  workflow.steps[0].hold=true
  workflow.start(scene,'Warm palette')
  workflow.start(scene,'Warm palette')
  workflow.observe(data)
  await vi.waitFor(()=>expect(workflow.steps[1].stage).toBe('running'))
  expect(call).toHaveBeenCalledTimes(2)
  threads[0].status=threads[1].status='completed'
  workflow.observe(data)
  workflow.observe(data)
  await vi.waitFor(()=>expect(workflow.steps[0].stage).toBe('review'))
  expect(call).toHaveBeenCalledTimes(4)
  workflow.paused=true
  workflow.approve(workflow.steps[0])
  expect(workflow.steps[2].stage).toBe('planned')
  workflow.start(scene,'Warm palette')
  expect(call).toHaveBeenLastCalledWith('session','send',expect.objectContaining({
    threadId:'review',permission:'readOnly',studioWorkflow:expect.objectContaining({epoch:'approved',review:true}),
    text:expect.stringMatching(/Warm palette[\s\S]+model updated.+paint updated/),
  }))
  expect(vi.mocked(call).mock.lastCall?.[2]?.text).not.toContain('wrong turn')
})

it('does not release dependencies when a different turn completed or the owner changed scenes',async()=>{
  const {workflow,scene,data,threads}=plan()
  workflow.start(scene,'')
  await vi.waitFor(()=>expect(workflow.steps[0].stage).toBe('running'))
  Object.assign(threads[0],{runId:'manual',status:'completed'})
  workflow.observe(data)
  expect(workflow.steps[0].stage).toBe('failed')
  workflow.bind({...scene,ticket:'another'})
  threads[1].status='completed'
  workflow.observe(data)
  expect(workflow.steps).toHaveLength(0)
  expect(call).toHaveBeenCalledTimes(2)
})
