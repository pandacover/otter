// Markdown-it URL-encodes spaces and backslashes. Never resolve a link
// against the webview URL or let a reply choose a different workspace.
export function workspacePath(cwd: string, href: string) {
  let path: string
  try {
    path = decodeURIComponent(href.split(/[?#]/, 1)[0]).replaceAll('\\', '/')
  } catch {
    return
  }
  const root = cwd.replaceAll('\\', '/').replace(/\/?$/, '/')
  if (path.toLowerCase().startsWith(root.toLowerCase())) path = path.slice(root.length)
  path = path.replace(/^(?:\.\/)+/, '').replace(/:\d+(?::\d+)?$/, '')
  if (path.split('/').some(part => !part || /[:\x00-\x1f]|[ .]$|^\.git$/i.test(part))) return
  return path
}

export function fullPath(cwd: string, relative: string) {
  return (cwd.replace(/[\\/]$/, '') + '/' + relative).replaceAll('/', '\\')
}

export function workspaceLine(href: string) {
  const match = href.match(/(?:#L|:)(\d+)(?::\d+|C\d+|-L\d+)?$/i)
  const n = Number(match?.[1])
  return Number.isSafeInteger(n) && n > 0 ? n : undefined
}
