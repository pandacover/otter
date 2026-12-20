# Project automation on Windows

Open a project thread and choose **Automation**. Zero keeps definitions, grants, explicit guidance, watches, run reservations and local logs in `automation.sqlite` in the app data folder. The database can contain command arguments and output. Keep credentials out of commands. The Activity tab lists the latest 100 events for this project. Open an event to see its evidence. **Add to composer** copies a draft with up to 8,000 trailing characters. Review it before sending.

## Actions

Choose **New action**, give the check a name and enter a Windows executable such as `bun.exe`. Put each argument on its own line. For example, enter `run` on the first line and `check` on the second. Leave the folder empty for the project root. Save, inspect the resolved program, arguments, folder and tracked files, then choose **Trust this revision** and **Run now**.

Local actions accept absolute DOS executable paths or names on PATH. Repository actions use executable names on PATH. Zero uses a direct Windows process with standard argv quoting and no interactive input or implicit shell. Use an executable rather than a batch file. The executable, including an interpreter if selected, can run arbitrary code as your Windows user with filesystem and network access. Codex sandbox controls do not apply to these commands.

Projects can define up to 32 actions in a UTF-8 JSON array at `.zero/actions.json` (64 KiB maximum). For example, a project with a `scripts/check.js` file can use

```json
[
  {
    "name": "Check project",
    "exe": "node.exe",
    "args": ["scripts/check.js"],
    "folder": "",
    "inputs": ["scripts/config.json"]
  }
]
```

The working folder must be inside the project. List other files that affect execution under `inputs`, relative to the working folder. Each must exist. Omit `inputs` if none are needed. The limits are 64 arguments, 16 additional inputs and 16 KiB per serialized definition. Individual checked files can be up to 512 MiB. Direct relative file arguments and the working folder’s `package.json` are checked automatically. Review indirect dependencies, environment settings and compound arguments yourself. Zero cannot infer every file a tool may load or prevent an external process from changing files during launch.

Trust covers the canonical project and folder, source, definition, executable path and contents, checked files and the full repository action file when applicable. Refresh to inspect changes. Zero checks again before each step and after an approval. A mismatch blocks execution. Revoking trust or approving a new revision invalidates existing workflow references. Rebuild affected flows after reviewing changes. Removing a local action preserves its history. Edit repository definitions in the checkout.

## Flows

Choose up to eight trusted actions in order. Enable **Ask before running** for steps that need a decision. Approve each request in its originating thread or choose **Stop workflow**. Uncheck **Stop on first error** to continue after a failed command and receive a partial result. A timeout, cancellation, trust failure or uncertain exit always stops the sequence. Each step has five minutes and each run has twenty minutes including approval time. A Windows job object contains descendants. Each output stream keeps its last 30 KiB with a truncation marker.

Manual runs use the current thread. Scheduled runs use the thread that created the schedule. Select an interval, a first run in UTC and explicitly allow recurring Windows commands. Daily and weekly schedules follow elapsed UTC time, so local display times can shift with daylight saving. Keep the PC awake with Zero open or in the tray. No service wakes a sleeping computer. Zero skips occurrences while closed, more than 45 seconds late, or blocked by another writer or the two-run automation limit. It never queues catch-up commands. Removing a schedule prevents future runs. Stop an existing run separately.

The run and each dispatch are recorded before execution. If Zero exits mid-run it retains the last recorded step, expires approvals and marks the run **Needs review** on restart. An interrupted schedule is paused. Inspect files, logs and any external effects before creating a new schedule. No interrupted step is replayed.

## Pull request watches

Install GitHub CLI under Program Files or LocalAppData/Programs in the GitHub CLI directory, then sign in with `gh auth login`. Paste a public or accessible private `https://github.com/owner/repository/pull/42` URL under **PRs**. Zero calls only `gh pr view` and reports failures back to that thread. It never writes comments, retries checks, pushes, merges or sends a Codex request.

Watches check every two minutes while Zero runs. Up to 20 watches can be active, with at least five seconds between requests. A request times out after 25 seconds. Failures back off for two, four and eight minutes before pausing on the fourth consecutive failure. Fix access or connectivity, then resume explicitly. Failures are reported once per watch, head revision and workflow/check name or status context. A new head starts fresh. Closing, merging or removing the watch stops polling.

## Guidance

Only explicitly saved, enabled instructions are returned by `guidance` for the canonical project. Save up to 16 KiB, disable inclusion while retaining the text, or remove it. This does not erase instructions already sent to Codex. Zero lists local `SKILL.md` entries in project or user `.agents/skills` and `.codex/skills` folders, respecting `CODEX_HOME` for the user Codex folder. Selecting a skill adds a reference to the composer. Codex controls its own discovery and loading.

## Integration and tests

Initialize once per app profile with `automation::init`. The shell uses `active()` for tray decisions, `running()` for active commands and `shutdown()` on exit. The service accepts `cwd` for reads and `threadId` for changes. The `guidance` read returns `{text: string}` with an empty string when disabled. Use `context`, `actions`, `list` and `detail` for the panel. Changes use `saveGuidance`, `saveAction`, `trust`, `revoke`, `removeAction`, `saveJob`, `removeJob`, `run`, `approve`, `cancel`, `watch` and `unwatch`. The `zero:automation` event carries a kind, project, originating thread ID and event metadata where available. Read logs on demand by activity ID.

Run `cargo test --locked -p zero automation::` on Windows. Tests use local child processes, disposable SQLite stores, simulated times and fixture PR responses. Live GitHub credentials and Codex are unnecessary.
