// Read-only, aggregate-only local diagnostics. No prompt, path, command or
// output text is printed. Run with Node 24 on the Windows account running Zero.
import { DatabaseSync } from 'node:sqlite'
import { createReadStream, existsSync, readdirSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { homedir } from 'node:os'
import { join } from 'node:path'

import { recordTool } from './tool-metrics.mjs'

const local = join(process.env.LOCALAPPDATA,'com.pandacover.zero','codex')
const home = process.env.CODEX_HOME || (existsSync(local) ? local : join(homedir(), '.codex'))
const tools = {}
const completed = new Set()
const state = readdirSync(home).filter(f=>/^state_\d+\.sqlite$/.test(f))
  .sort((a,b)=>b.localeCompare(a,'en',{numeric:true}))[0]
if (!state) throw Error('No Codex state database found')
const db = new DatabaseSync(join(home,state),{readOnly:true})
const zero = new DatabaseSync(join(process.env.LOCALAPPDATA,'com.pandacover.zero','session.sqlite'),{readOnly:true})
const turns = zero.prepare('SELECT r.id,r.started,r.turn,r.status,t.native_id FROM runs r JOIN threads t ON r.thread=t.id ORDER BY r.started').all()
const linked = new Set(turns.map(t=>t.native_id).filter(Boolean))
const threads = new Map(db.prepare('SELECT id,rollout_path FROM threads WHERE originator=?').all('zero').map(t=>[t.id,t]))
for (const id of linked) {
  if (!threads.has(id)) threads.set(id,db.prepare('SELECT id,rollout_path FROM threads WHERE id=?').get(id))
}
const payload = zero.prepare("SELECT sum(length(cast(text AS blob))) AS bytes, sum(CASE WHEN role='tool' AND (json_type(extra,'$.command')='text' OR json_type(extra,'$.toolLabel')='text') AND json_extract(extra,'$.status') IN ('completed','failed') AND length(cast(text AS blob))>2048 THEN length(cast(text AS blob)) ELSE 0 END) AS deferred FROM messages WHERE json_extract(extra,'$.runId')=?")
const results = []
let missing = 0
for (const [id,thread] of threads) {
  if (!thread || !existsSync(thread.rollout_path)) { missing++; continue }
  const rows = new Map()
  const lines = createInterface({input:createReadStream(thread.rollout_path),crlfDelay:Infinity})
  for await (const line of lines) {
    let event
    try { event=JSON.parse(line) } catch { continue } // The active rollout can end mid-record.
    const p = event.payload
    if (p?.type === 'item_completed' && p.item?.id && !completed.has(p.item.id)) {
      completed.add(p.item.id)
      recordTool(tools, p.item)
    }
    if (!p?.turn_id) continue
    if (p.type==='task_started') {
      const run = turns.find(t=>t.native_id===id && t.turn===p.turn_id)
      const start = Date.parse(event.timestamp)
      rows.set(p.turn_id,{
        session:id.slice(0,12), started:event.timestamp, status:run?.status??'unlinked',
        setupMs:run ? start-run.started : null, firstAssistantMs:null,
        requests:0, input:null, cached:null, uncached:null, output:null, reasoning:null,
        commands:0, failures:0, repeatedCommands:0, commandBytes:0, repeatedLineBytes:0,
        readCommands:0, readCommandBytes:0, writeCommands:0, patches:0, fileEdits:0, images:0,
        ...(run?payload.get(run.id):{}), seen:new Set(), outputs:new Set()
      })
    }
    const row = rows.get(p.turn_id)
    if (!row) continue
    if (event.type==='token_usage_record' && p.turn_token_usage) {
      // Turn counters are cumulative. Never sum their intermediate snapshots.
      const total = p.turn_token_usage
      row.requests++
      row.input = total.input_tokens
      row.cached = total.cached_input_tokens
      row.uncached = row.input-row.cached
      row.output = total.output_tokens
      row.reasoning = total.reasoning_output_tokens
    }
    if (p.type!=='item_completed') continue
    const item = p.item
    if (item.type==='AgentMessage' && row.firstAssistantMs===null)
      row.firstAssistantMs = p.completed_at_ms-Date.parse(row.started)
    if (item.type==='FileChange') {
      row.patches++
      row.fileEdits+=Object.keys(item.changes??{}).length
    }
    if (item.type==='ImageView') row.images++
    if (item.type!=='CommandExecution') continue
    const command = item.command.at(-1)??''
    const out = item.aggregated_output??''
    row.commands++
    if (item.exit_code!=null && item.exit_code!==0) row.failures++
    if (row.seen.has(command)) row.repeatedCommands++
    row.seen.add(command)
    row.commandBytes+=Buffer.byteLength(out)
    // A single shell call may contain reads, writes and checks. These labels
    // describe command text, not filesystem operations or model token counts.
    if (/\b(?:Get-Content|Select-String|rg|readFileSync|readFile|read_text)\b/i.test(command)) {
      row.readCommands++
      row.readCommandBytes+=Buffer.byteLength(out)
    }
    if (/\b(?:Set-Content|Add-Content|Out-File|writeFileSync|writeFile|write_text|Copy-Item)\b/i.test(command)) row.writeCommands++
    const unique = new Set(out.split(/\r?\n/).filter(l=>l.trim().length>=40))
    for (const l of unique) {
      if (row.outputs.has(l)) row.repeatedLineBytes+=Buffer.byteLength(l)
      row.outputs.add(l)
    }
  }
  for (const {seen,outputs,...row} of rows.values()) results.push(row)
}
for (const row of Object.values(tools)) {
  row.failurePercent = Number((row.failures * 100 / row.calls).toFixed(2))
}
db.close()
zero.close()
console.log(JSON.stringify({tools,sessions:threads.size,missingRollouts:missing,localRuns:turns.length,
  runs:results.sort((a,b)=>a.started.localeCompare(b.started))},null,2))
