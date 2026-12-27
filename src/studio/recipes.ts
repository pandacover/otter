import type { Collab, Scene } from './scene'
import type { Workflow } from './workflow.svelte'

type Spec={role:string;brief:string;after:number[];hold:boolean}
export type Recipe={name:string;steps:Spec[]}
export type Library={revision:string;items:Recipe[]}

export const presets:Recipe[]=[
  {name:'Match a silhouette',steps:[
    {role:'Modeler',brief:'Compare {object} against {goal} at frame {frame} using evaluation with goal match. Report the three view scores. Propose a correction only if it improves the fit.',after:[],hold:true},
    {role:'Reviewer',brief:'Recheck the fit of {object} against {goal} from three angles. Distinguish applied changes from proposals and report any regressions.',after:[0],hold:true},
  ]},
  {name:'Retarget and check motion',steps:[
    {role:'Rigger',brief:'Study capture on {object}. Check the extracted clip, bone mapping, constraints and missing channels for {goal}. Report blockers before retargeting.',after:[],hold:true},
    {role:'Animator',brief:'Use the reviewed mapping for {object} to propose a retarget starting on frame {frame}. Preserve existing motion. Goal — {goal}.',after:[0],hold:true},
    {role:'Reviewer',brief:'Check the resulting animation for foot drift and clipping. Report frames and affected bones. Flag any unapplied proposals.',after:[1],hold:true},
  ]},
  {name:'Prepare for Godot',steps:[
    {role:'Modeler',brief:'Audit {scene} for transforms, scale, normals and export geometry risks. Focus on {goal}. Report issues without editing.',after:[],hold:false},
    {role:'Animator',brief:'Check action ranges, root motion, contacts and rig compatibility for {goal} in {scene}. Report issues without editing.',after:[],hold:false},
    {role:'Reviewer',brief:'Verify both reports against {scene}. List blockers and the checks the owner should run in the Godot panel. Identify anything still untested.',after:[0,1],hold:true},
  ]},
]

export const roleOf=(access:Collab,id:string)=>access.assignments?.find(a=>a.task===id)?.role??'Contributor'

export function recipe(name:string,steps:Workflow['steps'],access:Collab):Recipe{
  return {name:name.trim(),steps:steps.map(step=>{
    const role=roleOf(access,step.task)
    return {role,brief:step.brief.trim(),hold:role==='Reviewer'||step.hold,
      after:step.after.map(task=>steps.findIndex(s=>s.task===task))}
  })}
}

// Single pass so text supplied by a user or Blender cannot inject more placeholders.
export function bindRecipe(item:Recipe,ids:string[],access:Collab,scene:Pick<Scene,'active'|'scene'|'file'|'frame'>,goal:string){
  const vars:Record<string,string>={object:scene.active,frame:String(scene.frame),scene:scene.scene,file:scene.file,goal:goal.trim()}
  const used=new Set<string>()
  return item.steps.map(({role,brief,hold,after},i)=>{
    const task=ids[i]
    if(!access.guests.includes(task)||used.has(task)||roleOf(access,task)!==role)
      throw Error('Link a separate '+role+' task for step '+(i+1)+'.')
    used.add(task)
    const text=brief.replace(/\{(object|frame|scene|file|goal)\}/g,(_,key)=>{
      if(!vars[key])throw Error('Choose a value for {' + key + '} first.')
      return vars[key]
    })
    if(text.length>4000)throw Error('Shorten the brief for step '+(i+1)+'.')
    return {task,brief:text,hold,after:after.map(n=>ids[n]),stage:'planned' as const,requiredRole:role}
  })
}
