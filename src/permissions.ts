import type { Identity, Permission, Thread } from './session'

const modes = {
  supervised: ['Supervised', 'Ask before commands and file changes.'],
  edits: ['Auto-accept edits', 'Auto-approve edits, ask before other actions.'],
  auto: ['Auto', 'Supported providers approve routine actions; others still ask.'],
  full: ['Full access', 'Allow commands and edits without prompts.'],
} satisfies Partial<Record<Permission, [string, string]>>

type Mode = keyof typeof modes

export function permissionMode(thread: Thread): Mode {
  const mode = thread.permission ?? 'edits'
  return Object.hasOwn(modes, mode) ? mode as Mode : 'supervised'
}

export function permissionLabel(thread: Thread) {
  return modes[permissionMode(thread)][0]
}

export function permissionOptions(identity?: Pick<Identity, 'permissionBlocks'>) {
  return (Object.keys(modes) as Mode[]).map(value => {
    const [label, description] = modes[value]
    const reason = identity?.permissionBlocks?.[value]
    return { value, label, detail: reason || description, disabled: !!reason }
  })
}
