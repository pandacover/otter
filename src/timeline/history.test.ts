import { describe, expect, it } from 'vitest'
import type { Message, PendingRequest, Thread } from '../session'
import { groupMessages, groupSteps, merge, toolStatus, toolSummary } from './history'
import { describe as describeRequest, response } from './request'

const message = (seq: number, text = ''): Message => ({ id: String(seq), seq, threadId: 'a', role: 'assistant', text })
const request = (method: string, params: unknown, decisions = ['decline', 'accept']): PendingRequest =>
  ({ threadId: 'a', requestId: 'process:11', method, params, decisions })

describe('visible history', () => {
  it('preserves gaps and counts legacy file labels without reading deferred output', () => {
    const command: Message = {...message(1), role:'tool', toolLabel:'PowerShell', deferred:true}
    const edit = {...command,seq:2,itemType:'fileChange',toolLabel:'Edit a.ts +1 more'}
    const calls = [command,edit,{...edit,seq:4,toolLabel:'Change 3 files'},{...command,seq:5,toolLabel:'Search workspace files'}]
    const steps = groupSteps(calls)
    expect(steps.map(s=>toolSummary(s.calls!))).toEqual([
      'Ran 1 command and changed 2 files', 'Changed 3 files and made 1 tool call'
    ])
    expect(toolSummary([command,{...edit,status:'failed'}])).toBe('Ran 1 command and made 1 tool call')
  })
  it('keeps prior questions in the window through long folded tool sequences', () => {
    const tools = Array.from({length:400},(_,i):Message=>({
      ...message(i+2), role:'tool', runStatus:'completed', runId:'done'
    }))
    const items = merge('a',[],[{...message(1),role:'user',runId:'done',runStatus:'completed'}, ...tools], 'last')
    expect(items[0].seq).toBe(1)
    const rows = groupMessages(items,{status:'running',runId:'other'} as Thread,true)
    expect(rows).toHaveLength(2)
    expect(rows[1].work?.length).toBe(400)
  })
  it('keeps actions stable through a steer and folds routine notices only when the complete turn is known', () => {
    const thread = {runId:'r',status:'completed'} as Thread
    const messages: Message[] = ([
      {...message(1,'Ask'),role:'user'},
      {...message(2,'Ignored files and detected secrets are excluded. Some paths skipped.'),role:'system'},
      message(3,'Progress'),
      {...message(4,'Steer'),role:'user'},
      {...message(5,'No approval was granted.'),role:'system'},
      {...message(6,'Inspect'),role:'plan'},
      message(7,'Answer')
    ] as Message[]).map(m=>({...m,runId:'r'}))
    const partial = groupMessages(messages.slice(0,3),thread,true)
    expect(partial.some(row=>row.work || row.final)).toBe(false)
    const rows = groupMessages(messages,thread)
    expect(rows.map(row=>row.first.seq)).toEqual([1,2,4,5,7])
    expect(rows[1].work?.map(m=>m.seq)).toEqual([2,3,6])
    expect(rows.filter(row=>row.final).map(row=>row.first.seq)).toEqual([7])
  })
  it('reconciles whole items chronologically and excludes unrelated threads', () => {
    const batch = [message(3), { ...message(1), threadId: 'b' }, message(2, 'partial'), message(2, 'final')]
    expect(merge('a', [message(1, 'original'), message(2)], batch, 'last')).toEqual([
      message(1, 'original'), message(2, 'final'), message(3)
    ])
  })
  it('evicts the opposite end during both paging directions', () => {
    const history = Array.from({ length: 10000 }, (_, i) => message(i + 1))
    const recent = merge('a', [], history, 'last')
    expect(recent.length).toBeLessThanOrEqual(200)
    expect(recent.at(-1)?.seq).toBe(10000)
    const older = merge('a', recent, history.slice(9800, 9850), 'first')
    expect(older[0].seq).toBe(9801)
    expect(older.at(-1)?.seq).toBeLessThan(10000)
  })
  it('enforces a byte bound for large output', () => {
    const text = 'a'.repeat(1024 * 1024)
    const recent = merge('a', [], Array.from({ length: 20 }, (_, i) => message(i, text)), 'last')
    expect(recent).toHaveLength(8)
    expect(recent[0].seq).toBe(12)
    const targeted = merge('a', [], Array.from({ length: 20 }, (_, i) => message(i, text)), 6)
    expect(targeted.map(m => m.seq)).toContain(6)
    expect(targeted).toHaveLength(8)
  })
  it('does not equate completion with a passing check', () => {
    expect(toolStatus(message(1))).toBe('Status unavailable')
    expect(toolStatus({ ...message(1), status: 'completed' })).toBe('Completed')
    expect(toolStatus({ ...message(1), status: 'completed', exitCode: 1 })).toBe('Exit 1')
    expect(toolStatus({ ...message(1), exitCode: 0 })).toBe('Exit 0')
  })
})

describe('request scope', () => {
  it('shows the exact workspace operation before answering an MCP approval', () => {
    const approval = (tool_name: string, tool_params: unknown) => request('mcpServer/elicitation/request', {
      serverName: 'zero_workspace', mode: 'form', questions: [],
      _meta: { codex_approval_kind: 'mcp_tool_call', tool_name, tool_params }
    }, ['submit', 'decline'])
    const edit = { path: 'settings.txt', edits: [{ old: '30', new: '45' }] }
    expect(JSON.parse(describeRequest(approval('zero_edit', edit)).changes)).toEqual(edit)
    const shell = approval('zero_shell', { command: 'git status' })
    expect(describeRequest(shell).command).toBe('git status')
    expect(response(shell, 'submit', [])?.answers).toEqual({})
    expect(response(approval('zero_edit', {}), 'submit', [])).toBeUndefined()
    expect(response(approval('zero_shell', {}), 'submit', [])).toBeUndefined()
  })
  it('rechecks offered decisions at dispatch time and returns only the opaque request binding', () => {
    const req = request('item/commandExecution/requestApproval', { command: 'cargo check', reason: 'build' })
    expect(response(req, 'accept', [])).toEqual({ threadId: 'a', requestId: 'process:11', decision: 'accept' })
    req.decisions = ['decline']
    expect(response(req, 'accept', [])).toBeUndefined()
    expect(response(req, 'acceptForSession', [])).toBeUndefined()
  })
  it('won’t infer approval for unsupported methods, missing commands or missing permission scopes', () => {
    for (const method of ['unknown', 'item/commandExecution/requestApproval', 'item/permissions/requestApproval']) {
      expect(describeRequest(request(method, {})).decisions).toEqual(['decline'])
    }
    const req = request('item/permissions/requestApproval', { permissions: { network: { enabled: true } } })
    expect(describeRequest(req).scope).toContain('network')
    expect(describeRequest(req).decisions).toContain('accept')
  })
  it('requires answers for all questions and preserves opaque keys', () => {
    const req = request('item/tool/requestUserInput', { questions: [
      { id: '__proto__', question: 'Scope?' }, { id: 'second', question: 'Reason?' }
    ] }, ['submit', 'cancel'])
    expect(response(req, 'submit', ['one', ' '])).toBeUndefined()
    expect(response(req, 'submit', ['one', 'two'])?.answers).toEqual({ ['__proto__']: ['one'], second: ['two'] })
    expect(response(req, 'cancel', [])).not.toHaveProperty('answers')
  })
})
