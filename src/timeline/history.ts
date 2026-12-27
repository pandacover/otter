import { isBusy, type Message, type Thread } from '../session'

export const pageSize = 50
const windowSize = 150
const maxRows = 2400
const cacheSize = 16 * 1024 * 1024

export type Page = { messages: Message[]; hasMore: boolean }
export type Anchor = { seq: number; offset: number }
// No transcript content survives unmount. Rehydrate the viewed page on return.
export const positions = new Map<string, Anchor>()

export function merge(threadId: string, current: Message[], incoming: Message[], keep: 'first' | 'last' | number) {
  const items = new Map(current.map(msg => [msg.id, msg]))
  for (const message of incoming) {
    if (message.threadId === threadId) items.set(message.id, message)
  }
  const sorted = Array.from(items.values()).sort((a, b) => a.seq - b.seq)
  // Keep a contiguous window. A multi-megabyte item must not push the search
  // hit or the next unread row out of its own page.
  const size = (message: Message) => 2 * (message.text.length + (message.command?.length ?? 0) + (message.toolLabel?.length ?? 0))
  const weight = (item: Message) => item.role === 'tool' && item.runStatus === 'completed' ? 0 : 1
  let visible = sorted.reduce((sum, item) => sum + weight(item), 0)
  let bytes = sorted.reduce((sum, item) => sum + size(item), 0)
  let start = 0
  let end = sorted.length
  while (end - start > 1 && (visible > windowSize || end - start > maxRows || bytes > cacheSize)) {
    const trimLeft = keep === 'last' || (typeof keep === 'number' && keep - sorted[start].seq > sorted[end - 1].seq - keep)
    const removed = trimLeft ? sorted[start++] : sorted[--end]
    visible -= weight(removed)
    bytes -= size(removed)
  }
  return sorted.slice(start, end)
}

type Row = {
  key: string
  first: Message
  work?: Message[]
  liveTools?: boolean
  final?: boolean
}

function routineNotice(item: Message) {
  return item.itemType === 'contextCompaction' ||
    item.text.startsWith('Ignored files and detected secrets are excluded.') ||
    item.text.startsWith('No Git repository here.')
}

// Key a live tool group by its first call. Appending a result or changing the
// current tool must preserve the open group and any expanded output inside it.
export function groupMessages(messages: Message[], thread: Thread, newer = false) {
  const rows: Row[] = []
  for (let start = 0; start < messages.length;) {
    const runId = messages[start].runId
    let end = start + 1
    // Legacy transcripts without run IDs are delimited by user prompts.
    // A steer with the same run ID belongs to its parent turn.
    while (end < messages.length && messages[end].runId === runId &&
      (runId || messages[end].role !== 'user')) end++

    const tail = end === messages.length
    const current = runId && thread.runId ? runId === thread.runId : tail && !newer
    const status = current ? thread.status : messages[start].runStatus ?? (!tail ? 'completed' : undefined)
    // A page ending partway through a turn may contain an update that looks
    // like the final answer. Keep it expanded until the boundary is known.
    const complete = status === 'completed' && !(tail && newer)
    const busy = status && isBusy(status)
    let final: Message | undefined
    if (complete) {
      for (let i = end - 1; i >= start; --i) {
        const item = messages[i]
        if ((item.role === 'assistant' || item.role === 'plan') && item.text.trim() &&
            !['incomplete', 'interrupted', 'failed'].includes(item.status ?? '')) {
          final = item
          break
        }
      }
    }
    let work: Message[] | undefined
    for (let i = start; i < end; i++) {
      const original = messages[i]
      const stale = !busy && toolRunning(original)
      const item = stale ? { ...original, status: status === 'stopped' ? 'interrupted' : 'incomplete' } : original
      const result = original === final
      // When paging away from the tail, keep already completed tool calls
      // folded even if their final answer is just outside this window.
      const foldedTool = item.role === 'tool' && item.runStatus === 'completed'
      if ((complete || foldedTool) && !result && item.role !== 'user' &&
          (item.role !== 'system' || routineNotice(item))) {
        if (!work) {
          work = []
          rows.push({ key: 'work:' + (runId || item.id), first: item, work })
        }
        work.push(item)
      } else if (busy && item.role === 'tool') {
        const previous = rows.at(-1)
        if (i > start && previous?.liveTools && previous.work) previous.work.push(item)
        else rows.push({ key: 'tools:' + item.id, first: item, liveTools: true, work: [item] })
      } else {
        rows.push({ key: 'item:' + item.id, first: item, final: result })
      }
    }
    start = end
  }
  return rows
}

// Work can omit user steers and notices that stay visible outside the fold.
// A gap in the original sequence still separates two sets of calls.
export function groupSteps(items: Message[]) {
  const steps: { key: string; first: Message; calls?: Message[] }[] = []
  for (let i = 0; i < items.length;) {
    const first = items[i]
    let end = i + 1
    if (first.role === 'tool') {
      while (end < items.length && items[end].role === 'tool' &&
        items[end].seq === items[end - 1].seq + 1) end++
    }
    const calls = end > i + 1 ? items.slice(i, end) : undefined
    steps.push({ key: (calls ? 'batch:' : 'item:') + first.id, first, calls })
    i = end
  }
  return steps
}

function fileCount(item: Message) {
  if (item.fileCount != null) return item.fileCount
  // Older transcripts saved only the compact label.
  const label = item.toolLabel ?? ''
  const count = label.match(/^Change (\d+) files$/)
  if (count) return Number(count[1])
  return label === 'File changes' ? 0 : 1 + Number(label.match(/\+(\d+) more$/)?.[1] ?? 0)
}

export function toolSummary(calls: Message[]) {
  let commands = 0, files = 0, other = 0
  for (const call of calls) {
    const kind = toolKind(call)
    const count = kind === 'edit' && !toolFailed(call) ? fileCount(call) : 0
    if (kind === 'command') commands++
    else if (count) files += count
    else other++
  }
  const parts = [
    commands && `ran ${commands} command${commands === 1 ? '' : 's'}`,
    files && `changed ${files} file${files === 1 ? '' : 's'}`,
    other && `made ${other} tool call${other === 1 ? '' : 's'}`
  ].filter(Boolean)
  const title = parts.length === 3 ? parts[0] + ', ' + parts[1] + ' and ' + parts[2] : parts.join(' and ')
  return title.charAt(0).toUpperCase() + title.slice(1)
}

export function workTitle(items: Message[]) {
  const commands = items.filter(m => m.command).length
  const tools = items.filter(m => m.role === 'tool' && !m.command).length
  const updates = items.length - tools - commands
  return [
    commands && commands + (commands === 1 ? ' command' : ' commands'),
    tools && tools + (tools === 1 ? ' tool call' : ' tool calls'),
    updates && updates + (updates === 1 ? ' update' : ' updates')
  ].filter(Boolean).join(' · ')
}

export function elapsed(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000))
  const minutes = Math.floor(seconds / 60)
  return (minutes >= 60 ? Math.floor(minutes / 60) + 'h ' : '') +
    (minutes ? minutes % 60 + 'm ' : '') + seconds % 60 + 's'
}

export function toolRunning(message: Message) {
  return message.status === 'running' || message.status === 'inProgress'
}

export function toolFailed(message: Message) {
  return !!message.exitCode || ['failed', 'incomplete', 'interrupted'].includes(message.status ?? '')
}

export function toolKind(message: Message) {
  const label = message.toolLabel
  if (message.command || message.itemType === 'commandExecution' || label === 'PowerShell') return 'command'
  if (message.itemType === 'fileChange' || label === 'Edit workspace file') return 'edit'
  if (message.itemType === 'webSearch') return 'web'
  if (message.itemType === 'collabAgentToolCall') return 'agent'
  if (label === 'Read workspace files') return 'read'
  if (label === 'Search workspace files') return 'search'
  return 'tool'
}

export function toolHeadline(message: Message) {
  if (toolKind(message) === 'command') {
    if (toolRunning(message)) return 'Running command'
    if (message.status === 'interrupted' || message.status === 'incomplete') return toolStatus(message)
    return toolFailed(message) ? 'Command failed' : 'Ran command'
  }
  return toolTitle(message)
}

export function toolTitle(message: Message) {
  if (message.itemType === 'fileChange' && message.toolLabel) {
    return message.toolLabel.replace(/^(Edit|Add|Delete) /, '')
  }
  if (message.toolLabel) return message.toolLabel
  if (message.command) {
    const command = message.command.trim()
    const wrapper = command.match(/^(?:"(?:[^"]*[\\/])?(?:powershell|pwsh)(?:\.exe)?"|(?:\S*[\\/])?(?:powershell|pwsh)(?:\.exe)?)(?:\s+-(?:noprofile|nologo|noninteractive))*\s+-(?:command|c)\s+([\s\S]+)$/i)
    return wrapper ? wrapper[1].replace(/^(["'])([\s\S]*)\1$/, '$2') : command
  }
  return message.text.split('\n', 1)[0] || 'Tool output'
}

export function toolStatus(message: Message) {
  if (message.exitCode != null) return 'Exit ' + message.exitCode
  const status = message.status
  if (status === 'interrupted' || status === 'incomplete') {
    const what = message.command || message.itemType === 'commandExecution' ? 'command outcome unknown' : 'outcome unknown'
    return (status === 'interrupted' ? 'Stopped · ' : 'Incomplete · ') + what
  }
  return status === 'inProgress' ? 'Running' : status ? status[0].toUpperCase() + status.slice(1) : 'Status unavailable'
}
