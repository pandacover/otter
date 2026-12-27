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
      optional: question.optional === true,
      type: string(question.fieldType),
      options: (Array.isArray(question.options) ? question.options : []).map(value => {
        const option = record(value)
        return { label: string(option.label), description: string(option.description) }
      }).filter(option => option.label)
    }
  })
  const mcp = request.method === 'mcpServer/elicitation/request'
  const server = mcp ? string(params.serverName) : ''
  const meta = record(params._meta)
  const workspace = server === 'zero_workspace' && meta.codex_approval_kind === 'mcp_tool_call'
  const tool = workspace ? string(meta.tool_name) : ''
  const args = record(meta.tool_params)
  const command = tool === 'zero_shell' ? string(args.command) : string(params.command)
  const edit = tool === 'zero_edit' && string(args.path) && Array.isArray(args.edits) && args.edits.length
    ? JSON.stringify({ path: args.path, edits: args.edits }, null, 2) : ''
  const reviewable = tool === 'zero_shell' ? !!command.trim() : tool !== 'zero_edit' || !!edit
  const url = mcp && params.mode === 'url' && string(params.url).startsWith('https://') ? string(params.url) : ''
  const form = mcp && Array.isArray(params.questions) && ['form', 'openai/form', 'openaiForm'].includes(string(params.mode))
  const canSubmit = !request.blockedReason && reviewable && (form || (request.method === 'item/tool/requestUserInput' && questions.length > 0)) &&
    questions.every(q => q.id && q.text) && new Set(questions.map(q => q.id)).size === questions.length
  const permission = request.method === 'item/permissions/requestApproval'
  const files = request.method === 'item/fileChange/requestApproval'
  const execute = request.method === 'item/commandExecution/requestApproval'
  const stdin = execute && params.kind === 'writeStdin'
  const network = record(params.networkApprovalContext)
  const destination = execute && string(network.host).trim() && ['http','https','socks5Tcp','socks5Udp'].includes(string(network.protocol))
    ? string(network.protocol) + '://' + string(network.host) : ''
  const changes = files ? string(params.proposedChanges) : edit
  const scope = permission ? JSON.stringify(params.permissions, null, 2)
    : params.additionalPermissions ? JSON.stringify(params.additionalPermissions, null, 2) : string(params.grantRoot)
  const canAccept = !request.blockedReason && (
    (execute && (params.networkApprovalContext != null ? !!destination : !!command.trim() && (!stdin || !!params.itemId))) ||
    (permission && Object.values(record(params.permissions)).some(value => value != null)) ||
    (files && (changes.trim() || scope?.trim())) || !!url)
  const rules = new Map<string, string>()
  if (execute && canAccept && Array.isArray(params.availableDecisions)) {
    params.availableDecisions.forEach((raw,i) => {
      const decision = record(raw)
      const prefix = record(decision.acceptWithExecpolicyAmendment).execpolicy_amendment
      const rule = record(record(decision.applyNetworkPolicyAmendment).network_policy_amendment)
      if (Array.isArray(prefix) && prefix.length)
        rules.set('rule-' + i, 'Allow future commands beginning with ' + JSON.stringify(prefix))
      if (string(rule.host) && (rule.action === 'allow' || rule.action === 'deny'))
        rules.set('rule-' + i, (rule.action === 'allow' ? 'Allow' : 'Deny') + ' future connections to ' + rule.host)
    })
  }
  const decisions = [...new Set(request.decisions)].filter(value =>
    value === 'cancel' || value === 'decline' || (value === 'submit' && canSubmit) ||
    (value === 'accept' && canAccept) || (value === 'acceptForSession' && canAccept && !mcp && !stdin && params.kind !== 'humanCommand') ||
    rules.has(value))
  const sessionScope = !decisions.includes('acceptForSession') ? '' : files
    ? 'Session approval covers future edits to these files.'
    : permission ? 'Session approval keeps the access shown above until this Codex session ends.'
    : destination ? 'Session approval covers matching requests for this destination.'
    : 'Session approval covers matching commands until this Codex session ends.'
  return {
    title: mcp ? 'Request from ' + (server || 'MCP server') : canSubmit ? 'Input requested' : permission ? 'Allow additional access?' :
      files ? 'Allow file changes?' : stdin ? 'Send input to a running process?' : destination ? 'Allow network access?' :
      execute ? 'Run this command?' : 'Unsupported request',
    reason: string(mcp ? params.message : params.reason),
    cwd: string(params.cwd),
    process: stdin ? string(params.itemId) : '',
    command, scope, changes, permission, files, questions, decisions, canSubmit, sessionScope, rules, mcp, url, destination
  }
}

export function response(request: PendingRequest, decision: string, values: string[]) {
  const info = describe(request)
  if (!info.decisions.includes(decision)) return
  const { threadId, requestId } = request
  if (decision !== 'submit') return { threadId, requestId, decision }
  if (!info.questions.every((q, index) => q.optional || values[index]?.trim())) return
  const answers = Object.fromEntries(info.questions.flatMap((q, i) => values[i]?.trim() ? [[q.id, [values[i]]]] : []))
  return { threadId, requestId, decision, answers }
}
