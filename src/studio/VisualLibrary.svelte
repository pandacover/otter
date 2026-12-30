<script lang="ts">
  import { Images, Camera, ImagePlus, RotateCcw } from 'lucide-svelte'
  import Modal from '../Modal.svelte'
  import { call } from '../bridge'
  import { reason } from '../session'
  import type { Scene } from './scene'

  type Row={id:string;label?:string;name?:string;status?:string;note?:string;recordedBy?:string;frame:number;png?:string}
  let {scene,threadId,capture,frame,refresh,notify}:{
    scene:Scene;threadId:string;capture:()=>string;frame:number;refresh:()=>Promise<void>;notify:(s:string)=>void
  }=$props()
  let open=$state(false), versions=$state(false), busy=$state(false), error=$state('')
  let items=$state.raw<Row[]>([]), selected=$state.raw<Row>(), title=$state(''), note=$state('')
  let upload=$state<HTMLInputElement>()!
  const context=$derived({session:scene.session,ticket:scene.ticket,file:scene.file,scene:scene.scene,threadId})
  const statuses=['candidate','approved','rejected']
  async function run(fn:()=>Promise<void>){
    if(busy)return
    error='';busy=true
    try{await fn()}catch(e){error=reason(e)}finally{busy=false}
  }
  async function pick(row:Row){
    selected=versions
      ?await call<Row>('studio','visualVersion',{...context,params:{action:'show',version:row.id}})
      :await call<Row>('studio','design',{...context,id:row.id})
    note=selected.note??''
    title=selected.label??''
  }
  async function list(showVersions:boolean,id?:string){
    versions=showVersions
    selected=undefined
    items=[]
    items=versions?await call<Row[]>('studio','versions',context)
      :(await call<{items:Row[]}>('studio','designs',context)).items
    const row=items.find(r=>r.id===id)??items[0]
    if(row)await pick(row)
  }
  function draft(png:string,label:string){
    selected={id:'',frame,png};title=label;note=''
  }
  async function image(file?:File){
    if(!file)return
    const bitmap=await createImageBitmap(file)
    try{
      const canvas=document.createElement('canvas')
      const scale=Math.min(1,2048/Math.max(bitmap.width,bitmap.height))
      canvas.width=Math.max(1,Math.round(bitmap.width*scale))
      canvas.height=Math.max(1,Math.round(bitmap.height*scale))
      canvas.getContext('2d')!.drawImage(bitmap,0,0,canvas.width,canvas.height)
      draft(canvas.toDataURL('image/png').split(',')[1],file.name)
    }finally{bitmap.close();upload.value=''}
  }
  async function decide(status:string){
    if(!selected)return
    const {id,png,frame}=selected
    const saved=await call<Row>('studio',id?'setDesign':'saveDesign',{...context,id,label:title,status,note,png,frame})
    await list(false,id||saved.id)
  }
  async function restore(id:string){
    await call('studio','visualVersion',{...context,params:{action:'restore',version:id},epoch:scene.collab?.epoch})
    open=false
    await refresh()
    notify('Restored editable scene')
  }
</script>

<button class="sw-icon" title="Designs and visual checkpoints" onclick={()=>{open=true;run(()=>list(false))}}><Images/></button>
{#if open}
  <Modal title="Visual library" width={760} close={()=>{if(!busy)open=false}}>
    <div class="library">
      <div class="controls">
        <button class="z-btn" aria-pressed={!versions} disabled={busy} onclick={()=>run(()=>list(false))}>Designs</button>
        <button class="z-btn" aria-pressed={versions} disabled={busy} onclick={()=>run(()=>list(true))}>Checkpoints</button>
        <span class="z-fill"></span>
        {#if !versions}
          <input hidden type="file" accept="image/*" bind:this={upload} onchange={()=>run(()=>image(upload.files?.[0]))}/>
          <button class="z-btn" disabled={busy} onclick={()=>upload.click()}><ImagePlus size={15}/>Import</button>
          <button class="z-btn" disabled={busy} onclick={()=>run(async()=>draft(capture().split(',')[1],scene.active||scene.scene))}><Camera size={15}/>Capture</button>
        {/if}
      </div>
      <div class="panes">
        <div class="list">
          {#each items as row (row.id)}
            <button disabled={busy} aria-pressed={row.id===selected?.id} onclick={()=>run(()=>pick(row))}>
              <strong class="z-clip">{row.label??row.name}</strong>
              <small>{row.status??'Checkpoint'} · frame {row.frame}</small>
            </button>
          {:else}
            <p>{versions?'Save a checkpoint in Studio to see it here.':'Capture a design or import a reference image.'}</p>
          {/each}
        </div>
        <div class="detail">
          {#if selected}
            {#if selected.png}<img src={'data:image/png;base64,'+selected.png} alt={title||selected.name||'Design preview'}/>
            {:else}<p>This checkpoint has no saved preview.</p>{/if}
            {#if versions}
              {const id=$derived(selected.id)}
              <strong>{selected.name}</strong>
              {#if scene.headless&&scene.collab?.live}
                <button class="z-btn" disabled={busy} onclick={()=>run(()=>restore(id))}><RotateCcw size={15}/>Restore scene</button>
                <small>Replaces current geometry, materials, rig and animation. Save recent changes before restoring.</small>
              {:else}<small>Use Branch in Scene checkpoints or enable Live edits in a background scene for instant restore.</small>{/if}
            {:else}
              {#if selected.id}<strong>{selected.label} · {selected.recordedBy}</strong>
              {:else}<input aria-label="Design label" maxlength="160" bind:value={title}/>{/if}
              <textarea rows="3" aria-label="Design decision" placeholder="What should we keep or change?" bind:value={note}></textarea>
              <div class="controls">
                {#each statuses as status}
                  <button class="z-btn" disabled={busy||!title.trim()} aria-pressed={selected.status===status} onclick={()=>run(()=>decide(status))}>{status}</button>
                {/each}
              </div>
            {/if}
          {:else if !busy}<p>{versions?'Select a checkpoint to preview its saved scene.':'Linked agents can retrieve these decisions and images in future sessions.'}</p>{/if}
        </div>
      </div>
      {#if busy}<span role="status">Updating library…</span>{/if}
      {#if error}<p class="z-danger" role="alert">{error}</p>{/if}
    </div>
  </Modal>
{/if}

<style>
  .library,.detail,.list{display:grid;gap:10px;align-content:start;min-width:0}
  .panes{display:grid;gap:14px;grid-template-columns:minmax(115px,30%) minmax(0,1fr);max-height:63vh;overflow:auto}
  .controls{display:flex;gap:6px;flex-wrap:wrap;align-items:center}
  .list{gap:3px;max-height:58vh;overflow:auto}
  .list button{display:grid;text-align:left;gap:4px;padding:9px;border-radius:7px;min-width:0}
  .list button:hover,.library [aria-pressed=true]{background:var(--hover);color:var(--accent)}
  small,p{font-size:12px;color:var(--muted);line-height:1.45}
  img{width:100%;max-height:34vh;object-fit:contain;border-radius:8px;background:var(--hover)}
  textarea,input:not([hidden]){font:inherit;color:inherit;background:var(--hover);border:1px solid var(--line);padding:9px;border-radius:6px;resize:vertical}
  .detail .controls button{text-transform:capitalize}
</style>
