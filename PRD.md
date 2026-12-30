# Zero

**Product requirements · Draft 0.1 · 20 December 2026**

Zero is a lightweight desktop workspace for directing Codex, reviewing its work and picking up where you left off. A developer should be able to close the window during a long task, come back to a specific decision or result, and understand exactly what changed.

**Beautiful — Exceptional typography, spacing, animations and interaction design.**

This is a release requirement from the first working shell onward. The [design standard](#design-standard) applies to every screen and interaction.

**Companion document** — [Implementation plan](IMPLEMENTATION_PLAN.md)

## Problem statement

A developer working across several repositories and quick prototypes loses time reconstructing context. Which task touched this checkout? Did the command run? Is the agent waiting for input? Which tests passed? Can the last change be undone safely?

Today those answers can be scattered across conversations, shell output, Git and the filesystem. Keeping every tool open also costs memory on a machine already running builds and browsers. Zero should consolidate the decisions a developer needs to make and stay small when idle.

## Solution

Give each task a durable thread tied to a specific folder, Codex session and record of activity. Make the next decision visible. Keep the conversation readable while tool output streams. Review the resulting changes against the starting state, retain evidence of verification and let the developer open any file in their preferred editor.

**Primary user** — A solo developer on Windows building desktop software, web projects and prototypes, often with several tasks in progress. Zero currently targets Windows x64 only.

**Primary outcome** — From a fresh install with Codex available, the developer can sign in, open a project, delegate a change, handle an approval, inspect the diff and test result, restart Zero and continue the same thread without resending the task.

### Product decisions and assumptions

| Status | Decision |
| --- | --- |
| Agreed direction | Codex only. Rust engine and Svelte UI. Low idle memory is a product requirement. |
| Explicit exclusions | No embedded code editor, interactive terminal, physical Android integration or mobile app. |
| Proposed defaults | Tauri 2, one native application process plus system webview processes, local SQLite, existing Codex installation and Git CLI. Validate the shell in P0. |
| Proposed release boundary | P2 is a usable private alpha, P3 adds safe change review, P4 is the 1.0 candidate. P5 and P6 are separately shippable expansions. |
| Operating model | Local history and orchestration. Codex still uses its configured service. No Zero account, cloud sync or inbound network listener required. |

## Release scope

| Phase | What becomes possible | Required to advance |
| --- | --- | --- |
| P0 · Feasibility | Launch and measure a representative shell | Publish the baseline and resolve any memory miss before expanding the UI |
| P1 · First task | Run and resume a real Codex conversation in a chosen folder | Authenticate, stream, request approval, stop and recover safely |
| P2 · Private alpha | Work across projects and long conversations | Find a past decision, steer or queue instructions and restore drafts |
| P3 · Daily use | Inspect and manage filesystem and Git changes | Preserve pre-existing edits through review, isolation and selective restore |
| P4 · 1.0 candidate | Coordinate independent tasks and bounded goals | Prove isolation, restart behavior and performance on a populated installation |
| P5 · Visual tools | Give Codex visual context and inspect running projects | Keep untrusted content separate from privileged UI |
| P6 · Automation | Run repeatable checks and follow pull requests | Demonstrate bounded retries, explicit permissions and an audit history |

P0–P4 define the proposed 1.0 contract. Each numbered story below has an observable acceptance condition. Later stories describe intended follow-up work and do not block 1.0.

## User experience

### Design standard

The conversation should be the easiest thing to read. When Codex needs a decision, the developer should immediately see what will happen, where it will happen and how to respond.

| Quality | What a reviewer should see |
| --- | --- |
| Typography | A consistent type scale distinguishes the answer, supporting details and code. Long paths, dense diffs and error messages stay legible without overwhelming the conversation. |
| Spacing | Related controls sit together. Prompts, responses and tool summaries have a clear rhythm. The composer, messages and review panel retain deliberate alignment as the window resizes. |
| Animation | Motion explains a change, such as where a panel opened or which task finished. Streaming never shifts the passage being read. Reduced motion preserves the same cues without movement. |
| Interaction | Hover, focus, pressed, disabled and pending states are distinct. Keyboard and pointer actions give immediate feedback. Closing a panel returns the user to the same draft, selection and reading position. |

### The workspace

| Surface | Default behavior |
| --- | --- |
| Left sidebar | Search, new task, pinned projects and recent threads. Group by project. Show meaningful text for running, waiting, failed and unread results. Keep idle rows quiet. |
| Conversation | Centered reading column, selectable Markdown, compact tool summaries, expandable command output, inline approval cards and a persistent composer. |
| Context panel | Collapsed by default. Open Activity, Changes or Files beside the conversation. Preserve the selected file and scroll position per thread. |
| Composer | Show folder or worktree, model, effort and active permission scope. Keep attachments, queued instructions and the Stop control accessible while streaming. |
| Command palette | Search across projects and messages, jump to active tasks, run named actions and change settings. Show shortcuts next to their actions. |
| Settings | Codex status, storage, appearance, shortcuts, notifications and diagnostics. Advanced options stay out of the initial setup. |

At narrow widths, panels become overlays. Returning from an overlay restores focus. Use typography, spacing and dividers for hierarchy. Reserve icons and color for actions and state. Support light and dark system themes, keyboard navigation, visible focus, reduced motion, accessible labels and 200% scaling. Avoid announcing each streamed token to screen readers.

### Three reference journeys

**First fix.** Open Zero → select a folder → confirm the Codex account → ask for a fix → review an approval with the command and folder visible → see a passing or failing check → inspect changed lines → open a file externally. No project configuration is required.

**Return after interruption.** Reopen Zero → see the last saved answer and an interrupted task → inspect the last confirmed operation → compare current files with the last checkpoint → choose whether to continue. If a write may have happened, Zero explains what remains unknown.

**Two approaches.** Start from a named Git revision → create two isolated tasks with different Codex settings → inspect their results and checks independently → choose which branch to keep → clean up only the disposable workspace. Uncommitted main-checkout changes stay in place.

## User stories

### P1 — Run a task safely

| ID | Story | Acceptance condition |
| --- | --- | --- |
| Z01 | As a developer, I want Zero to recognize my Codex setup so I can start quickly. | Show detected version, sign-in state and a repair action for missing, incompatible or signed-out installations. Existing valid sign-in needs no new credentials. |
| Z02 | As a developer, I want to choose the working folder so I know where the agent can act. | Show the resolved path before first send. A plain folder works. A missing path blocks sending and offers relocation. |
| Z03 | As a developer, I want to select a model and effort so I can control each task. | Offer supported combinations from Codex. Keep the selection per thread. Explain unavailable choices before sending. |
| Z04 | As a developer, I want readable live responses so I can follow progress. | Render text, code, tool status and plan updates incrementally. Scrolling up suspends auto-follow. Jump to latest restores it. |
| Z05 | As a developer, I want to approve sensitive operations with context so I understand their impact. | Show the requesting thread, scope, proposed action and available decisions. Resolve once. Declining never silently expands permissions. |
| Z06 | As a developer, I want to stop a run so I can regain control. | Acknowledge the click immediately, show stopping until confirmed, retain output and distinguish interruption from failure or lost contact. |
| Z07 | As a developer, I want durable conversations so restarting does not lose work. | Restore saved messages and activity in order. Resume the matching Codex thread or explain why only local history is available. Never repeat a sent prompt automatically. |
| Z08 | As a developer, I want to inspect what ran so I can judge the result. | Expand commands, working folders, output and exit codes when available. Mark truncated output and unavailable evidence. A finished turn alone never earns a passing-test label. |
| Z09 | As a developer, I want to understand window close behavior so long tasks survive intentionally. | During work, offer Keep running, Stop and quit, or Cancel. Keep running leaves a visible tray entry and releases the main webview. Explicit quit ends the application. |

### P2 — Manage daily work

| ID | Story | Acceptance condition |
| --- | --- | --- |
| Z10 | As a developer, I want projects and scratch tasks so an experiment can start without a repository. | Create a named scratch folder in app data, reveal its location and promote it to a project without losing history. Archiving never deletes files. |
| Z11 | As a developer, I want to organize threads so urgent work stays visible. | Rename, pin, group, archive, restore and filter threads. Waiting requests remain discoverable even if the thread is hidden. |
| Z12 | As a developer, I want global search so I can recover an earlier decision. | Ctrl+K finds project names, thread titles and message content. Selecting a match opens that message with surrounding context. Archived results are labeled. |
| Z13 | As a developer, I want to attach files and images so I can show the problem. | Preview removable attachments before send. Show unsupported types and size limits. Missing or modified references require review before submission. |
| Z14 | As a developer, I want separate steering and queuing so I control when feedback applies. | Steer targets the current turn. Queue starts after successful completion. Edit, reorder or remove pending messages. Stop, failure, restart or uncertainty pauses the queue. |
| Z15 | As a developer, I want per-thread drafts so switching tasks never discards an idea. | Restore text and valid attachment references after switching or restarting. Offer named stashes and a way to discard them. |
| Z16 | As a developer, I want useful notifications so I can leave a running task. | Notify once for input, completion or failure when unfocused. Clicking focuses the correct thread. Default notification text omits prompt and output content. |
| Z17 | As a developer, I want control over local data so I can maintain a private machine. | Display storage use, choose retention for disposable logs and remove local history with a scope preview. Explain separately what Codex and Git retain. |
| Z18 | As a developer, I want shortcuts and display settings so the workspace fits how I work. | Navigate threads, search, send, stop and open Changes by keyboard. Detect conflicting bindings. Persist theme, font size and panel preferences. |
| Z19 | As a developer, I want to see usage and context so I can plan longer work. | Show reported token use, limits and reset times where available. Label missing data. Explain context compaction before manual invocation. |

### P3 — Review and control changes

| ID | Story | Acceptance condition |
| --- | --- | --- |
| Z20 | As a developer, I want a read-only file view so I can inspect code without changing tools. | Browse, search, copy paths and open locations externally. Handle binary, oversized and missing files explicitly. |
| Z21 | As a developer, I want a trustworthy diff so I can distinguish my edits from the task. | Separate pre-existing changes, observed turn changes and the current working tree. Flag concurrent changes with uncertain attribution. Include untracked files and renames. |
| Z22 | As a developer, I want inline review feedback so I can request precise corrections. | Bundle comments with path, revision and selected lines. Warn when the underlying content changed before send. |
| Z23 | As a developer, I want isolated worktrees so concurrent tasks cannot overwrite each other. | Show base revision, branch and destination. Explain that uncommitted edits are excluded. Refuse cleanup of active or dirty worktrees. |
| Z24 | As a developer, I want selective restoration so an unwanted edit can be reversed safely. | Preview supported paths and preserve initial staged and unstaged changes. Block ambiguous or externally modified paths. Explain that external actions cannot be undone. |
| Z25 | As a developer, I want to ship selected changes so review leads to a commit. | Preview exact commit contents and destination, recheck state on confirmation, allow push and PR creation through configured GitHub tooling. Preserve local work on authentication or hook failure. |

### P4 — Coordinate Codex work

| ID | Story | Acceptance condition |
| --- | --- | --- |
| Z26 | As a developer, I want several independent runs so work can proceed in parallel. | Display live, queued and waiting tasks together. Start independent threads without a global cap. Reserve files for writers that share a checkout. Stop one run without affecting another. |
| Z27 | As a developer, I want to delegate bounded subtasks so I can separate investigation, implementation and review. | Show parent, scope, permissions, result and outstanding requests for each child. A child cannot acquire broader permissions through delegation. |
| Z28 | As a developer, I want a side conversation or fork so I can explore alternatives. | Preserve the original draft and history. Identify the fork point and inherited context. Side questions default to read-only. |
| Z29 | As a developer, I want a measurable goal so Codex can continue across turns. | Display objective, budget, state and available controls. Pause on required approval or depleted budget. Show verification evidence separately from a goal completion claim. |
| Z30 | As a developer, I want reusable project guidance so repeated tasks follow my conventions. | View, edit, disable and remove explicitly saved guidance. Show which instructions and available skills are included. No silent extraction of durable memory. |
| Z31 | As a developer, I want named project actions so I can repeat builds and checks. | Preview command, working directory and trust source. Require review of changed repository-defined actions. Capture outcome and bounded logs in Activity. |
| Z32 | As a developer, I want to compare two Codex approaches so I can choose one. | Launch on the same base in separate worktrees. Show each diff, verification result and usage. Keep selection and integration explicit. |
| Z39 | As a developer, I want to update Zero without manually replacing my installation. | Settings shows the current version, checks the Windows release feed and offers an explicit install and restart. Reject invalid signatures, stale updates and updates during active tasks. Preserve workspace data. |

### P5–P6 — Follow-up releases

| ID | Story | Acceptance condition |
| --- | --- | --- |
| Z33 | As a developer, I want an on-demand browser so I can inspect a running application. | Open a URL, resize the viewport, select an element and attach its context. Closing releases the preview and its resources. |
| Z34 | As a developer, I want screenshots and recordings so I can explain visual bugs. | Choose a target, see an active capture indicator and review, annotate or discard before sending. |
| Z35 | As a developer, I want interactive visual answers so I can evaluate alternatives. | Render self-contained diagrams and mockups in a restricted surface without privileged IPC, app credentials or implicit network access. |
| Z36 | As a developer, I want scheduled checks so I can return to actionable findings. | Show next run, time zone, permission profile and history. Skip overlapping or missed runs by default. Explain when the host must remain awake. |
| Z37 | As a developer, I want Zero to watch a PR so failures return to the originating task. | Deduplicate events by revision and check. Stop on close, merge or manual removal. Require explicit authorization for actions beyond reporting. |
| Z38 | As a developer, I want repeatable workflows so checks can lead to review. | Run a bounded sequence of named actions with stop conditions, approval gates, cancellation and a result per step. |

## Implementation decisions

### Ownership and recovery

| Component | Owns | Contract |
| --- | --- | --- |
| Desktop shell | Window, tray, file pickers, notifications and shortcuts | A window can disappear without destroying active work. |
| Svelte workspace | Views, scroll anchors, drafts in progress and local interaction | Rebuild from a snapshot and ordered updates. The renderer has no generic shell interface. |
| Rust engine | Commands, lifecycle, budgets, permissions and work scheduling | Validate every action against current task state and return a typed result. |
| Codex bridge | Child process, protocol negotiation, authentication and event translation | Preserve native IDs, report unsupported features and reject stale requests. |
| Local store | Thread index, durable history, drafts, search and retention | Acknowledge saves only after commit. Expose failures and recoverable gaps. |
| Workspace services | Resolved paths, Git, checkpoints and external editor handoff | Recheck scope and revision before a mutation. Expose conflicts to the user. |

**Vocabulary.** A project points to a folder. A thread is the persistent task conversation. A turn is one Codex request and its resulting items. A run tracks Zero's execution of a task and can span turns under a goal. A checkpoint describes recoverable local file state. A fork copies conversation context, while a worktree isolates files.

**Status contract.** Pending, running, awaiting input and stopping are live states. Completed, partial, stopped and failed describe known outcomes. A connection loss with an unresolved operation shows **Needs review** until reconciled. A completed turn and a verified goal are separate facts. All surfaces show the same outcome.

**Authority.** Codex owns its conversation context and authentication. Zero owns its local timeline, drafts, queue, UI settings and audit history. Git and the filesystem determine the actual checkout state. A local history deletion cannot promise deletion elsewhere.

**Permissions.** Use Codex's supported sandbox and approval controls. Default to the least permissive usable workspace configuration with explicit escalation. Respect stricter machine policy. Display effective limits before dispatch. Never accept a new permission scope solely because content in a file or webpage requested it.

**Failure behavior.** When a child exits, the store fills or the UI disconnects, keep acknowledged work visible. Pause new dispatch if durable intent cannot be recorded. Preserve the user's draft. Reconcile against native history and disk before offering a fresh action. Never silently replay a write, answer an expired approval or claim success from missing evidence.

## Performance and quality requirements

These are proposed engineering targets. No Zero build has been benchmarked. Use the [measurement protocol](IMPLEMENTATION_PLAN.md#performance-lab) for release decisions.

| Measure | Target | Stretch |
| --- | ---: | ---: |
| Visible idle memory, populated workspace | <80 MB | <50 MB |
| Tray idle memory, window destroyed and no active work | <20 MB | <10 MB |
| Idle CPU, normalized to whole machine | <0.1% | No periodic application wakeups without a reason |
| Cold launch to usable composer | <800 ms | <400 ms |
| Warm launch to usable composer | <300 ms | <150 ms |
| Switch to saved thread | <50 ms | <16 ms |
| Indexed search to first page | <50 ms | <20 ms |
| Installer download | <25 MB | <15 MB |
| Scrolling on a 120 Hz display | 120 fps target | Match higher native refresh rates where practical |

Memory includes Zero and its UI webview process group. Report Codex, builds and optional previews separately **and** show combined consumption. A blank screen, minimized window or suspended renderer does not qualify as visible idle.

### Release scorecard

- The packaged app passes the [design review](IMPLEMENTATION_PLAN.md#design-review) in light and dark themes, including waiting, failure and recovery states.
- All P1–P4 acceptance journeys pass on the Windows reference machine in a packaged release build. Every exclusion or target miss is explicit.
- A returning user can find a saved decision and resume the correct folder in three interactions after opening search.
- No lost acknowledged messages, duplicated dispatches, cross-thread approvals or unintended file reversions in the fault suite.
- A 10,000-message thread remains navigable. Opening it never loads the entire transcript into the DOM.
- Keyboard-only completion of the primary journey, with verification at 100%, 150% and 200% display scaling.
- No prompts, file contents or credentials in default diagnostics. Collect performance evidence locally.

## Testing decisions

Test the behavior a developer can observe, including what remains on disk after failure. Use a deterministic Codex simulator for rare races, disposable Git fixtures for mutations and a small real-Codex smoke test for compatibility. Compare packaged app behavior against the same scenarios after restart. The workspace is new, so the first test fixtures establish the reference behavior.

The [implementation plan](IMPLEMENTATION_PLAN.md) assigns each story to a delivery slice and defines failure tests for the shell, engine, bridge, persistence, Git, UI and automation.

## Out of scope

- Other providers, provider switching, provider comparison and a generalized provider SDK.
- An embedded editor, interactive terminal, physical Android control or a mobile application. Read-only viewing and agent-run commands remain supported.
- A hosted backend, cloud synchronization, team permissions, remote access and an always-on daemon for 1.0.
- Silent background writes, automatic merges, guaranteed reversal of external actions and unrestricted execution of generated HTML.

## Further notes

Voice input, custom themes, split windows, WSL-native execution and remote environments remain candidates after evidence of demand. P0 decides whether the Tauri shell meets the memory target. P1 determines the supported Codex version range. P3 determines which file types can be restored safely. Publish those results before promising wider support.
