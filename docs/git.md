# Git review on Windows

Zero uses the Git CLI in the selected repository root. In a plain folder, use Files. A missing Git executable or a repository subfolder produces a visible reason for unavailable Git actions. GitHub pull requests require a signed-in GitHub CLI and a single GitHub.com push URL on origin.

## Review

Changes shows staged and unstaged paths separately. An untracked file carries `?`. Git reports rename pairs in the form old path to new path. Turn history lists the eight most recent checkpoints for this thread and folder, newest first. Pre-existing status is shown separately from observed byte differences. Changes during a turn may include another writer. An interrupted checkpoint has no restore action.

Files searches names below the open folder. Recursive search skips node_modules, target, dist and .venv unless opened directly. Listings stop at 500 matches or 25,000 entries. Linked paths and Git internals cannot be opened. The viewer handles UTF-8 up to 1 MiB and renders the first 3,000 lines. Use Explorer or Notepad for external inspection.

Select a line number and Shift-click another to comment on a range. A minus sign identifies an old-side line. Review comments stay in memory per thread. **Check files and add to draft** re-reads the referenced view and current file, then hands a validated bundle to the composer. It does not send a message. If the file changes after handoff, recheck it before submitting the draft.

## Engine calls

Call the `git` service with a JSON object containing `cwd`. All paths other than the absolute checkout, destination and recovery paths are forward-slash relative. The main window receives `zero:git` events with `cwd` and `action` after attempted writes and checkpoint boundaries. Refresh authoritative state on notification, including after a failed operation. No startup hook is required.

| Action | Other inputs | Result |
| --- | --- | --- |
| status | | root, identity, branch, head, index digest, changes containing path, from, staged and unstaged. Empty branch means detached. Empty head means unborn. |
| before, after | threadId, runId | Engine only. Pair the calls even on interruption and failure. Returns available, warnings and, when available, id, captured and excluded. |
| history, turn | threadId, plus numeric id for turn | History entries contain id, runId, started and complete. Turn returns initial status, observed rows and coverage gaps. |
| files | path and optional filter | entries, skipped, truncated |
| read, diff | path and mode file, staged, unstaged or turn. Turn also needs threadId and id. | text, revision, head |
| validate | comments containing view inputs and revision | stale paths |
| open, reveal | path | Opens Notepad or selects the path in Explorer. |
| worktrees | | Zero-owned destinations with branch, base, path and ready |
| worktree | branch and optional base | Creates a new branch at a resolved commit, defaults to HEAD. Returns path, newBranch and base. Trusted orchestration can supply an immutable base directly. |
| remove | path, branch, base from worktrees | Removes a clean, inactive owned checkout at its original revision. Retains the branch. |
| restore | path, threadId, id | Recovery copy path |
| stage, unstage | path | Changes the index for one path |
| commit | message | Commits the entire previewed index |
| push | | Pushes the reviewed commit to the same branch on origin |
| prs | | Open pull requests for this branch |
| pr | title, body, base | GitHub pull request URL |

For restore, stage, unstage, commit, push and pr, first append `Preview` to the action name. Display the returned details and repeat the original inputs with the returned `token` only on confirmation. The interactive worktree flow also uses worktreePreview. Refresh and review again after any mismatch. Zero never retries a write automatically. When push or PR creation reports failure the service checks remote state before reporting an outcome. Hooks and configured Git tools inherit local user authority.

## Recovery limits

Checkpoint metadata and deduplicated blobs live in git.sqlite3 under local app data. The database contains sensitive plaintext and is separate from conversation history. Deleting a conversation does not undo files, erase Git history or erase these checkpoints. Each capture scans up to 50,000 Git paths with a 32 MiB unique-content budget, prioritizing dirty paths. It excludes ignored untracked files, common secret paths and detected credential patterns, non-UTF-8 or binary data, files over 1 MiB, links and unavailable files. Secret detection is heuristic. Do not assume all credentials can be detected.

Only modified regular files with verified before and after bytes can be restored. Missing preimages, missing postimages, detected concurrent drift, renames, type changes, conflicts, changed index entries, changed HEAD, changed repository identity and changed live bytes block restore. Checkpoints cannot identify an external editor that wrote during the task. Review the reverse diff first. Recovery copies in the recovery directory are retained for manual inspection. Restore changes file bytes only. It leaves the index, refs and external actions alone. Worktree creation failures retain reservations for inspection and never trigger automatic deletion.

Run `cargo test -p zero git::tests` for disposable repository fixtures. Remote GitHub operations require separate opt-in validation.
