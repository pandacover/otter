export type Project = { id: string; name: string; cwd: string; scratch?: boolean; pinned?: boolean }
export type ThreadStatus =
  | 'idle'
  | 'starting'
  | 'running'
  | 'waiting'
  | 'stopping'
  | 'completed'
  | 'stopped'
  | 'failed'
  | 'partial'
  | 'needsReview'
export interface Thread {
  id: string
  projectId: string
  title: string
  cwd: string
  status: ThreadStatus
  pinned: boolean
  archived: boolean
  model?: string | null
  effort?: string | null
  readOnly: boolean
  nativeId?: string | null
  forkTurnId?: string | null
  parentId?: string | null
  updated: number
  draft: string
  attachments: string[]
  revision: number
  turnId?: string | null
  runId?: string | null
  usage?: unknown
  goal?: Goal | null
  error?: string | null
}
export interface Model {
  model: string
  displayName: string
  isDefault: boolean
  supportedReasoningEfforts: { reasoningEffort: string; description: string }[]
  defaultReasoningEffort: string
}
export interface Message {
  threadId: string
  id: string
  seq: number
  role: 'user' | 'assistant' | 'tool' | 'system' | 'plan'
  text: string
  runId?: string | null
  command?: string | null
  cwd?: string | null
  exitCode?: number | null
  status?: string | null
  attachments?: string[] | null
  truncated?: boolean
}
export interface PendingRequest {
  threadId: string
  requestId: string
  method: string
  params: unknown
  decisions: string[]
}
export interface Queued {
  id: string
  threadId: string
  text: string
  attachments: string[]
  paused: boolean
  model?: string | null
  effort?: string | null
}
export interface Goal {
  objective: string
  status: string
  tokenBudget?: number
  tokensUsed?: number
  timeUsedSeconds?: number
}
export interface Identity {
  connected: boolean
  account?: string | null
  version?: string | null
  models: Model[]
  rateLimits?: unknown
}
export interface Snapshot extends Identity {
  projects: Project[]
  threads: Thread[]
  activeId?: string | null
  requests: PendingRequest[]
  queue: Queued[]
  concurrency: number
  seq: number
}
export type Hit = {
  threadId?: string
  projectId: string
  title: string
  text?: string
  seq?: number
  archived?: boolean
}
export type SessionEvent = { kind: string; seq: number; threadId?: string; error?: string }
export const initial: Snapshot = {
  projects: [],
  threads: [],
  requests: [],
  queue: [],
  models: [],
  connected: false,
  concurrency: 2,
  seq: 0,
}
export const labels: Record<ThreadStatus, string> = {
  idle: '',
  starting: 'Starting',
  running: 'Running',
  waiting: 'Needs input',
  stopping: 'Stopping',
  completed: 'Completed',
  stopped: 'Stopped',
  failed: 'Failed',
  partial: 'Partial',
  needsReview: 'Needs review',
}
export function isBusy(status: string) {
  return ['starting', 'running', 'waiting', 'stopping'].includes(status)
}
export function shortcut(event: KeyboardEvent) {
  if (
    event.isComposing ||
    event.metaKey ||
    ['Control', 'Alt', 'Shift', 'Meta', 'Dead', 'Process'].includes(event.key)
  )
    return ''
  return [
    event.ctrlKey && 'Ctrl',
    event.altKey && 'Alt',
    event.shiftKey && 'Shift',
    event.key === ' ' ? 'Space' : event.key.length === 1 ? event.key.toUpperCase() : event.key,
  ]
    .filter(Boolean)
    .join('+')
}
export const matchKey = (event: KeyboardEvent, key: string) => !!key && shortcut(event) === key
export const keys = {
  search: 'Ctrl+K',
  newTask: 'Ctrl+N',
  projects: 'Ctrl+O',
  sidebar: 'Ctrl+B',
  settings: 'Ctrl+,',
  prev: 'Alt+ArrowUp',
  next: 'Alt+ArrowDown',
  changes: 'Ctrl+Shift+G',
  activity: 'Ctrl+Shift+A',
  focus: 'Ctrl+L',
  send: 'Enter',
  stop: 'Ctrl+Shift+X',
}
export type Action = keyof typeof keys
export const captions: Record<Action, string> = {
  search: 'Search and commands',
  newTask: 'New task',
  projects: 'Open folder',
  sidebar: 'Toggle sidebar',
  settings: 'Settings',
  prev: 'Previous task',
  next: 'Next task',
  changes: 'Changes and files',
  activity: 'Activity',
  focus: 'Focus composer',
  send: 'Send message',
  stop: 'Stop run',
}
export function bindingError(bindings: typeof keys, action: Action, key: string) {
  if (
    !key ||
    key.includes('Tab') ||
    key === 'Shift+Enter' ||
    (key === 'Enter' && action !== 'send') ||
    (!key.includes('Ctrl+') && !key.includes('Alt+') && key !== 'Enter')
  )
    return 'Use Ctrl or Alt with another key.'
  const clash = (Object.keys(bindings) as Action[]).find((id) => id !== action && bindings[id] === key)
  return clash ? 'Already used for ' + captions[clash].toLowerCase() + '.' : ''
}
export interface Preferences {
  theme: 'light' | 'dark' | 'system'
  size: number
  notifications: boolean
  bindings: typeof keys
  reconnect?: boolean
  sidebar: boolean
  width: number
  collapsed: string[]
  unread: string[]
}
export const defaults: Preferences = {
  theme: 'system',
  size: 15,
  notifications: true,
  bindings: keys,
  sidebar: true,
  width: 436,
  collapsed: [],
  unread: [],
}
export function preferences(): Preferences {
  try {
    const p = JSON.parse(localStorage.getItem('zero.prefs') || '{}')
    return { ...defaults, ...p, bindings: { ...keys, ...p.bindings } }
  } catch {
    return structuredClone(defaults)
  }
}
export function alertText(prev: ThreadStatus, next: ThreadStatus) {
  if (prev === next) return
  if (next === 'waiting') return 'A task needs your input.'
  if (next === 'completed') return 'A task finished.'
  if (next === 'failed' || next === 'partial' || next === 'needsReview') return 'A task needs review.'
}
export const reason = (err: unknown) => (err instanceof Error ? err.message : String(err))
