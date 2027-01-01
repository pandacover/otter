// Match the desktop editor preference, restricted to the Rust launcher’s supported editors.
export const editors = [
  {value:'cursor',label:'Cursor'},
  {value:'vscode',label:'VS Code'},
  {value:'zed',label:'Zed'},
  {value:'notepad',label:'Notepad'},
]

const key = 't3code:last-editor'
function preferred() {
  try {
    const saved = localStorage.getItem(key)
    const value = saved ? JSON.parse(saved) : localStorage.getItem('zero.trustedEditor')
    const selected = editors.find(item => item.value === value)
    if (selected) return selected
  } catch {
    // The webview can deny access to storage.
  }
  return editors[3]
}

export const editor = $state({ current: preferred() })
export function chooseEditor(value: string) {
  const selected = editors.find(item => item.value === value)
  if (!selected) return
  editor.current = selected
  try { localStorage.setItem(key, JSON.stringify(value)) } catch { /* session only */ }
}

export function clipboardPath(path: string, cwd: string) {
  return /^(?:[a-z]:[\\/]|\\\\)/i.test(cwd) ? path.replaceAll('/', '\\') : path
}
