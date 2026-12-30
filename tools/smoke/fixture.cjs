// Stdio-only Codex protocol fixture. No commands, files from the workspace, or
// network requests are executed. The log records method names and IDs only.
const assert = require('node:assert/strict')
const { appendFileSync } = require('node:fs')
const { join } = require('node:path')
const { createInterface } = require('node:readline')
const { randomUUID } = require('node:crypto')

assert.deepEqual(process.argv.slice(2,4), ['--listen', 'stdio://'])
// The desktop host isolates the SQLite and log directories with -c pairs.
const config = process.argv.slice(4)
assert(config.length === 0 || config.length === 4)
for (let i=0; i<config.length; i+=2) {
  assert.equal(config[i], '-c')
  assert.match(config[i+1], /^(sqlite_home|log_dir)=/)
}
assert.equal(process.cwd(), process.env.ZERO_SMOKE_DIR)
const log = entry => appendFileSync(join(process.cwd(), 'fixture.log'), JSON.stringify(entry) + '\n')
const send = frame => process.stdout.write(JSON.stringify(frame) + '\n')
const reply = (id, result = {}) => send({ id, result })
const event = (method, params) => send({ method, params })
const model = {
  id: 'zero-local', model: 'zero-local', displayName: 'Local fixture', isDefault: true,
  defaultReasoningEffort: 'medium', supportedReasoningEfforts: [{ reasoningEffort: 'medium', description: 'Offline' }]
}
const threadId = 'smoke-native-thread'
let turnId, cwd, itemId, requestId, readOnly
const turns = []
let studio
function invokeStudio(args) {
  const callId = randomUUID()
  studio = { id:callId, op:args.op }
  send({ method:'item/tool/call', id:callId, params:{threadId,turnId,callId,tool:'zero_blender',arguments:args} })
}
const item = (method, props) => event(method, { threadId, turnId, ...props })
const turn = status => ({ threadId, turn: { id: turnId, items: [], status, error: null } })
const agent = text => ({ id: itemId, type: 'agentMessage', text })
function conclude(text) {
  item('item/completed', { item: agent(text) })
  event('turn/completed', turn('completed'))
}

createInterface({ input: process.stdin }).on('line', line => {
  const { id, method, params, result } = JSON.parse(line)
  log({ method: method || 'decision', id, threadId: params?.threadId, decision: result?.decision })
  if (studio && id === studio.id && !method) {
    const output = result?.contentItems?.[0]?.text
    if (!result?.success) return conclude('Studio failed ' + output)
    const state = JSON.parse(output)
    if (studio.op === 'inspect') {
      const cube = state.objects.find(o=>o.name==='Cube')
      assert(cube && state.live)
      return invokeStudio({op:'edit',name:cube.name,edit:{kind:'location',value:[0.12,0,0]}})
    }
    if (studio.op === 'edit') {
      assert(state.applied && result.contentItems.length >= 3)
      return invokeStudio({op:'checkpoint',params:{action:'save',name:'First position'}})
    }
    studio = {op:'comment',id:null}
    return item('item/agentMessage/delta', {itemId,delta:'Ready for feedback on the cube.'})
  }
  if (requestId && id === requestId && !method) {
    assert.equal(result.decision, readOnly ? 'decline' : 'accept')
    event('serverRequest/resolved', { threadId, requestId })
    requestId = undefined
    if (readOnly) return conclude('The command was declined.')
    item('item/agentMessage/delta', { itemId, delta: ' Approval accepted.' })
    return conclude('Streaming the preview. Approval accepted.')
  }
  switch (method) {
    case 'initialize': return reply(id, { userAgent: 'zero/0.179.0 (Windows)', platformFamily: 'windows', platformOs: 'windows' })
    case 'initialized': return
    case 'account/read': return reply(id, { account: { type: 'chatgpt', email: 'fixture@example.invalid', planType: 'plus' }, requiresOpenaiAuth: true })
    case 'model/list': return reply(id, { data: [model], nextCursor: null })
    case 'configRequirements/read': return reply(id, { requirements: null })
    case 'collaborationMode/list': return reply(id, { data: [{mode:'plan'}, {mode:'default'}] })
    case 'account/rateLimits/read': return reply(id, { rateLimits: { primary: null, secondary: null } })
    case 'thread/turns/list':
      return reply(id,{data:turns.map(id=>({id, status:'completed', items:[]})),nextCursor:null})
    case 'thread/fork':
      assert.equal(params.lastTurnId, turns[1])
      return reply(id, {thread:{id:randomUUID(),cwd,turns:[]}, model:model.model,cwd,
        sandbox:{type:'workspaceWrite'},approvalPolicy:'on-request',approvalsReviewer:'user'})
    case 'thread/start':
    case 'thread/resume':
      if (method === 'thread/resume') assert.equal(params.threadId, threadId)
      cwd = params.cwd
      readOnly = params.sandbox === 'read-only'
      return reply(id, {
        thread: { id: threadId, cwd, turns: [] }, model: model.model, cwd,
        sandbox: { type: ({'read-only':'readOnly','workspace-write':'workspaceWrite','danger-full-access':'dangerFullAccess'})[params.sandbox] ?? 'workspaceWrite' },
        approvalPolicy: params.approvalPolicy || 'on-request', approvalsReviewer: params.approvalsReviewer || 'user'
      })
    case 'turn/start': {
      assert.equal(params.threadId, threadId)
      const text = params.input.map(x => x.text).join(' ')
      turnId = randomUUID()
      turns.unshift(turnId)
      if (params.input[0].text==='Review fixtures') {
        assert.equal(params.collaborationMode?.mode,'plan')
        assert.equal(params.input[1]?.type,'text')
        assert.match(params.input[1].text,/^Attached video \(local file\): .*\\attachments\\[^\\]+\\clip\.webm$/)
      }
      if (text==='Hold until stopped') assert.equal(params.collaborationMode?.mode,'default')
      itemId = randomUUID()
      reply(id, turn('inProgress'))
      event('turn/started', turn('inProgress'))
      if (params.input[0].text === 'Review fixtures') {
        event('thread/started', { thread: { id:'smoke-child', parentThreadId:threadId, agentNickname:'Scout' } })
        item('item/completed', { item: { id:randomUUID(), type:'agentMessage', text:'Inspecting the local fixtures.' } })
        for (const command of ['git status', 'git diff']) {
          // Synthetic records only. The fixture never invokes these commands.
          item('item/completed', { item: {
            id:randomUUID(), type:'commandExecution', command, status:'completed',
            exitCode:0, aggregatedOutput:'fixture output'
          } })
        }
      }
      item('item/started', { item: agent('') })
      if (text === 'Open the Studio fixture') return invokeStudio({op:'inspect'})
      if (text.includes('Hold until stopped')) {
        return item('item/agentMessage/delta', { itemId, delta: 'Ready for interruption.' })
      }
      if (text.includes('Disconnect mid-turn')) {
        item('item/agentMessage/delta', { itemId, delta: 'An unconfirmed operation.' })
        setTimeout(() => process.exit(21), 350)
        return
      }
      if (text.includes('Resume work')) return conclude('History resumed safely.')
      assert(text.includes('Review fixtures'))
      item('item/agentMessage/delta', { itemId, delta: 'Streaming ' })
      item('item/agentMessage/delta', { itemId, delta: 'the preview.' })
      requestId = randomUUID()
      return send({
        method: 'item/commandExecution/requestApproval', id: requestId,
        params: {
          threadId, turnId, itemId: randomUUID(), cwd, command: 'echo fixture',
          availableDecisions: ['accept','decline','cancel'], reason: 'Exercise a local approval.'
        }
      })
    }
    case 'turn/interrupt':
      assert.equal(params.turnId, turnId)
      reply(id)
      return event('turn/completed', turn('interrupted'))
    case 'turn/steer':
      assert.equal(params.expectedTurnId, turnId)
      if (studio?.op === 'comment') {
        assert(params.input.some(x=>x.text?.includes('Keep this angle')))
      assert(params.input.some(x=>x.text?.includes('worldAtCapture') && x.text.includes('normalAtCapture')))
        reply(id, {turnId})
        studio=undefined
        return conclude('Received the direction for this view.')
      }
      return reply(id, { turnId })
    default:
      if (id !== undefined) send({ id, error: { code: -32601, message: 'Fixture method not supported.' } })
  }
})
