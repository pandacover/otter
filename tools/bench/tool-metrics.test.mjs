import test from 'node:test'
import assert from 'node:assert/strict'
import { recordTool } from './tool-metrics.mjs'

test('separates native calls, shell errors and build diagnostics', () => {
  const stats = {}
  const command = {type:'CommandExecution',command:['cargo test'],status:'failed',exit_code:1}
  recordTool(stats, {...command,aggregated_output:'test result: FAILED'})
  recordTool(stats, {...command,aggregated_output:'ParserError'})
  const item = {type:'DynamicToolCall',tool:'zero_shell',status:'completed'}
  recordTool(stats, {...item, arguments:{command:'cargo build'},content_items:[{text:'{"exitCode":0}'}]})
  recordTool(stats, {...item, tool:'zero_search'})
  recordTool(stats, {...item, type:'McpToolCall',server:'zero_workspace',result:{content:[{text:'{"exitCode":1}'}]}})
  recordTool(stats, {...item, type:'McpToolCall',server:'other'})
  recordTool(stats, {...command, command:['rg missing src'], aggregated_output:''})
  assert.deepEqual(stats, {
    buildOrTest:{calls:2,failures:1},
    builtinShell:{calls:2,failures:2,emptySearches:1},
    zero_shell:{calls:1,failures:1},
    zero_search:{calls:1,failures:0}
  })
})
