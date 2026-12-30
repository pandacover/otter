# Session bridge

Service session. JSON camelCase. Failures reject with displayable strings. Optional values may be null. IDs are strings, times Unix milliseconds.

- snapshot {} -> {projects:Project[],threads:Thread[],activeId?,account?:string,version?:string,connected:boolean,models:Model[],rateLimits?:any,requests:Request[],queue:Queued[],seq:number}
- Project {id,name,cwd,scratch?:boolean}. Thread {id,projectId,title,cwd,status,pinned:boolean,archived:boolean,model?,effort?,serviceTier?,readOnly:boolean,parentId?,updated:number,draft:string,attachments:string[],revision:number,turnId?,runId?,usage?:any,goal?:Goal,error?:string}. Status idle, starting, running, waiting, stopping, completed, stopped, failed, partial or needsReview.
- Model {model:string,displayName:string,isDefault:boolean,supportedReasoningEfforts:{reasoningEffort:string,description:string}[],defaultReasoningEffort:string,serviceTiers?:{id:string,name:string,description:string}[]}. connect {} -> {connected,account?,version?,models,rateLimits?}. login {} -> {authUrl,loginId}, cancelLogin {loginId}. Open authUrl via shell. Recheck connect after login.
- history {threadId,before?:number,around?:number,limit?:number,compactTools?:boolean,timeline?:boolean} -> {messages:Message[],hasMore:boolean}, chronological, before exclusive seq, around inclusive. Message {threadId,id,seq:number,role:'user'|'assistant'|'tool'|'system'|'plan',text,operationId?,runId?,command?,cwd?,exitCode?:number,status?,attachments?:string[],truncated?:boolean,deferred?:boolean}. search {query} -> {threadId?,projectId,title,text?,seq?:number,archived?:boolean}[].
- For backward paging, timeline and compactTools together let a page span folded tools in completed runs. A normal 50-row request stops at 50 non-folded rows, six user prompts after at least 50 rows, 600 total rows or approximately 2 MiB. The mounted timeline prefetches one earlier page and discards it on navigation. Search and exact detail requests still count individual rows. Expand a deferred row with history {threadId,around:seq,limit:1}. Match a pending submission to its saved user message by operationId.
- project {cwd?,name?,scratch?:boolean} -> Project. create {projectId,title?,cwd?,readOnly?,model?,effort?,serviceTier?} -> Thread. select {threadId}. update {threadId,title?,pinned?,archived?,readOnly?,model?,effort?,serviceTier?} -> Thread. delete {threadId} removes local history only. storage {} -> {bytes:number}. reindex {}.
- Speed is a per-thread preference independent of reasoning effort. Standard uses the wire value `default`. Other modes use the ID from the selected model's `serviceTiers`. Codex can change the available speeds when the account or model changes. A new model defaults to Standard. Each queued message keeps its own choice. A steering instruction leaves the running turn's speed unchanged.
- draft {threadId,text,attachments:string[],revision?:number} -> Thread. Supply current revision as precondition, incremented on save. stash {threadId,name,text,attachments:string[]}, stashes {threadId} -> {id,name,text,attachments:string[]}[], deleteStash {threadId,id}.
- attach {path} OR {data:string} (base64 PNG, optional data URL prefix) OR {data:string,videoName:string} (clipboard video data URL) -> {path,name,bytes:number,hash:string}. Use the returned absolute path for drafts and send. Each message accepts up to eight files. PNG/JPEG/WebP allow 8 MiB each and UTF-8 text allows 256 KiB.
- Attach, drop or paste MP4, MOV, M4V, WebM, MKV or AVI videos up to 256 MiB each. Explorer paste uses shell `clipboardFiles` to read file paths. Clipboard apps providing only bytes support video clips up to 16 MiB. Zero checks the container header and streams file copies through SHA-256. It rechecks the saved copy and any original file before sending. Codex receives a labeled local path as a text input. Video analysis depends on the tools available to that session.
- send {threadId,text,attachments?:string[],model?,effort?,serviceTier?,mode?:'send'|'queue'|'steer',turnId?,operationId?,revision?}. Pass unique operationId per intent. Supply turnId when steering. On resolved promise clear draft via draft action. stop {threadId,runId?}. reconcile {threadId} checks needsReview against Codex, acknowledge {threadId} manually records unresolved uncertainty after review.
- Queued {id,threadId,text,attachments:string[],paused:boolean,model?,effort?,serviceTier?}. queue {threadId,op:'edit'|'replace'|'remove'|'up'|'down'|'resume'|'pause',id?,text?}. Each thread advances its own queue after success. Other threads can run independently, even during an approval request.
- Request {threadId,requestId,method,params:any,decisions:string[]} requestId is scoped opaque token. answer {threadId,requestId,decision:string,answers?:Record<string,unknown>}. Params include command,cwd,reason,permissions or questions:[{id,header,question,options?:{label,description}[],isSecret?}]. Only show offered decisions. Use the returned choices. Additional permissions apply to this turn by default. The explicit acceptForSession choice extends eligible grants for the session. An offered rule is identified by its index and resolved against the original request on the backend.
- fork {threadId,title?,readOnly?:boolean} -> Thread (default read-only, native context). child {threadId,title?,readOnly?:boolean} -> Thread (new context). compare {threadId,text,base,modelA,modelB,side?} -> {base,results} for two new worktrees or one explicitly selected side. compact {threadId}. skills {threadId} -> {name,description,path,enabled}[].
- goal {threadId,op:'set'|'pause'|'resume'|'clear'|'get',objective?,tokenBudget?:number} -> Goal|null. Goal {objective,status,tokenBudget?,tokensUsed?,timeUsedSeconds?}. Set requires objective and positive tokenBudget.
- zero:session events {kind,seq:number,threadId?,...}. 'message' includes message:Message (upsert whole by id). 'usage' updates the matching thread's usage counters. 'changed' refreshes the snapshot and history on active status transition. 'request' includes request:Request and refreshes the snapshot. 'error' includes error:string. 'account' refreshes the snapshot. Reload snapshot and history on gap. UI handles notifications.
- updateProject {projectId,name?,pinned?,scratch?:false,cwd?} -> Project. Set scratch false to promote. Set cwd to repair a moved folder. Named actions and guidance are in AutomationPanel.
- runs {threadId} -> {runId,status,started:number,ended?:number,turnId?,error?:string}[] newest first. The latest 100 runs are returned.
- previewAttachment {path} -> {data?:string,text?:string,video?:string}. Pass the path returned by attach. Images return a data URL. Videos return the verified private path for WebView2 playback using the asset protocol. Only registered copies that still match their stored digest can be previewed.
- storage {} also reports databaseBytes and attachmentBytes. cleanup {} -> {removed:number} deletes private attachment copies older than 24 hours when no draft, stash, message or queue entry references them. The source file remains untouched.

## Conversation and delivery controls

- **Fork from here** uses `branchAt` with a thread ID and message ID. It opens a linked task in the same folder with Codex context through the selected turn. The original task and files stay intact.
- **Edit from here** returns the current conversation to just before the selected turn. **Edit and revert from here** also restores the eligible files. Both put the original prompt and attachments back in the composer. Stash an unsent draft first. **Revert to here** keeps the selected turn and its reply, removes subsequent turns and restores their eligible files. It preserves the current draft.
- Use `rewind` with `threadId`, `messageId`, the saved draft `revision`, a mode of `edit`, `editRevert` or `revert`, and `preview: true`. Review the turn count, affected files and exclusions. On confirmation submit the same request with the returned `token` in place of `preview`. Zero checks the selected turn, current draft and checkout again. [File restore limits](git.md#conversation-rewind) apply.
- A rewind keeps the Zero thread ID. Zero checks the retained turn in a new Codex fork before replacing the provider binding and trimming messages in one database transaction. With no retained context the next send starts a fresh Codex session. Previous provider sessions can remain on disk. This action is not a secure deletion mechanism.
- For immediate delivery of an existing queued instruction, send `mode=steer`, `threadId`, `queueId` and the current `turnId`. Zero validates the original folder, mode, permissions and attachments. It replaces the queue entry with an unconfirmed message in the same transaction before dispatch. Confirmation updates the message. Uncertain delivery never requeues it.
- Editing in the composer pauses the queue and uses a separate temporary draft. Saving uses `op=replace`, the item ID, originalText, originalAttachments, text, attachments, model and effort. The operation checks the original content and preserves queue position. Resume is explicit after editing or restoring an archived task. A live or unresolved run cannot be archived.
- Compare reserves capacity before preparing either checkout. The response includes the resolved base revision and one result per side with its branch, destination, path and linked thread ID when available, launch status and any error. Retry with the original revision and one side only after inspecting the previous outcome. A failed launch in an existing checkout should be reviewed from that linked task.
- Verified native subagent requests appear with their parent task. Unmatched requests are rejected. Pending decisions are reachable from the window header regardless of sidebar filters or hidden projects.

## Permissions and planning

Each thread carries a `permission` string, a `permissionLocked` flag and an optional `plan` boolean. Set `permission` or `plan` in `create` or `update`. Send both as preconditions with a message. A queued message retains the original permission and planning mode. If either changes, Zero stops delivery and asks for a fresh instruction.

| Composer choice | Bridge value | Codex sandbox | Approval policy | Reviewer |
| --- | --- | --- | --- | --- |
| Read only | `readOnly` | `read-only` | `on-request` | User, with grants blocked by Zero |
| Supervised | `supervised` | `read-only` | `on-request` | User, with explicit grants allowed |
| Auto-accept edits | `edits` | `workspace-write` | `on-request` | User |
| Auto | `auto` | `workspace-write` | `on-request` | `auto_review` |
| Full access | `full` | `danger-full-access` | `never` | User |

These combinations use [Codex sandbox and approval behavior](https://developers.openai.com/codex/agent-approvals-security/). Supervised allows ordinary reads. Auto-accept edits also permits routine commands inside the sandbox. Existing writable tasks keep their original workspace scope as `edits`. A read-only parent prevents enabling broader access for a child. A child created under a read-only parent keeps that restriction if the parent later changes or is deleted.

`permissionDefault {projectId?, permission}` stores the default for future ordinary tasks. Omit the project ID to set the user default. Send a null permission to clear the override. The snapshot returns `permissionDefaults` keyed by project ID, with the empty string for the user default. An unspecified default resolves to `edits`.

The snapshot includes `permissionBlocks` keyed by mode, with reasons from Codex managed requirements. A false `policyKnown` means the requirements query failed or was unsupported. Before dispatch Zero checks the returned folder, sandbox, approval policy and reviewer. A mismatch blocks the prompt. If Codex restricts a requested writable sandbox to read-only, Zero records that restriction and requires a new send.

`planAvailable` indicates that Codex reported both collaboration modes. Choose Plan to request a proposal and Build to return to implementation. The next turn uses the selected mode, model and reasoning effort. Plan leaves file and command permissions unchanged. Goals require Build.

## Recovery and verification

The local database lives in the application data directory. Modes C and D use a separate benchmark database. C blocks any real Codex connection. A single writer commits a run, its user message and any queue removal together before calling Codex. Only completed runs can advance the queue. A queued entry holds the original folder and permission scope. Changing either requires a fresh instruction.

Events have a process-local sequence. History uses durable per-thread sequence numbers. A terminal changed event also carries status for tray notifications. When Codex goes idle without a final event, Zero checks the matching native turn. A missing or uncertain result pauses the queue. An interrupted application opens with expired approvals and paused queues. Reconcile reads recent native history by confirmed ID. Manual acknowledgement records a partial outcome and makes no claim about external effects.

**Resume turn** sends `resumeTurn` with the task's `threadId` and expected `runId`. If Codex confirms completion, Zero updates history and stops there. Unresolved dispatches require manual review. A prompt that never reached dispatch can reuse its saved text and attachments. Once dispatch started, Zero continues in the original Codex conversation with a request to check prior work. Paused goals resume through the native goal command. Each continuation goes through the usual permission, workspace and same-thread checks and has a unique operation ID derived from the prior run. Drafts and paused queue entries stay separate.

For a successful run with a captured baseline, the terminal transaction records `completed` and `checkpointPending: true` together. The checkout lease remains held while Zero saves the final snapshot. A follow-up sent in that interval goes to the durable queue and can advance after a successful save. A second changed event clears the saving indicator and refreshes file summaries. If saving fails or Zero exits before confirmation, the task keeps its completed outcome, `checkpointError` explains the problem, and queued prompts stay paused. Recovery does not repeat the turn.

Run `cargo test -p zero session:: --offline` on Windows. The fake app-server uses redirected pipes and Windows PowerShell. It has no dependency on credentials or a real CLI session. The protocol fixture targets the locally generated 0.179.0 schema. Real account support, upgrades, performance and packaged UI behavior require separate verification.

## Follow-up suggestions

Settings > Workspace > **Suggest a follow-up** is on by default. The composer waits 320 ms for an empty draft in the foreground after a completed reply. It skips queued work, attachments, active goals and drafts in progress. An eligible turn can use one additional low-effort Codex request, which can count toward usage. Opening saved history from a previous app session does not generate requests.

Press Tab or Right Arrow at the end of a matching prefix, or click the Tab hint, to accept the suggestion for editing. The suggestion stays with this thread until the next turn. Clearing the draft brings it back, even after acceptance or a restart. Preview text stays outside the saved draft until accepted. Enter sends only the actual draft.

`suggest` and `cancelSuggestion` take the local thread ID and run ID. Zero keeps up to 32 recently completed runs available for five minutes. The backend resolves the native thread and expected turn locally, calls `thread/sample` with MCP disabled and checks the returned source turn. Input, navigation and loss of focus cancel pending work. Unavailable sampling, empty results and timeouts leave the composer usable. Suggestions never start a turn or grant tool access.

## Local Codex profile

Zero sets `CODEX_HOME` and the SQLite and log locations for its own Codex child processes under `%LOCALAPPDATA%\com.pandacover.zero\codex`. Zero's transcript database stays in `session.sqlite` and remains readable before sign-in. Sign in once from Settings → Codex. Existing remote-control enrollments and the shared sign-in file stay in the original profile.

On first connection Zero copies the existing Codex configuration, local instructions, rule files and available rollouts for native IDs bound to Zero and their descendant agents. Codex rebuilds its own indexes. Keep the private folder protected, as configuration and session files can contain sensitive data. The original profile keeps its copies. Subsequent changes to either profile do not synchronize. Profile separation affects local history, not the data sent to the configured model provider.

Interactive tasks can share a checkout. Zero starts independent threads without a global limit. The snapshot's `writers` field lists other active tasks and their reserved paths. Select **Sharing with** above the composer for details. [Shared worktrees](shared-worktrees.md) describes native file reservations, command restrictions and the limits of coordination.

## Native workspace tools

Zero registers dynamic tools on new Codex threads. On threads without that registration marker, Zero supplies a private `zero_workspace` stdio MCP server when resuming. The same native ID and history remain in use. A permission, workspace or Plan change requires unloading the idle session before resuming because a warm Codex session can retain its previous configuration. Zero reuses matching sessions and keeps up to 32 recent bindings. No global MCP configuration is required.

| Mode | Native file operations | PowerShell |
| --- | --- | --- |
| Read only | Read and search | Read-only sandbox |
| Supervised | Read and search. Use Codex's built-in patch approval for edits. | Read-only sandbox |
| Auto-accept edits | Read, search and verified workspace edits | Workspace sandbox |
| Auto | Read, search and verified workspace edits | Workspace sandbox |
| Full access | Read, search and verified workspace edits | Host process |
| Plan with any permission | Read and search in a read-only sandbox | Disabled |

The selected policy, reviewer and workspace must match the Codex response. Both transports recheck the live parent turn and server generation on every invocation. Writable runs also require the checkout lease. MCP calls use a local authenticated Windows pipe and must match a live tool event by call ID, tool name and arguments. Registered subagents with a matching active turn and working directory can read and search through the read-only sandbox. They cannot reserve files or inherit a parent shell or edit grant. Late, duplicate and child calls cannot reuse another turn's authority. Codex may request an additional MCP review, including for workspace edits. Zero shows the command or replacements for that request.

Only Full access in Build mode uses host execution. Restricted operations use `command/exec` and a worker that checks its Windows token before touching workspace data. The read-only policy disables network access. Workspace writes use a separate command-only Codex process started in the verified workspace and reused within the run. This avoids granting the main server's startup directory as an additional write root. The worker excludes extra writable roots, network access and temporary-directory grants. If the worker cannot verify isolation, a named permission profile cannot be represented, or a replacement would change permissions, use the regular Codex tools. Zero never elevates or automatically replays a failed write.

| Tool | Operation |
| --- | --- |
| `zero_read` | Read up to 16 workspace-relative UTF-8 files with optional inclusive line bounds. Returns the digest of each complete file. |
| `zero_search` | Search up to 16 exact paths or omit paths to search the workspace. Use `regex: true` for Rust regex and `glob: "**/*.rs"` to filter workspace paths. Each file reports the match count, first 50 matching lines and digest. |
| `zero_edit` | Apply up to 32 unique, non-overlapping replacements in one file. Check the prior digest, stage the full result, recheck the source and verify saved bytes after replacement. |
| `zero_shell` | Run a short noninteractive Windows PowerShell command in the verified workspace. Only Full access reuses PowerShell during a turn. |

Repository search returns `files`, `skipped` and `truncated`. It skips ignored and hidden entries, links, node_modules, target and dist. It limits traversal to 64 levels, 50,000 entries and approximately 64 MiB of text. Long matching lines are clipped at 512 characters. Check each file's count for additional matches. Older threads may retain the original explicit-path schema. Start a new thread to get the expanded schema.

Agent commands should use headless modes unless you ask to open a window.
In `zero_shell`, PowerShell starts hidden and `Start-Process` defaults to a
hidden window. Explicit window styles and `-NoNewWindow` still work. Use
`-WindowStyle Hidden` explicitly in one-shot scripts that start with a
`using` statement or `param` block, where PowerShell requires the declaration
to come first. Programs launched directly can manage their own windows.

Full-access zero_shell parses the entire script before execution and rejects common wildcard paths passed directly to rg. Use single-quoted patterns, -LiteralPath and `rg -g '*.rs' pattern src`. Sandboxed PowerShell runs separately. Built-in Codex commands follow their own execution path.

Run `node tools/bench/session-usage.mjs` for local diagnostics. The tools section counts unique completed calls across stored Zero sessions. It separates native file tools, built-in shells, zero_shell and likely build/test runs. Failed commands need recognizable diagnostic output to enter the build/test bucket. Mixed commands or incomplete output can affect classification. Existing per-run command totals still cover built-in commands only.

File tools require regular, unlinked files of at most 1 MiB and limit read and search results to 48 KiB. Sandboxed requests have a 23 KiB input limit including the worker envelope. PowerShell limits output to 64 KiB and defaults to 30 seconds. The maximum is 45 seconds in the sandbox and 120 seconds with Full access. Reusable shell workers expire after 45 idle seconds and close on cancellation, turn completion and shutdown. Treat interrupted commands or lost write confirmations as uncertain. Inspect the working files before retrying.
