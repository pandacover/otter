import { call } from './bridge'
import {
  alertText,
  initial,
  reason,
  type Preferences,
  type SessionEvent,
  type Snapshot,
  type Thread,
} from './session'

export class Workspace {
  data = $state.raw<Snapshot>(initial)
  active = $state<string>()
  revision = $state(0)
  jump = $state<{ seq: number; nonce: number }>()
  failure = $state('')
  thread = $derived(this.data.threads.find((t) => t.id === this.active))
  private seen = 0
  private initialized = false
  private pending = false
  private reading?: Promise<void>
  private nonce = 0
  private selection: Promise<unknown> = Promise.resolve()
  private saveTimer?: ReturnType<typeof setTimeout>
  private pendingSelection?: string
  constructor(
    private prefs: Preferences,
    private notify: (text: string) => void,
  ) {}

  receive = (event: SessionEvent) => {
    if (event.kind === 'error') this.notify(event.error || 'The session was interrupted.')
    if ((event.kind === 'usage' || event.kind === 'writerActivity') && event.seq <= this.seen) return
    const gap = !!event.seq && event.seq > this.seen + 1
    if (event.seq) this.seen = Math.max(this.seen, event.seq)
    if (gap) this.revision++
    // Commands only change the activity of existing peers. Admission and
    // release still trigger snapshots to reconcile checkout membership.
    if (event.kind === 'writerActivity' && !gap && this.initialized && !this.reading) {
      let changed = false
      const threads = this.data.threads.map(t => {
        if (!t.writers?.some(w => w.id === event.threadId)) return t
        changed = true
        return {...t, writers:t.writers.map(w => w.id === event.threadId
          ? {...w, paths:event.paths ?? w.paths, commandActive:event.commandActive ?? w.commandActive}
          : w)}
      })
      if (changed) this.data = {...this.data, threads}
      return
    }
    // Accounting changes throughout a turn. Avoid reading the entire workspace
    // for each sample, but reconcile gaps and concurrent snapshots as usual.
    if (event.kind === 'usage' && !gap && this.initialized && !this.reading) {
      this.data = { ...this.data, threads:this.data.threads.map(t =>
        t.id === event.threadId ? {...t,usage:event.usage} : t) }
      return
    }
    if (event.kind !== 'message' || gap) void this.refresh()
  }

  refresh = (): Promise<void> => {
    this.pending = true
    if (!this.reading)
      this.reading = this.read().finally(() => {
        this.reading = undefined
        if (this.pending) void this.refresh()
      })
    return this.reading
  }
  private async read() {
    while (this.pending) {
      this.pending = false
      try {
        const snapshot = await call<Snapshot>('session', 'snapshot')
        const before = this.data
        const next = { ...initial, ...snapshot }
        if (!this.initialized && !this.active) this.active = next.activeId ?? undefined
        if (this.initialized) {
          const previous = new Map(before.threads.map((t) => [t.id, t]))
          for (const t of next.threads) {
            const old = previous.get(t.id)
            if (!old || old.status === t.status) continue
            if (t.id === this.active) this.revision++
            const body = alertText(old.status, t.status)
            if (!body) continue
            const focused = document.hasFocus()
            if (!focused || t.id !== this.active)
              this.prefs.unread = [...new Set([...this.prefs.unread, t.id])]
            if (!focused && this.prefs.notifications) {
              void call('shell', 'notify', { title: 'Zero', body, threadId: t.id }).catch((e) =>
                this.notify(reason(e)),
              )
            }
          }
        }
        this.initialized = true
        this.seen = Math.max(this.seen, next.seq || 0)
        this.data = next
        this.failure = ''
      } catch (e) {
        this.failure = reason(e)
      }
    }
  }
  markRead = () => {
    if (this.active && this.prefs.unread.includes(this.active))
      this.prefs.unread = this.prefs.unread.filter((id) => id !== this.active)
  }
  select(id?: string, seq?: number) {
    this.active = id
    this.jump = seq != null ? { seq, nonce: ++this.nonce } : undefined
    this.markRead()
    const current = this.thread
    if (!id || !current) return this.cancelSelection()
    if (this.prefs.collapsed.includes(current.projectId)) {
      this.prefs.collapsed = this.prefs.collapsed.filter((key) => key !== current.projectId)
    }
    // A selection is a view preference. Never queue a synchronous SQLite
    // commit ahead of reading the messages the developer just asked to see.
    clearTimeout(this.saveTimer)
    this.pendingSelection = id
    this.saveTimer = setTimeout(() => void this.flushSelection(), 350)
  }
  cancelSelection() {
    clearTimeout(this.saveTimer)
    this.pendingSelection = undefined
  }
  flushSelection() {
    clearTimeout(this.saveTimer)
    const id = this.pendingSelection
    this.pendingSelection = undefined
    if (!id || !this.data.threads.some((t) => t.id === id)) return this.selection
    this.selection = this.selection
      .then(() => call('session', 'select', { threadId: id }))
      .catch((e) => this.notify(reason(e)))
    return this.selection
  }
  append(threads: Thread[]) {
    const ids = new Set(threads.map((t) => t.id))
    this.data = { ...this.data, threads: [...threads, ...this.data.threads.filter((t) => !ids.has(t.id))] }
  }
}
