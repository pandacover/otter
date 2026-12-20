import type { Message } from '../session'

export const pageSize = 50
const windowSize = 150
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
  const size = (message: Message) => 2 * (message.text.length + (message.command?.length ?? 0))
  let bytes = sorted.reduce((sum, item) => sum + size(item), 0)
  let start = 0
  let end = sorted.length
  while (end - start > 1 && (end - start > windowSize || bytes > cacheSize)) {
    const trimLeft = keep === 'last' || (typeof keep === 'number' && keep - sorted[start].seq > sorted[end - 1].seq - keep)
    bytes -= size(trimLeft ? sorted[start++] : sorted[--end])
  }
  return sorted.slice(start, end)
}

export function toolTitle(message: Message) {
  return message.command || message.text.split('\n', 1)[0] || 'Tool output'
}

export function toolStatus(message: Message) {
  if (message.exitCode != null) return 'Exit ' + message.exitCode
  const status = message.status
  return status === 'inProgress' ? 'Running' : status ? status[0].toUpperCase() + status.slice(1) : 'Status unavailable'
}
