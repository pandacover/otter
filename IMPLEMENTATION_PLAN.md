# Zero implementation plan

**Engineering plan 0.1 · 20 December 2026**

Scope and acceptance criteria live in the [product requirements](PRD.md). The checklists describe the original release gates. Code exists across P0–P6. An unchecked gate still needs some of its proposed validation. The [README](README.md) describes the shipped architecture and limitations.

**Beautiful — Exceptional typography, spacing, animations and interaction design.**

Apply the [design review](#design-review) to the first shell, every user-facing change and every release candidate.

## Delivery strategy

Start with the riskiest question. Can a packaged Tauri window, a useful Svelte workspace and the Rust engine stay under 80 MB together? Establish this before adding large dependencies. Then build one working Codex journey from sign-in through restart, including failure handling. Add convenience features only once the underlying task record is trustworthy.

| Milestone | Depends on | Proposed deliverable | Exit evidence |
| --- | --- | --- | --- |
| P0 | None | Instrumented Windows shell with representative fixtures | Performance baseline, visual references, interaction recording and desktop-shell decision |
| P1 | P0 | One real, resumable Codex task | Packaged smoke run and disconnect tests |
| P2 | P1 | Private alpha for everyday conversations | Populated workspace benchmark and keyboard walkthrough |
| P3 | P2 | Git review and guarded recovery | Disposable repository matrix and before/after manifests |
| P4 | P3 | Windows 1.0 candidate | Concurrent-run soak, upgrade test, release report |
| P5 | P4 | Optional visual workspace | Browser isolation and teardown tests |
| P6 | P4, GitHub integration from P3 | Optional unattended checks | Time simulation, duplicate-event and approval tests |

P5 and P6 can ship independently. Sequence by measured risk and usability. Re-estimate delivery once P0 gives shell costs and P1 gives real integration costs.

## Stack and boundaries

| Responsibility | Initial choice | Reason |
| --- | --- | --- |
| Desktop | Tauri 2, system webview, Rust-owned tray | Single local deployment with explicit window lifetime |
| UI | Svelte 5, TypeScript strict, Vite, Bun, CSS variables and Tailwind utilities | No routing server or global state library required. Use accessible primitives selectively. |
| Content | Markdown parser with raw HTML disabled, sanitized output, lazy Shiki grammars | Keep untrusted output inert. Defer heavy parsing and highlighting until visible. |
| Engine | Rust, Tokio, Serde, typed errors and structured tracing | Separate process supervision and blocking I/O from the UI thread |
| UI transport | Tauri commands for requests, channels for ordered updates | No HTTP server, listening port or WebSocket layer in the desktop app |
| Storage | Bundled SQLite via rusqlite, FTS5, WAL, application-data directory | Local transactions, migrations and search in one store |
| Agent | Installed Codex App Server over stdio | Direct integration with the only supported agent |
| Workspace | Git CLI, native file APIs, optional ripgrep, targeted watchers | Use the user's Git configuration and avoid a permanent repository indexer |
| Testing | Rust tests, Vitest, Svelte Testing Library, Playwright for web fixtures, packaged native smoke harness | Browser fixture tests cannot certify native IPC, memory or process lifetime |

Keep the first workspace small. Suggested layout once P1 lands:

~~~text
zero/
  Cargo.toml                  Rust workspace and release profiles
  apps/desktop/
    src/                      Svelte features, shared controls and typed client
    src-tauri/                OS integration, window and IPC adapters
  crates/
    zero-core/                Commands, runs, approvals, queue and policies
    zero-codex/               Process supervisor, protocol and compatibility
    zero-store/               SQLite, migrations, search and attachment catalog
  tests/fixtures/             Synthetic histories, fake Codex and Git scenarios
  tools/bench/                Repeatable release measurements
~~~

Add a workspace service at P3. Extract separate crates when a boundary needs independent tests or an isolated dependency. Keep all Tauri types out of core. Start with a single desktop binary. A future server could call the same command API, but no daemon or remote transport is required.

## Performance lab

**Reference setup.** Use the available Windows 11 machine first. Record machine model, CPU, RAM, OS build, WebView2 runtime, graphics configuration, power mode, refresh rate, release revision, installer type and Codex version in each report. Pin viewport to 1440 × 900 logical pixels when available and record any deviation. Disable devtools, hot reload and debug logging. Keep normal OS protections enabled.

### Memory experiment

1. Build four release configurations from the same revision. A is a Rust host without a window. B adds a blank Tauri window. C adds the actual sidebar, composer, Markdown and a populated thread. D opens a real Codex session and returns to idle. A–C are required at P0, D at P1.
2. Seed 20 projects, 1,000 threads and 100,000 messages including one 10,000-message thread. Use deterministic mixed prose, code, tool output and attachment references. Open that long thread at its newest message. Load only a bounded page.
3. Use a dedicated WebView2 data directory to identify Zero's process group. Combine host process IDs with WebView2 process information. Include browser, renderer, GPU and utility processes exactly once. Capture Codex and its children, Git and optional previews as separate groups. Report the combined total as well. If attribution fails, mark the sample invalid.
4. On Windows, sum **private working set** bytes across each group, sampled once a second. Use decimal MB. Also record private committed bytes, process count and total working sets as diagnostics. Shared pages may appear in several working sets, so do not add them to the private total. Do not force a trim or minimize the window.
5. Wait 60 seconds after content and background work settle. Sample for 120 seconds. Repeat five independent launches. Use the worst run's p95 for both the visible <80 MB and tray <20 MB gates. In tray mode destroy the window and verify its process group actually releases. For each run divide aggregate process CPU time by elapsed time and logical processor count. Require the mean idle CPU for each run to stay below 0.1% of machine capacity.
6. Repeat after 30 thread switches and 10 window close/reopen cycles. Investigate sustained growth or a final settled median above the first by more than 5 MB. For active work report peak memory and time to settle with Codex included.

**Decision rule.** If B alone exceeds the target, document the runtime floor, check process attribution and compare a minimal native-shell experiment before committing to more UI work. If B passes and C fails, profile the DOM, font and icon payload, grammar bundles, retained messages and IPC buffers. If D fails, track retained output and session maps. Rerun the same fixture. A miss remains visible until the implementation or an explicit product decision resolves it.

### Latency and size

| Measure | Reproduction and gate |
| --- | --- |
| Cold launch | First launch after reboot with installed runtime and existing profile. Record five boots, report each and require all under 800 ms. Record first-ever setup separately. |
| Warm launch | Full app exit and relaunch, 30 trials. p95 under 300 ms. Measure separately from tray restoration. |
| Ready milestone | External launch timestamp to painted sidebar and focusable composer accepting a test keystroke. Report Codex connection readiness separately. |
| Thread switch | 100 alternating saved threads including the long fixture, click to first painted message with correct scroll anchor. p95 under 50 ms. |
| Search | 100 fixed title, phrase and content queries, including no matches. Final keystroke to first correct painted page including debounce. p95 under 50 ms. |
| Rendering | Scroll during a simulated token stream for 30 seconds. On 120 Hz hardware target a frame per refresh. Report p95 frame time, missed frames and stalls over 50 ms. |
| Installer | Measure delivered package bytes under 25 MB. Document system runtime bootstrap and separate Codex download sizes explicitly. |

Store raw samples and a short comparison against the previous release. Use the same local hardware for release gates. Shared CI runners run relative regression checks and cannot independently certify these hardware targets. Use the [PRD stretch goals](PRD.md#performance-and-quality-requirements) for optimization after the primary gates pass.

## Execution contracts

### Codex protocol

Baseline inspected on the development machine with **codex-cli 0.179.0**. The default schema generated by `codex app-server generate-json-schema --out <directory>` contained the methods below. Schema presence does not prove account availability or successful execution. P1 must run a compatibility smoke test and record the tested versions.

| Operation | Wire surface | Required behavior |
| --- | --- | --- |
| Startup | `codex app-server --listen stdio://`, `initialize`, `initialized` | One supervised child on demand. Reserve stdout for newline-delimited protocol traffic. Bound stderr and scrub sensitive values. |
| Identity | `account/read`, `account/login/start`, `account/login/completed`, `account/login/cancel` | Prefer existing authentication. Let Codex own credentials. Confirm identity again after login. |
| Options | `model/list`, `account/rateLimits/read`, `thread/tokenUsage/updated` | Render available choices, cache briefly and handle missing limits gracefully. |
| Conversations | `thread/start`, `thread/read`, `thread/resume`, `thread/turns/list`, `thread/fork` | Persist native thread ID. Prefer ID-based resume and request history incrementally. |
| Work | `turn/start`, `turn/steer`, `turn/interrupt` | Bind steering to the expected turn ID. On mismatch retain the draft and ask which turn should receive it. |
| Live output | `turn/started`, `item/started`, `item/agentMessage/delta`, `item/commandExecution/outputDelta`, `item/completed`, `turn/completed` | Assemble by native item ID, reconcile final content and terminal status. A start response only acknowledges receipt. |
| Decisions | `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`, `item/permissions/requestApproval`, `item/tool/requestUserInput`, `serverRequest/resolved` | Route server requests separately. Validate response shape against negotiated schema. On unsupported requests return an explicit unsupported or safe denial result. |
| Advanced | `thread/compact/start`, `skills/list`, `thread/goal/set`, `thread/goal/get`, `thread/goal/clear`, `thread/goal/updated` | Enable after probing the deployed version. Disable unsupported controls with a reason. Do not simulate goals with an unbounded retry loop. |

Generate a pinned protocol fixture for tests. Restrict implementation to used types and tolerate unknown optional fields. Treat incompatible required fields as a visible version error. Never render raw protocol data as trusted HTML. Verify capability changes after CLI upgrades. [Codex App Server reference](https://developers.openai.com/codex/app-server/)

### Commands and state

The renderer issues typed commands with an operation ID, target ID and expected revision where needed. Core returns an acknowledgement or a structured error with a recovery action. Snapshots include the last committed sequence. Subscribers request changes after that sequence and reload a snapshot if a gap is detected.

| Command group | Key inputs | Invariant |
| --- | --- | --- |
| OpenProject, CreateThread | Selected path, workspace mode, options | Resolve canonical identity in Rust. Reject vanished or out-of-scope paths. |
| Send, Steer, Enqueue | Draft revision, thread, expected turn, attachments | Validate context again at dispatch. Deduplicate UI retries by operation ID. |
| AnswerRequest | Process generation, request ID, thread, decision | Only the currently pending request with matching scope can be answered. |
| StopRun | Run and turn ID | Repeated clicks are harmless. Keep receiving terminal events. |
| ReadThread, Search | Cursor, limit, filter, request generation | Return bounded pages. Ignore stale responses after navigation. |
| RestorePaths, Commit, Push | Workspace ID, expected snapshot and selected paths or destination | Reject changed preconditions. Do not pass arbitrary shell strings from the webview. |

Use one state reducer for every surface. Keep lifecycle, evidence and external effect certainty as separate fields.

~~~text
queued → starting → running ⇄ waiting for input
                      ↓             ↓
                   stopping ←───────┘

Known terminal outcomes       completed | partial | stopped | failed
Unresolved transport loss     needs review → reconcile or record uncertainty
Verification per check        pending | passed | failed | unavailable
~~~

Map native completed, interrupted and failed turns to recorded outcomes. Partial is a Zero-level result when some requested work is confirmed and the remainder cannot complete. An explicit confirmed stop stays stopped even if files changed. Preserve evidence of side effects in every case. A missing final event triggers reconciliation. A late event from a replaced process cannot mutate a new run.

### Persistence

| Data group | Keys and access patterns |
| --- | --- |
| Projects and workspaces | Local UUID, canonical path, repository identity, checkout path, base revision and ownership. Unique writer lease per resolved checkout. |
| Threads and drafts | Local ID, native ID, project, parent, title, flags, last activity, model, effort, draft revision. Index by project and descending activity. |
| Runs and turns | Run ID, thread, parent, native turn ID, state, budget, verification, start and end times, effect certainty. |
| Messages and items | Stable local IDs, native item IDs when available, ordered content blocks, output references. Index by thread and sequence. FTS5 for searchable content. |
| Operations and events | Unique operation ID, stream sequence, dispatch phase, terminal facts and bounded metadata. Unique per-thread sequence. |
| Decisions and queue | Request generation, scope, outcome, expiration, pending draft order and paused reason. Never restore an old live decision into a new session. |
| Attachments and checkpoints | Content hash, size, ownership, path, retention class, references to baseline and post-change versions. |
| Later extensions | Goal state, project guidance, action definitions, schedules, last observed PR revision and deduplication keys. |

Use one background writer, short transactions, foreign keys, a busy timeout and explicit migrations. Keep the database in local app data outside repository sync folders. Apply WAL with durable commits for dispatch and decisions. Backup using SQLite's backup interface before a schema upgrade. Test rollback from the backup. [SQLite WAL behavior](https://www.sqlite.org/wal.html)

**Send order.** Save intent and draft revision → commit dispatching state → write to the child → bind returned IDs → persist terminal evidence. A crash between dispatch and confirmation leaves an ambiguous operation. A local deduplication key cannot establish whether Codex executed it. Read native history and inspect workspace state before offering the user a new action.

**Backpressure.** Coalesce visible deltas on a frame boundary. Start with 50 messages per page, a 200-message live cache per visible thread, 64 KiB inline tool-output tails and a 16 MB aggregate content cache. Spill larger output to capped files with truncation markers. Batch partial text checkpoints at most 250 ms apart and flush final messages immediately. Keep decisions and final lifecycle events on a lossless path. Treat these numbers as tuning inputs for P0–P2.

**Storage failure.** Keep unsaved state visible. Pause new writes to external systems when a required local record cannot be committed. Allow cancellation even if storage is full. Retry local persistence in sequence, never command execution. Offer redacted diagnostics and a user-directed export of unsaved text.

**Attachments and retention.** Use immutable copies for pasted content and explicit, revalidated references for selected project files. Never follow a link outside the agreed scope without a new user selection. Keep app data private to the OS user. SQLite content and checkpoint copies are sensitive local files, with no app-level encryption promised in 1.0. Exclude ignored files and identified secrets from automatic snapshots, mark coverage gaps before a run and never claim they are recoverable. Remove a blob only after all live references are gone. Test deletion, index updates and orphan cleanup against shared attachments.

## Delivery backlog

Complete the slices in order within each phase unless the dependency is explicitly independent. Each slice includes the tests listed alongside it. Story IDs refer to the [PRD](PRD.md#user-stories).

### P0 — Prove the shell

- [ ] **0.1 Bootstrap.** Scaffold Cargo and Bun workspaces, a minimal Tauri app and Svelte renderer. Pin toolchains and lockfiles. Add formatting, Rust checks, strict TypeScript and a clean packaged build. Verify launch from a path with spaces and non-ASCII characters.
- [ ] **0.2 Instrument.** Implement external process sampling, app readiness markers and synthetic data generation. Validate the process inventory against OS tools and deliberately invalidate one missing-renderer sample.
- [ ] **0.3 Render and review.** Define shared type, spacing, color, focus and motion tokens. Build the real sidebar, composer, keyboard focus model and virtualized timeline using synthetic data. Run the [design review](#design-review) and save the first visual references only after correcting visible defects.
- [ ] **0.4 Decide.** Run A–C, profile the largest contributors and publish raw measurements, screenshots and a keep/change decision. Defer large syntax and browser bundles until their cost is measured.

### P1 — A safe first turn

- [ ] **1.1 Storage and reducer · Z06–Z08.** Create initial migrations and a pure run reducer. Test reordered messages, duplicate terminal events, database-full behavior, interrupted writes and reopening a saved thread.
- [ ] **1.2 Process bridge · Z01–Z03.** Resolve the installed CLI, launch without a shell, negotiate, read account and model options and handle sign-in cancellation. Build a fake child that fragments lines, delays replies, emits unknown events and exits mid-request.
- [ ] **1.3 First turn · Z02–Z04, Z08.** Bind a selected directory to a thread, send a persisted intent and stream text, plan items, command output and final evidence. Demonstrate two consecutive turns in a real scratch directory.
- [ ] **1.4 Approval and interruption · Z05–Z06.** Add inline requests, safe denial, user answers and cancellation. Test two overlapping requests, double-clicks, interruption while waiting and a late response to an expired request. Keep real testing read-only until these guards work.
- [ ] **1.5 Recovery and tray · Z07–Z09.** Rejoin from the stored ID, reconcile gaps and destroy/recreate the UI without dropping the active child. Kill the renderer and child separately during a controlled file write. Assert at most one write and no silent resend. Run D and the tray benchmark.

### P2 — Private alpha

- [ ] **2.1 Navigation · Z10–Z12.** Add projects, scratch ownership, grouping, archive and indexed search. Verify exact-message jumps after rename, archive, deletion and index rebuild.
- [ ] **2.2 Composer · Z13–Z15.** Implement draft revisions, attachment checks, stashes, real steering and a durable FIFO queue. Exercise changed files, unsupported types, stale target turns and user interruption just before queue advancement.
- [ ] **2.3 Preferences · Z16–Z19.** Add privacy-preserving notifications, keyboard shortcuts, theme, quota indicators, context controls and storage cleanup. Test deep links to archived threads and cleanup while referenced attachments remain in use.
- [ ] **2.4 Alpha gate.** Package and run the first two reference journeys, keyboard-only navigation, search benchmarks and a 30-minute streaming soak. Verify a disconnected app can browse saved history. Report remaining compatibility limits.

### P3 — Git and safe restoration

- [ ] **3.1 Read-only inspection · Z20–Z22.** Parse machine-readable Git status with NUL-delimited paths. Capture HEAD, index, working files and untracked paths before work. Render separate staged, unstaged and turn views. Test Unicode, spaces, renames, CRLF, binaries and files removed during review.
- [ ] **3.2 Isolation · Z23.** Resolve a base commit, reserve a unique branch and directory, create a worktree and persist ownership. Fail safely on existing paths, stale locks and partial creation. Reject cleanup when work, edits or unpreserved commits remain.
- [ ] **3.3 Checkpoints · Z24.** Before a writable turn, retain bounded preimages for eligible files including dirty content. Record after-hashes. Offer selective worktree restoration only when the index, repository identity and selected after-hashes still match. Stage a recovery copy first. Block unsupported symlinks, submodules, oversized files, renames and concurrent changes until separately covered. Never use a blanket reset or clean.
- [ ] **3.4 Delivery · Z25.** Preview the exact staged set and prohibit unrelated staged content from silently joining the commit. Recheck branch and destination before push. Support GitHub through authenticated tooling. On ambiguous network failure, inspect remote state before offering another attempt. Confirm failures preserve local work.
- [ ] **3.5 Git gate.** Compare before/after byte manifests, index entries and refs for every fixture. Verify conversation rollback alone never claims to restore files. Exercise missing Git and a non-repository folder.

### P4 — Coordination and release

- [ ] **4.1 Scheduler · Z26–Z27.** Start with two active independent runs by default. Reserve writable checkouts by canonical identity. Model parent and child tasks explicitly. Distinguish observable Codex-native subagents from Zero-managed threads. Do not promise independent controls for native children without protocol support.
- [ ] **4.2 Forks and comparisons · Z28, Z32.** Implement forked context and read-only side questions. Use two owned worktrees from one immutable base for comparisons. Test that stopping one leaves the other running and the original draft intact.
- [ ] **4.3 Goals · Z29.** Map active, paused, blocked, usage-limited, budget-limited and complete statuses from Codex. Record objective and limits before enabling. Respect native pause and clear semantics. Test a blocked goal, unavailable API, budget exhaustion and repeated restart without duplicate work.
- [ ] **4.4 Repeatable work · Z30–Z31.** Expose explicit project instructions, skill discovery and named commands. Bind trust to project, executable, arguments, working directory and definition revision. Invalidate permission on any change. Test a changed script and a folder alias.
- [ ] **4.5 Candidate gate.** Run all reference journeys, performance lab, fault matrix, upgrade tests and an eight-hour mixed-workload soak. Build a Windows installer, verify clean install and uninstall, retain user data unless deletion is requested and document signing status.
- [ ] **4.6 Windows updates · Z39.** Build and release Windows x64 only. Publish the version-signed NSIS installer and update feed together. Check for updates in Settings, revalidate immediately before installation and block restart when a task is active. See [release procedure](docs/updates.md).

### P5 — Visual context

- [ ] **5.1 Preview · Z33.** Spike a dedicated unprivileged view, separate storage and restricted navigation. Validate resize, element selection, focus transfer and full teardown. If platform APIs differ, specify platform support instead of falling back to privileged rendering.
- [ ] **5.2 Capture · Z34.** Implement explicit target selection, recording indicator, annotation, preview and discard. Test cancellation and temporary-file cleanup.
- [ ] **5.3 Visual replies · Z35.** Isolate generated HTML from the app origin, filesystem, credentials, downloads and native IPC. Test blocked navigation, malicious markup, runaway scripts and repeated close/reopen. Rerun visible-idle measurements after teardown.

### P6 — Automation

- [ ] **6.1 Scheduler · Z36.** Persist next occurrence, time zone, active lease and missed-run policy. Run while Zero is open or resident in the tray. Test sleep, clock changes, daylight-saving transitions and simultaneous triggers with a fake clock.
- [ ] **6.2 PR watch · Z37.** Correlate repository, PR, head revision and event identity. Bound poll frequency and retries, stop on terminal state and require explicit write scope. Test duplicate alerts and a force-pushed head.
- [ ] **6.3 Workflows · Z38.** Implement named steps, budgets, approval pauses, stop conditions and a durable activity record. Crash between steps and verify an uncertain write is never replayed.

## Quality gates and release operations

### Design review

Use the [PRD design standard](PRD.md#design-standard) to judge the result. For P0 and each release candidate, review the packaged app in light and dark themes at 100%, 150% and 200% display scaling. For individual changes, repeat the affected scenarios.

1. **Inspect still frames.** Capture the empty workspace, a long technical answer, active streaming, a pending approval and a failed run with recovery options. Check hierarchy, line wrapping, alignment and contrast at wide and narrow widths.
2. **Review interactions at normal speed.** Record a short walkthrough. Type a draft, switch threads, return, scroll up during streaming, open a panel and close it with Escape. Check for flicker, focus loss, scroll jumps, delayed feedback and interrupted typing. Repeat with reduced motion.
3. **Compare and correct.** Compare with the last accepted screenshots and recording. Explain intentional visual changes. Fix defects and recapture the affected states before marking the work complete. A screenshot comparison alone cannot verify timing or feel.

### Release checks

| Failure injected | Required observation |
| --- | --- |
| CLI unavailable, unauthenticated or incompatible | Local projects and history still open. A specific repair action replaces a broken Send button. |
| Child exits after receiving a write | No second dispatch. The run needs review until evidence resolves it. |
| User stops while approval is open | Request expires, queued work pauses and stale answers cannot authorize a later operation. |
| Database is locked, full or migration fails | Saved history remains readable where possible. No false saved state. Recovery never resets the store silently. |
| Renderer crashes while the engine streams | Recreated UI restores committed sequence and reconciles the live tail without duplicating messages. |
| Folder is moved or shared by two aliases | Sending is blocked until the correct location is known. One checkout cannot acquire two writer leases. |
| External edit occurs after preview | Restore, commit or push stops on mismatched relevant preconditions and offers a refreshed preview. |
| Generated HTML attempts a native command | No privileged handler can run from the preview. |

**Every change** — Format, lint, type-check, run fast unit and fixture integration suites, validate migrations and build the touched targets. Use deterministic fake Codex sessions in CI. Keep real credentials and personal project paths out of fixtures.

**Every candidate** — Run packaged native tests and the performance lab on the reference machine. Use a separate profile, local disposable Git remote and a dedicated opt-in Codex smoke directory. Capture version, pass/fail evidence, open risks, installer size, signing status and upgrade/rollback steps. Keep a previously working installer and a compatible database backup.

**Diagnostics** — Log correlation IDs, durations, counts and error categories by default. Exclude message bodies, secrets, command output and raw paths. Let the user inspect an export before sharing. Apply explicit [Tauri capabilities](https://v2.tauri.app/security/capabilities/) and validate privileged requests in Rust. Use [Tauri channels](https://v2.tauri.app/develop/calling-rust/) for live output and the [WebView2 process model](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-model) for accounting.

## First implementation handoff

Start with **0.1–0.4 only** as the first engineering milestone. The deliverable is a packaged, measurable shell with a realistic populated conversation, benchmark fixtures, a reproducible report and a recorded shell decision. Do not spend that milestone implementing Git, remote services or live model calls. Once the shell decision is recorded, proceed to the first real task in P1.
