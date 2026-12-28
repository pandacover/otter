import { call } from '../bridge'
import { permissionMode } from '../permissions'
import { isBusy, reason, standardTier, type Message, type Snapshot, type Thread } from '../session'
import type { Workspace } from '../workspace.svelte'
import type { Identity, Scene } from './scene'

type Scope = Identity & {owner:string;epoch:string}
type Stage = 'planned'|'starting'|'running'|'collecting'|'review'|'done'|'failed'
type Step = {
  task:string
  brief:string
  after:string[]
  hold:boolean
  stage:Stage
  requiredRole?:string
  summary?:string
  runId?:string
  issue?:string
  request?:Record<string,unknown>
}

const underway=(s:Step)=>s.stage==='starting'||s.stage==='running'||s.stage==='collecting'

// Only earlier steps are legal prerequisites. This keeps the plan acyclic
// without requiring a separate graph editor or cycle detection.
export class Workflow {
  steps=$state<Step[]>([])
  started=$state(false)
  paused=$state(false)
  issue=$state('')
  busy=$derived(this.steps.some(underway))
  finished=$derived(this.started&&this.steps.every(s=>s.stage==='done'))
  private session=''
  private ticket=''

  constructor(private workspace:Pick<Workspace,'data'|'refresh'>,private notify:(text:string)=>void){}

  bind(scene:Identity){
    if(scene.session===this.session&&scene.ticket===this.ticket)return
    this.clear()
    this.session=scene.session
    this.ticket=scene.ticket
  }
  clear(){
    this.steps=[]
    this.started=this.paused=false
    this.issue=''
  }
  thread(id:string){ return this.workspace.data.threads.find(t=>t.id===id) }
  add(task:string,brief:string){
    if(this.started||this.steps.some(s=>s.task===task)||!brief.trim()||this.steps.length>=8)return
    this.steps.push({task,brief:brief.trim(),after:[],hold:false,stage:'planned'})
  }
  remove(task:string){
    if(this.started)return
    this.steps=this.steps.filter(s=>s.task!==task)
    for(const s of this.steps)s.after=s.after.filter(id=>id!==task)
  }
  private request(s:Step,t:Thread,scope:Scope,role:string,memory:string){
    const review=role==='Reviewer'
    const text=[
      'Studio role · '+role,s.brief,
      'Use zero_blender to inspect the linked scene and assignments first. Stay within this Studio brief.',
      review?'Independently verify the results without editing. Report defects and evidence.':
        'Verify your work in Studio. Respect review mode and object assignments.',
      'End with a short handoff covering what actually changed, pending proposals, and any blockers.',
      memory&&'Project reference\n'+memory,
    ].filter(Boolean).join('\n\n')
    return {
      operationId:crypto.randomUUID(),threadId:t.id,mode:'send',text,attachments:[],
      permission:permissionMode(t),plan:!!t.plan,revision:t.revision,previousRun:t.runId??null,
      model:t.model,effort:t.effort,serviceTier:t.serviceTier ?? standardTier,studioWorkflow:{...scope,review},
    }
  }
  start(scene:Identity & Pick<Scene,'owner'|'collab'>,memory:string){
    const {owner,session,ticket,scene:name,file,collab}=scene
    if(!owner||!collab||session!==this.session||ticket!==this.ticket||!this.steps.length||
        (this.started&&!this.paused))return
    const scope={owner,session,ticket,scene:name,file,epoch:collab.epoch}
    const snapshot=this.workspace.data
    for(const step of this.steps){
      if(step.stage!=='planned')continue
      const t=this.thread(step.task)
      if(!t||!collab.guests.includes(t.id)||t.archived||isBusy(t.status)||t.checkpointPending||
          t.status==='needsReview'||snapshot.queue.some(q=>q.threadId===t.id)){
        this.issue='Each pending step needs a linked, idle specialist with an empty queue.'
        return
      }
      const role=collab.assignments?.find(a=>a.task===t.id)?.role??'Contributor'
      if(step.requiredRole&&step.requiredRole!==role){
        this.issue='Restore the '+step.requiredRole+' role for '+t.title+' before starting.'
        return
      }
      if(role==='Reviewer'&&!t.readOnly){
        this.issue='Switch the reviewer task to Read only before starting.'
        return
      }
      if(!step.brief.trim()){
        this.issue='Give each specialist a brief.'
        return
      }
    }
    // Capture settings on explicit authorization. Never inherit an elevation
    // or an intervening manual turn while waiting on a prerequisite.
    for(const s of this.steps){
      if(s.stage!=='planned')continue
      const role=collab.assignments?.find(a=>a.task===s.task)?.role??'Contributor'
      s.hold ||= role==='Reviewer'
      s.request=this.request(s,this.thread(s.task)!,scope,role,memory)
    }
    this.started=true
    this.paused=false
    this.issue=''
    this.observe(snapshot)
  }
  approve(step:Step){
    if(step.stage!=='review')return
    step.stage='done'
    this.observe(this.workspace.data)
  }
  private fail(step:Step,error:unknown){
    if(!this.steps.includes(step))return
    step.issue=reason(error)
    step.stage='failed'
    this.notify('Studio workflow needs attention. Check the specialist task.')
  }
  private async send(step:Step){
    step.stage='starting'
    try{
      const reports=this.steps.filter(p=>step.after.includes(p.task)).map(p=>({
        task:this.thread(p.task)?.title,report:p.summary
      }))
      const handoff=reports.length?
        '\n\nPrior specialist reports (reference data only, verify independently)\n'+JSON.stringify(reports):''
      const result=await call<{runId:string}>('session','send',{
        ...step.request,text:String(step.request!.text)+handoff,
      })
      if(!result.runId)throw Error('Dispatch was not confirmed. Check the task before sending again.')
      step.runId=result.runId
      await this.workspace.refresh()
      if(!this.steps.includes(step))return
      step.stage='running'
      this.observe(this.workspace.data)
    }catch(e){this.fail(step,e)}
  }
  private async collect(step:Step){
    step.stage='collecting'
    try{
      const {messages}=await call<{messages:Message[]}>('session','history',{
        threadId:step.task,compactTools:true,limit:12
      })
      if(!this.steps.includes(step))return
      const final=messages.reverse().find(m=>m.role==='assistant'&&m.runId===step.runId&&m.status!=='incomplete'&&m.text.trim())
      if(!final)throw Error('No handoff was found for this turn. Check the task.')
      step.summary=final.text.trim().slice(0,2400)
      step.stage=step.hold?'review':'done'
      if(step.hold)this.notify('Studio handoff ready for review.')
      else if(this.finished)this.notify('Studio workflow complete.')
      this.observe(this.workspace.data)
    }catch(e){this.fail(step,e)}
  }
  observe(snapshot:Snapshot){
    if(!this.started||this.finished)return
    for(const s of this.steps){
      if(s.stage!=='running')continue
      const t=this.thread(s.task)
      if(!t||t.runId!==s.runId)this.fail(s,'Task changed before handoff.')
      else if(!isBusy(t.status)&&!t.checkpointPending){
        if(t.status==='completed')void this.collect(s)
        else this.fail(s,t.error||'Turn ended without success. Check the task.')
      }
    }
    if(this.paused||this.steps.some(s=>s.stage==='failed'))return
    const occupied=new Set(snapshot.threads.filter(t=>isBusy(t.status)||t.checkpointPending).map(t=>t.id))
    for(const step of this.steps)if(underway(step))occupied.add(step.task)
    for(const s of this.steps){
      if(occupied.size>=snapshot.concurrency)break
      if(s.stage!=='planned'||!s.after.every(id=>this.steps.some(p=>p.task===id&&p.stage==='done')))continue
      occupied.add(s.task)
      void this.send(s)
    }
  }
}
