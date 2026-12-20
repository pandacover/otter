import { call } from '../bridge'
import { reason, type Thread } from '../session'
import { DraftWrites } from './writes'

export class Draft {
  id: string
  revision: number
  text = $state('')
  attachments = $state<string[]>([])
  error = $state('')
  steering = $state('')
  attaching = $state(0)
  sending = $state(false)
  stopping = $state(false)
  updating = $state(false)
  model = $state('')
  effort = $state('')
  readOnly = $state(false)
  writes: DraftWrites

  constructor(thread: Thread | undefined, notify: (text: string) => void) {
    this.id = thread?.id ?? ''
    this.revision = thread?.revision ?? 0
    this.text = thread?.draft ?? ''
    this.attachments = [...(thread?.attachments ?? [])]
    this.model = thread?.model ?? ''
    this.effort = thread?.effort ?? ''
    this.readOnly = !!thread?.readOnly
    this.writes = new DraftWrites(async () => {
      try {
        const saved = await call<Thread>('session', 'draft', {
          threadId: this.id, text: this.text, attachments: [...this.attachments], revision: this.revision,
        })
        this.revision = saved.revision
        this.error = ''
      } catch (e) {
        this.error = reason(e)
        throw e
      }
    }, () => notify('Draft not saved. ' + this.error))
  }

  change(text: string, attachments = this.attachments) {
    this.text = text
    this.attachments = attachments
    if (this.id) this.writes.change()
  }

  async add(source: {path: string} | {data: string}) {
    if (this.attachments.length + this.attaching >= 8) throw new Error('Attach up to eight files per message.')
    this.attaching++
    try {
      const { path } = await call<{path:string}>('session', 'attach', source)
      if (!this.attachments.includes(path)) this.change(this.text, [...this.attachments, path])
    } finally {
      this.attaching--
    }
  }
}

// Keep writes bound to their original thread even if the user navigates before
// the save or file picker resolves. A new-task draft has no storage key until
// the user explicitly creates its thread.
export class Drafts {
  private entries = new Map<string, Draft>()
  constructor(private notify: (text: string) => void) {}

  get(thread?: Thread) {
    const key = thread?.id || ''
    let draft = this.entries.get(key)
    if (!draft) {
      draft = new Draft(thread, this.notify)
      this.entries.set(key, draft)
    }
    return draft
  }

  adopt(thread: Thread) {
    const draft = this.entries.get('')
    if (!draft || thread.draft || thread.attachments?.length) return
    this.entries.delete('')
    draft.id = thread.id
    draft.revision = thread.revision
    draft.readOnly = thread.readOnly
    draft.model = thread.model || ''
    draft.effort = thread.effort || ''
    this.entries.set(thread.id, draft)
    if (draft.text || draft.attachments.length) draft.writes.change()
  }

  forget(id: string) {
    this.entries.delete(id)
  }

  async flush() {
    await Promise.all(Array.from(this.entries.values(), draft => draft.writes.flush()))
  }
}
