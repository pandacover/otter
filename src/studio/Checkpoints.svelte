<script lang="ts">
  import { History, Plus, Trash2, GitBranch, GitMerge } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene } from './scene'

  let {threadId,scene,archived,pending,notify,refresh}:{
    threadId:string; scene:Scene|null; archived:boolean; pending:string
    notify:(message:string)=>void; refresh:()=>Promise<void>
  }=$props()
  type Version={id:string;name:string;file:string;scene:string;frame:number;created:number;bytes:number;parent?:string;automatic:boolean;mergeable?:boolean}
  type Property=number[]|number|string
  type Change={name:string;kind:string;base:Property;current:Property;incoming:Property;conflict:boolean}
  type Plan={token:string;base:string;skipped:number;changes:Change[]}
  let review=$state.raw<{entry:Version;plan:Plan}>()
  let choices=$state<string[]>([])
  const incoming=$derived(choices.filter(choice=>choice==='i').length)
  const unresolved=$derived(choices.filter(choice=>!choice).length)
  function show(value:Property):string{
    if(Array.isArray(value))return value.map(show).join(', ')
    return typeof value==='number'?String(+value.toPrecision(6)):value
  }
  let visible=$state(false), busy=$state(''), error=$state(''), name=$state('')
  let versions=$state.raw<Version[]>([])
  let confirm=$state<{action:'openVersion'|'deleteVersion';entry:Version}>()
  const base=$derived(scene?.parentVersion)
  const when=new Intl.DateTimeFormat(undefined,{dateStyle:'medium',timeStyle:'short'})
  function close(){
    if(busy)return
    visible=false
    confirm=undefined
    review=undefined
  }
  async function merge(entry:Version){
    if(!scene||busy)return
    const {session,ticket,file,scene:sceneName}=scene
    const data={threadId,session,ticket,file,scene:sceneName,version:entry.id}
    error=''
    busy=review?'mergeVersion':'mergePlan'
    try{
      if(review){
        await call('studio','mergeVersion',{...data,token:review.plan.token,choices:choices.join('')})
        review=undefined
        visible=false
        notify('Merged '+incoming+' changes. A recovery checkpoint was saved.')
        await refresh()
      }else{
        const plan=await call<Plan>('studio','mergePlan',data)
        choices=plan.changes.map(change=>change.conflict?'':'i')
        review={entry,plan}
      }
    }catch(e){error=reason(e);review=undefined}
    finally{busy='';confirm=undefined}
  }
  async function run(op:string, version?:string){
    if(busy)return
    visible=true
    error=''
    busy=op
    const identity=scene?{session:scene.session,ticket:scene.ticket,scene:scene.scene,file:scene.file}:{}
    try{
      if(op!=='versions'){
        await call('studio',op,{threadId,...identity,version,name:name.trim()})
        if(op==='openVersion'){
          visible=false
          notify('Opening a checkpoint in a fresh Blender session.')
          await refresh()
          return
        }
        if(op==='checkpoint')name=''
      }
      versions=await call<Version[]>('studio','versions',{threadId})
    }catch(e){error=reason(e)}
    finally{busy='';confirm=undefined}
  }
</script>

<button class="sw-icon" title="Scene checkpoints" aria-label="Scene checkpoints"
  disabled={!!pending||archived} onclick={()=>run('versions')}><History/></button>
{#if visible}
  <Modal title="Scene checkpoints" {close} width={545}>
    <div class="versions">
      {#if review}
        {const {entry,plan}=$derived(review)}
        <strong>Merge {entry.name} into this scene</strong>
        <p>Common base · {versions.find(v=>v.id===plan.base)?.name}</p>
        <p>Compare local transforms on unparented static objects and editable single-user materials by name.
          Geometry, animation, modifiers and object additions or deletions stay as they are.</p>
        {#if plan.skipped}<p>Skipped unsupported changes on {plan.skipped} objects.</p>{/if}
        <div class="list">
          {#each plan.changes as change,i}
            <div class="version">
              <strong>{change.name} · {change.kind}</strong>
              {#if change.conflict}<span>{choices[i]?'Resolved':'Conflict'}</span>{/if}
              <p>Base · {show(change.base)}</p>
              <div class="options">
                <label><input type="radio" name={'merge-'+i} value="c" disabled={!!busy} bind:group={choices[i]}/>
                  Keep · {show(change.current)}</label>
                <label><input type="radio" name={'merge-'+i} value="i" disabled={!!busy} bind:group={choices[i]}/>
                  Take · {show(change.incoming)}</label>
              </div>
            </div>
          {:else}<p>No incoming changes to supported properties.</p>{/each}
        </div>
        <p>{unresolved?unresolved+' unresolved.':'Studio saves a recovery checkpoint before applying changes.'}</p>
        <div class="line">
          <button class="sw-btn" disabled={!!busy} onclick={()=>review=undefined}>Back</button>
          <button class="sw-primary" disabled={!!busy||!!pending||!!unresolved||!incoming||!scene}
            onclick={()=>merge(entry)}><GitMerge/>{busy?'Merging…':'Merge selected ('+incoming+')'}</button>
        </div>
      {:else}
      {#if scene}
        <form onsubmit={event=>{event.preventDefault();if(name.trim())void run('checkpoint')}}>
          <input data-focus aria-label="Checkpoint name" placeholder="Name this version" bind:value={name} maxlength="100" disabled={!!busy}/>
          <button class="sw-primary" disabled={!name.trim()||!!pending||!!busy}><Plus/>Save checkpoint</button>
        </form>
      {/if}
      <p>Named copies stay on this device. Studio keeps four recent automatic copies and active branch bases. External assets remain linked.</p>
      {#if scene?.headless}
        <p>To merge edits, open a base checkpoint, make changes and save a named version. Reopen the base to work on another branch.</p>
      {/if}
      {#if scene&&!scene.headless}<p>Disconnect the Blender window to open a checkpoint.</p>{/if}
      {#if busy}<p role="status">{busy==='checkpoint'?'Saving scene…':busy==='openVersion'?'Opening branch…':'Updating checkpoints…'}</p>{/if}
      {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
      <div class="list">
        {#each versions as entry (entry.id)}
          <div class="version">
            <div class="line">
              <div class="z-fill">
                <strong>{entry.name}</strong>
                {#if entry.id===base}<span>Current base</span>{:else if entry.automatic}<span>Auto</span>{/if}
                <p>{when.format(entry.created)} · {entry.scene} · Frame {entry.frame} · {(entry.bytes/1048576).toFixed(1)} MB</p>
                {#if entry.parent}
                  <p>From {versions.find(v=>v.id===entry.parent)?.name??'an earlier version'}</p>
                {:else}<p>{entry.file}</p>{/if}
              </div>
              {#if base&&scene?.headless&&entry.mergeable&&entry.parent&&!entry.automatic&&entry.id!==base}
                <button class="sw-btn" disabled={!!busy||!!pending}
                  onclick={()=>merge(entry)}><GitMerge/>Merge</button>
              {/if}
              <button class="sw-btn" disabled={!!busy||!!pending||!!scene&&!scene.headless}
                onclick={()=>confirm={action:'openVersion',entry}}><GitBranch/>Branch</button>
              <button class="sw-icon" title="Delete checkpoint" aria-label={'Delete '+entry.name}
                disabled={!!busy||entry.id===base} onclick={()=>confirm={action:'deleteVersion',entry}}><Trash2/></button>
            </div>
            {#if confirm?.entry.id===entry.id}
              {const action=$derived(confirm.action)}
              <div class="confirm">
                <p>{action==='deleteVersion'?'Permanently delete this copy? Descendant branches may lose their common merge base.':scene?'Save an automatic copy of your current scene, end sharing and open this version in a new session?':'Open a working copy in headless Blender?'}</p>
                <button class="sw-btn" disabled={!!busy} onclick={()=>confirm=undefined}>Cancel</button>
                <button class="sw-primary" disabled={!!busy||!!pending} onclick={()=>run(action,entry.id)}>
                  {action==='deleteVersion'?'Delete copy':'Open branch'}
                </button>
              </div>
            {/if}
          </div>
        {:else}
          {#if !busy&&!error}
          <p>No saved versions in this task yet.</p>{/if}
        {/each}
      </div>
      {/if}
    </div>
  </Modal>
{/if}

<style>
  .versions{--sw-muted:var(--muted);display:grid;gap:12px;font-size:13px;color:var(--text)}
  .versions .sw-btn{background:var(--hover);border-color:var(--line)}
  .versions .sw-btn:enabled:hover{background:var(--hover);color:var(--accent)}
  .list{max-height:48vh;overflow:auto}
  .line,form{display:flex;gap:8px;align-items:center}
  form input{flex:1;min-width:0;border:1px solid var(--line);padding:7px 10px;border-radius:6px;background:var(--raised);color:inherit}
  .options{display:grid;grid-template-columns:1fr 1fr;gap:6px;margin-top:6px}
  .options label{padding:6px;background:var(--hover);border-radius:6px;cursor:pointer;overflow-wrap:anywhere;font-size:12px}
  .options input{accent-color:var(--accent);vertical-align:middle}
  p{font-size:12px;line-height:1.5;margin:0;overflow-wrap:anywhere}
  .version{border-top:1px solid var(--line);padding:12px 0}
  strong{overflow-wrap:anywhere}
  span{color:var(--accent);font-size:11px;margin-left:6px}
  .confirm{display:flex;gap:8px;flex-wrap:wrap;padding-top:10px}
  .confirm p{flex-basis:100%}
</style>
