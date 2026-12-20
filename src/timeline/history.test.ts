import { describe, expect, it } from 'vitest'
import type { Message, PendingRequest } from '../session'
import { merge, toolStatus } from './history'
import { describe as describeRequest, response } from './request'

const message = (seq: number, text = ''): Message => ({ id: String(seq), seq, threadId: 'a', role: 'assistant', text })
const request = (method: string, params: unknown, decisions = ['decline', 'accept']): PendingRequest =>
  ({ threadId: 'a', requestId: 'process:11', method, params, decisions })

describe('visible history', () => {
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
