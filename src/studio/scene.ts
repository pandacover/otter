export type Mesh = {name:string;triangles:number;materials:number}
export type Material = {name:string;uid:number;editable:boolean;color:string;users:number}
export type Channel = 'location'|'rotation'|'scale'
export type Vector = [number,number,number]
export type Transform = Record<Channel,Vector>
export type Pose = Transform & {name:string;keys:Record<Channel,number[]>}
export type CurvePoint = {frame:number;value:Vector;interpolation:string}
export type Details = Pose & {curve?:CurvePoint[];curveSamples?:{frame:number;value:Vector}[];uid:number;stamp:string;bones:Pose[];nextOffset?:number}
export type Edit =
  | {kind:Channel;value:Vector;bone?:string}
  | {kind:'color';value:string}
  | {kind:'roughness'|'metallic';value:number}
  | {kind:'moveKey';channel:Channel;bone?:string;frame:number;to:number}
  | {kind:'interpolation';channel:Channel;bone?:string;frame:number;value:'LINEAR'|'CONSTANT'|'BEZIER'}
  | {kind:'keys';channel:Channel;bone?:string;points:{frame:number;value:Vector}[]}
  | {kind:'modifier';value:'bevel'|'solidify'|'mirror'|'subdivision'|'array'|'decimate'|'smooth'|'wireframe';amount?:number}
  | {kind:'key';value:Vector;channel:Channel;bone?:string;frame:number}
  | {kind:'unkey';channel:Channel;bone?:string;frame:number}
export type ShaderGraph = {
  source:'checker'|'gradient'|'noise';a:string;b:string;scale:number;split:number
  roughness:number;metallic:number;bump:number;linkColor:boolean;linkRoughness:boolean;linkNormal:boolean
}
export type CreationTool = 'modeling'|'rigging'|'layers'|'shader'|'capture'|'evaluation'
export type Item = Partial<Transform> & {
  shader?:{material:string;graph:ShaderGraph}[]|null
  name:string;uid:number;type:string;vertices:number;bones:number;modifiers:string[];materials:string[]
  stamp?:string;color?:string;plain?:boolean
}
export type Task = {id:string;title:string}
export type Assignment = {task:string;role:string;objects:number[]}
export type Trace = {
  id:string; actor:string; at:number; frame:number; name:string; detail:string
  kind:'vertex'|'edge'|'face'|'brush'|'bone'|'cursor'|'object'
  points:number[][]; before?:number[][]; radius?:number
  phase:'inspect'|'working'|'applied'|'failed'|'external'
}
export type Presence = {proposed?:boolean;detail?:string;actor:string;uid:number;name:string;op:string;angle?:string;at:number}
export type SurfaceAnchor = {
  name:string;part:number;triangle:number;face:Vector;weights:Vector;vertices:number
  // Older pins can have only a position, or only triangle coordinates.
  worldAtCapture?:Vector;normalAtCapture?:Vector
}
export type Pin = SurfaceAnchor & {
  id:string;author:string;marker?:number;scene:string;file:string;uid:number;frame:number;text:string
}
export type DesignStatus = 'candidate'|'approved'|'rejected'
export type Design = {
  id:string;label:string;status:DesignStatus;note:string;recordedBy:'agent'|'owner'
  file:string;scene:string;frame:number;created:number
}
export type DesignCatalog = {revision?:string;items:Design[]}
export type Notes = {
  revision:string;memory:string;pinRevision:string;pins:Pin[]
  designs?:Design[];designRevision?:string;designCounts?:Record<DesignStatus,number>;designsUnavailable?:boolean
}
export type Collab = {presence?:Presence[];assignments?:Assignment[];live:boolean;guests:string[];protected:number[];epoch:string;active?:{actor:string;name:string}}
export type Change = {id:string;actor:string;name:string;uid:number;edit:Edit;undone?:boolean}
export type Identity = {session:string; ticket:string; file:string; scene:string}
export type Playback = {start:number; end:number; fps:number}
export type Delta = Transform & {
  name:string;uid:number
  surface?:{color:string;metallic:number;roughness:number}
  geometry?:{before:Vector[];after:Vector[]}
}
export type DirectorView = {
  actor:string;angle:string;frame:number;name:string
  orbit?:number[];pan?:number[];zoom?:number;lens?:any
}
export type Scene = Identity & {
  directorView?:DirectorView
  source?:string;guest?:boolean;owner?:string;parentVersion?:string|null
  playback?:Playback|null
  collab?:Collab;history?:Change[];deltas?:Delta[]
  phase:'online'; revision:string; version:string; snapshot:string; headless:boolean; busy:boolean
  active:string; uid:number; selected:string[]; objects:Item[]; material:Material|null
  frame:number; start:number; end:number; mode:string
}
export type Result = Scene | {phase:'offline'} | {phase:'occupied';threadId:string}
  | {phase:'starting';session:string;console?:string} | {phase:'lost';session:string;error:string}
export type Reply = Result | {phase:'unchanged'} | {phase:'patch';base:string;revision:string;busy:boolean;collab:Collab;fields?:Partial<Scene>;rows?:[number,Item][]} | {saved:true;path:string} | {canceled:true}
export type Proposal = {
  threadId:string;description:string;actor?:string
  operation:Identity & ({op:'frame';frame:number}|{op:'select';uid:number;name:string}|
    {op:'create';tool:CreationTool;params:Record<string,unknown>;uid:number;name:string;stamp:string}|
    {op:'edit';name:string;uid:number;stamp:string;edit:Edit;label?:string;group?:string;epoch?:string}|
    {op:'color';uid:number;color:string;material:Material})
}
export function matches(op:Proposal['operation'], s:Scene|null){
  if(!s || op.ticket!==s.ticket || op.session!==s.session || op.scene!==s.scene || op.file!==s.file)return false
  switch(op.op){
    case 'create':
    case 'edit':return !!op.stamp && s.objects.some(o=>o.uid===op.uid&&o.name===op.name&&o.stamp===op.stamp)
    case 'select':return s.objects.some(o=>o.uid===op.uid&&o.name===op.name)
    case 'frame':return op.frame>=s.start&&op.frame<=s.end
    case 'color':return s.uid===op.uid && !!s.material?.editable &&
      s.material.uid===op.material.uid && s.material.color===op.material.color && s.material.users===op.material.users
  }
}
export function sceneContext(s:Scene|null, part:Mesh|undefined, object:Item|undefined, comparison:boolean){
  // Keep user-entered names quoted and keep the handoff small, even for big rigs.
  const name=(value:string)=>JSON.stringify(value.slice(0,140))
  const lines=[s?('Blender · '+name(s.file)+' · '+name(s.scene)+' · frame '+s.frame):'Studio viewport']
  if(comparison)lines.push('Left is the previous sync. Right is current.')
  if(object)lines.push('Active '+object.type.toLowerCase()+' '+name(object.name)+
    (object.bones?' · '+object.bones+' bones':'')+(object.vertices?' · '+object.vertices+' vertices':''))
  if(part)lines.push('Preview '+name(part.name)+' · '+part.triangles+' triangles · '+part.materials+' materials')
  if(s?.material&&s.uid===object?.uid)lines.push('Material '+name(s.material.name)+' · '+s.material.color+
    (s.material.users>1?' · '+s.material.users+' users':''))
  if(object?.modifiers.length)lines.push('Modifiers '+object.modifiers.slice(0,5).map(name).join(', '))
  if(s&&s.selected.length>1)lines.push('Selected '+s.selected.length+' objects')
  return lines.join('\n')
}
