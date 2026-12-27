// Each completed execution contributes to exactly one category. Only label
// a failed build/test when the command and its output both support it.
export function recordTool(stats, item) {
  if (!item || !['completed','failed'].includes(item.status)) return
  const builtin = item.type === 'CommandExecution'
  if (!builtin && (!['DynamicToolCall','McpToolCall'].includes(item.type) ||
      (item.type === 'McpToolCall' && item.server !== 'zero_workspace') ||
      !['zero_read','zero_search','zero_edit','zero_shell'].includes(item.tool))) return
  let group = builtin ? 'builtinShell' : item.tool
  let noMatches = false
  let failed = item.status === 'failed' || item.success === false
  if (builtin || group === 'zero_shell') {
    const args = typeof item.arguments === 'string' ? parse(item.arguments) : item.arguments
    const command = builtin ? item.command?.at(-1) : args?.command
    const content = item.content_items ?? item.result?.content
    const result = builtin ? null : parse(content?.[0]?.text)
    const code = builtin ? item.exit_code : result?.exitCode
    failed ||= code != null && code !== 0
    const output = builtin ? item.aggregated_output : result?.output
    // Keep the raw exit failure, but identify simple empty searches separately.
    noMatches = code === 1 && typeof output === 'string' && !output.trim() &&
      /^\s*rg(?:\.exe)?\s+[^;|&\r\n<>]+$/i.test(command ?? '')
    const check = /\b(?:cargo|bun|npm|pnpm|yarn|dotnet)\s+(?:run\s+)?(?:test|build|check|clippy)\b|\b(?:pytest|vitest|svelte-check)\b/i
    const evidence = /test result: FAILED|error\[E\d+\]|could not compile|error (?:TS|CS|LNK)\d+|Tests\s+\d+ failed|found [1-9]\d* errors?|\d+ failed, \d+ passed|^FAIL\s+\S/m
    if (check.test(command ?? '') && (!failed || evidence.test(output ?? ''))) group = 'buildOrTest'
  }
  const row = stats[group] ??= {calls:0, failures:0}
  row.calls++
  if (failed) row.failures++
  if (noMatches) row.emptySearches = (row.emptySearches ?? 0) + 1
}

function parse(value) {
  try { return JSON.parse(value) } catch { return null }
}
