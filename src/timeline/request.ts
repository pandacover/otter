import type { PendingRequest } from '../session'

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {}
}
function string(value: unknown) {
  return typeof value === 'string' ? value : ''
}

export function describe(request: PendingRequest) {
  const params = record(request.params)
  const questions = (Array.isArray(params.questions) ? params.questions : []).map(raw => {
    const question = record(raw)
    return {
      id: string(question.id),
      header: string(question.header),
      text: string(question.question),
      secret: question.isSecret === true,
      options: (Array.isArray(question.options) ? question.options : []).map(value => {
        const option = record(value)
        return { label: string(option.label), description: string(option.description) }
      }).filter(option => option.label)
    }
  })
  const canSubmit = request.method === 'item/tool/requestUserInput' && questions.length > 0 &&
    questions.every(q => q.id && q.text) && new Set(questions.map(q => q.id)).size === questions.length
  const command = string(params.command)
  const permission = request.method === 'item/permissions/requestApproval'
  const files = request.method === 'item/fileChange/requestApproval'
  const execute = request.method === 'item/commandExecution/requestApproval'
  const scope = permission ? JSON.stringify(params.permissions, null, 2) : string(params.grantRoot)
  const canAccept = (execute && command.trim()) || (permission && Object.keys(record(params.permissions)).length > 0) || files
  const decisions = [...new Set(request.decisions)].filter(value =>
    value === 'cancel' || value === 'decline' || (value === 'submit' && canSubmit) || (value === 'accept' && canAccept))
  return {
    title: canSubmit ? 'Input requested' : permission ? 'Allow additional access?' :
      files ? 'Allow file changes?' : execute ? 'Run this command?' : 'Unsupported request',
    reason: string(params.reason),
    cwd: string(params.cwd),
    command, scope, permission, files, questions, decisions, canSubmit
  }
}

export function response(request: PendingRequest, decision: string, values: string[]) {
  const info = describe(request)
  if (!info.decisions.includes(decision)) return
  const { threadId, requestId } = request
  if (decision !== 'submit') return { threadId, requestId, decision }
  if (!info.questions.every((_, index) => values[index]?.trim())) return
  const answers = Object.fromEntries(info.questions.map((q, i) => [q.id, [values[i]]]))
  return { threadId, requestId, decision, answers }
}
