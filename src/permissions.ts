import type { Identity, Permission, Thread } from './session'

const modes: Record<Permission, [string, string]> = {
  readOnly: ['Read only', 'Inspect files. Zero blocks requests for additional access.'],
  supervised: ['Supervised', 'Ask for edits and restricted commands. Reads can run automatically.'],
  edits: ['Auto-accept edits', 'Allow workspace edits and local commands. Ask for additional access.'],
  auto: ['Auto', 'Let Codex review requests for additional access.'],
  full: ['Full access', 'Allow commands, network and edits outside the workspace without routine approval.'],
}

export function permissionMode(thread: Thread): Permission {
  return thread.readOnly ? 'readOnly' : thread.permission ?? 'edits'
}

export function permissionLabel(thread: Thread) {
  return modes[permissionMode(thread)][0]
}

export function permissionOptions(identity?: Pick<Identity, 'permissionBlocks'>, lock?: string) {
  return (Object.keys(modes) as Permission[]).map(value => {
    const [label, description] = modes[value]
    const reason = (value !== 'readOnly' && lock) || identity?.permissionBlocks?.[value]
    return { value, label, detail: reason || description, disabled: !!reason }
  })
}
