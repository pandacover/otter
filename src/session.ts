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
export type Permission = 'readOnly' | 'supervised' | 'edits' | 'auto' | 'full'
export interface Thread {
  permission?: Permission
  permissionLocked?: boolean
  plan?: boolean
  id: string
  projectId: string
  title: string
  cwd: string
  preview?: string
  placeholder?: boolean
  draftLabel?: string
  status: ThreadStatus
  pinned: boolean
  archived: boolean
  model?: string | null
  effort?: string | null
  serviceTier?: string | null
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
  checkpointPending?: boolean
  checkpointError?: string | null
  usage?: unknown
  goal?: Goal | null
  error?: string | null
}
export function draftPreview(text:string, paths:string[]) {
  if (text) return text.slice(0,100).replace(/\s+/g,' ').trim() || 'Untitled draft'
  return paths[0]?.split(/[\\/]/).pop() ?? ''
}

export function isVideo(path: string) {
  return /\.(mp4|m4v|mov|webm|mkv|avi)$/i.test(path)
}

export function threadLabel(t:Thread) {
  return (t.title==='New thread'||t.title==='New task') && t.draftLabel ? t.draftLabel : t.title || 'New thread'
}

export interface Model {
  model: string
  displayName: string
  isDefault: boolean
  supportedReasoningEfforts: { reasoningEffort: string; description: string }[]
  defaultReasoningEffort: string
  serviceTiers?: { id: string; name: string; description: string }[]
  defaultServiceTier?: string | null
  additionalSpeedTiers?: string[]
}

// Standard is always explicit, even when the model recommends another speed.
// The host normalizes supported legacy speeds into the same catalog.
export const standardTier = 'default'
export function speedOptions(model?: Model) {
  return [
    { value:standardTier, label:'Standard', detail:'Standard speed and usage' },
    ...(model?.serviceTiers ?? []).map(t => ({
      value:t.id, label:t.name, detail:t.description || 'Usage may differ from Standard.',
    })),
  ]
}
export type RewindMode = 'edit' | 'editRevert' | 'revert'
export interface Message {
  runStatus?: ThreadStatus
  runStarted?: number | null
  runEnded?: number | null
  toolAt?: number
  fileCount?: number
  operationId?: string | null
  deferred?: boolean
  threadId: string
  id: string
  seq: number
  role: 'user' | 'assistant' | 'tool' | 'system' | 'plan'
  text: string
  runId?: string | null
  command?: string | null
  itemType?: string | null
  toolLabel?: string | null
  cwd?: string | null
  exitCode?: number | null
  status?: string | null
  attachments?: string[] | null
  truncated?: boolean
}
export interface PendingRequest {
  agent?: { id: string; name: string; cwd?: string } | null
  blockedReason?: string
  threadId: string
  requestId: string
  method: string
  params: unknown
  decisions: string[]
}
export interface Queued {
  permission?: Permission
  plan?: boolean
  id: string
  threadId: string
  text: string
  attachments: string[]
  paused: boolean
  model?: string | null
  effort?: string | null
  serviceTier?: string | null
}
export interface Goal {
  objective: string
  status: string
  tokenBudget?: number
  tokensUsed?: number
  timeUsedSeconds?: number
}
export interface Identity {
  permissionBlocks?: Partial<Record<Permission,string>>
  policyKnown?: boolean
  planAvailable?: boolean
  connected: boolean
  account?: string | null
  version?: string | null
  models: Model[]
  rateLimits?: unknown
}
export interface Snapshot extends Identity {
  permissionDefaults?: Record<string,Permission>
  projects: Project[]
  threads: Thread[]
  activeId?: string | null
  requests: PendingRequest[]
  queue: Queued[]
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
export type SessionEvent = { kind:string; seq:number; threadId?:string; error?:string; usage?:unknown }
export const initial: Snapshot = {
  projects: [],
  threads: [],
  requests: [],
  queue: [],
  models: [],
  connected: false,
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
    event.key === '{' ? '[' : event.key === '}' ? ']' : event.key === ' ' ? 'Space' : event.key.length === 1 ? event.key.toUpperCase() : event.key,
  ]
    .filter(Boolean)
    .join('+')
}
export const matchKey = (event: KeyboardEvent, key: string) => !!key && shortcut(event) === key
export const keys = {
  search: 'Ctrl+K',
  newTask: 'Ctrl+N',
  projects: 'Ctrl+Alt+O',
  sidebar: 'Ctrl+B',
  settings: 'Ctrl+,',
  prev: 'Ctrl+Shift+[',
  next: 'Ctrl+Shift+]',
  changes: 'Ctrl+D',
  activity: 'Ctrl+Shift+B',
  focus: 'Ctrl+L',
  send: 'Enter',
  stop: 'Ctrl+Shift+X',
}
export type Action = keyof typeof keys
export const captions: Record<Action, string> = {
  search: 'Search and commands',
  newTask: 'New thread',
  projects: 'Open folder',
  sidebar: 'Toggle sidebar',
  settings: 'Settings',
  prev: 'Previous thread',
  next: 'Next thread',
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
  promptSuggestions: boolean
  bindings: typeof keys
  followUpBehavior: 'queue'|'steer'
  keepRunningInTray: boolean
  reconnect?: boolean
  density: 'detailed' | 'compact'
  sidebar: boolean
  sidebarWidth: number
  width: number
  collapsed: string[]
  unread: string[]
}
export const defaults: Preferences = {
  theme: 'system',
  size: 15,
  notifications: true,
  promptSuggestions: true,
  bindings: keys,
  density: 'detailed',
  sidebar: true,
  followUpBehavior: 'steer',
  keepRunningInTray: false,
  sidebarWidth: 256,
  width: 0, // Follow the window until the user resizes the review pane.
  collapsed: [],
  unread: [],
}
export function preferences(): Preferences {
  try {
    const p = JSON.parse(localStorage.getItem('zero.prefs') || '{}')
    const bindings = { ...keys }
    const prior = {projects:'Ctrl+O',prev:'Alt+ArrowUp',next:'Alt+ArrowDown',changes:'Ctrl+Shift+G',activity:'Ctrl+Shift+A'} as Partial<typeof keys>
    for (const key of Object.keys(keys) as Action[]) {
      const saved = p.bindings?.[key]
      if (typeof saved === 'string' && saved !== prior[key]) bindings[key] = saved
    }
    return { ...defaults, ...p, bindings }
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
