# Git review on Windows

Zero uses the Git CLI in the selected repository root. In a plain folder, use Files. A missing Git executable or a repository subfolder produces a visible reason for unavailable Git actions. GitHub pull requests require a signed-in GitHub CLI and a single GitHub.com push URL on origin.

## Review

The thread card reads the local checkout on demand. Its line counts compare tracked files with the local copy of the current branch’s upstream or with `HEAD` if the branch has no upstream. They include staged and unstaged edits. No remote fetch or checkpoint is needed. Untracked files are listed separately in Changes.

Changes shows staged and unstaged paths separately. An untracked file carries `?`. Git reports rename pairs in the form old path to new path. Turn history lists the eight most recent checkpoints for this thread and folder, newest first. Pre-existing status is shown separately from observed byte differences. Changes during a turn may include another writer. If an end snapshot is missing, review compares the starting files with the current checkout. Later edits may be included. Refresh if the checkout changes. This temporary comparison never creates a historical snapshot or enables restore. Expired checkpoints are marked in the conversation when Zero prunes them.

Use **Diff source** to compare the current branch with its common ancestor with a base branch, or to inspect a single commit against its first parent. The first commit compares against an empty tree. Both modes exclude uncommitted changes. Renamed files appear as deletion and addition in these committed comparisons.

Files searches names below the open folder. Recursive search skips node_modules, target, dist and .venv unless opened directly. Listings stop at 500 matches or 25,000 entries. Linked paths and Git internals cannot be opened. The viewer handles UTF-8 up to 1 MiB and renders the first 3,000 lines. Chat links and the review panel use a shared file menu for preview, copy, reveal and opening the current file in a trusted editor. Select Notepad, VS Code or Cursor under **Settings → Workspace**. VS Code and Cursor use standard Windows installation paths and accept line links. A line in a historical diff can refer to different text in the live file.

Select a line number and Shift-click another to comment on a range. A minus sign identifies an old-side line. Review comments stay in memory per thread. **Check files and add to draft** re-reads the referenced view and current file, then hands a validated bundle to the composer. It does not send a message. If the file changes after handoff, recheck it before submitting the draft.

## Conversation rewind

Use the message menu to preview a rewind. **Edit from here** keeps all files. File restoration needs a writable task, an idle checkout and a retained pair of checkpoints for every affected run. Zero keeps up to eight checkpoints per task and folder. Previews identify files to restore, recreate or delete. A file that appeared during a turn can be deleted by the rewind. Always review that list, especially if another application was editing the checkout.

The restore follows each file's recorded changes in order. A mismatch between turns, a changed live file or changed Git state blocks restoration. Ignored files, detected secrets and paths without adequate coverage stay untouched. For overlapping tasks, only verified native edits with a complete chain of matching file hashes can be restored. A later unrelated edit to a different file stays in place. File restore leaves commits and the Git index alone.

Zero saves the previous file contents under `recovery/<id>/files` in its local app data folder before applying the first change. **Show backup** reveals the folder after a successful restore. The `manifest.json` lists the checkout root, file hashes and paths that were absent before the operation. Review the live files against this backup before any manual recovery. A failed history update triggers a checked attempt to reverse the file changes. A crash or an interrupted restore can require manual review.

## Engine calls

Call the `git` service with a JSON object containing `cwd`. All paths other than the absolute checkout, destination and recovery paths are forward-slash relative. The main window receives `zero:git` events with `cwd` and `action` after attempted writes and checkpoint boundaries. Refresh authoritative state on notification, including after a failed operation. No startup hook is required.

| Action | Other inputs | Result |
| --- | --- | --- |
| status | | root, identity, branch, head, index digest, changes containing path, from, staged and unstaged. Empty branch means detached. Empty head means unborn. |
| before, after | threadId, runId | Engine only. Pair the calls even on interruption and failure. Returns available, warnings and, when available, id, captured and excluded. |
| history, turn | threadId, plus numeric id for turn | History entries contain id, runId, started and complete. Turn returns initial status, observed rows and coverage gaps. |
| files | path and optional filter | entries, skipped, truncated |
| compareRevision | mode branch or commit, reference | baseId, headId and committed rows |
| read, diff | path and mode file, staged, unstaged, turn, live, branch or commit. Turn and live need threadId and id. Live checks liveHash. Branch and commit take baseId and headId. | text, revision, head |
| checkpointStorage | No cwd required | count, bytes of deduplicated file data, orphaned count |
| purgeDeleted | confirmed true and optional threadId. No cwd required. | Number of deleted checkpoints. Only affects deleted tasks. |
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

Checkpoint metadata and deduplicated blobs live in git.sqlite3 under local app data. The database contains sensitive plaintext and is separate from conversation history. Deleting a conversation offers to delete its checkpoints. **Settings → Storage** also offers cleanup for deleted tasks. Zero checks which threads still exist before cleanup and retains file data shared with other checkpoints. Neither operation changes workspace files or Git history. Each capture scans up to 50,000 Git paths with a 32 MiB unique-content budget, prioritizing dirty paths. It excludes ignored untracked files, common secret paths and detected credential patterns, non-UTF-8 or binary data, files over 1 MiB, links and unavailable files. Secret detection is heuristic. Do not assume all credentials can be detected.

Opening an idle, writable project can start a background read of tracked files after a short delay. Zero skips this work when it finds a checkpoint cache. One project can hold up to 32 MiB of prefetched file bytes in memory for three minutes after preparation. Selecting another writable checkout replaces that job. Sending consumes completed batches without waiting for the rest. Zero only uses bytes that still match a clean, eligible path and its live fingerprint. Prefetching alone creates no checkpoint or saved file contents.

Each writable turn verifies its baseline after permission and workspace checks. Zero saves a new Codex thread binding in parallel with this checkpoint and waits for both before dispatch. It reads cache metadata while Git checks the checkout. For ordinary attached branches with a supported version 2 index, Zero reconstructs the staged file list in process and uses Git's porcelain v2 status for the branch, HEAD and changes. Git also lists tracked files excluded by ignore rules. For a new scan, Zero checks the index again and repeats the status check after inspection. Unsupported layouts, ambiguous setup diagnostics, conflicts and renames fall back to the full Git queries. A pool of 12 workers shared across checkouts inspects files in batches of 32. Small batches and systems where the pool cannot start use serial reads. Results are processed in dirty-first order so scheduling does not affect which files fit.

When a Windows checkout has no cached fingerprints or prefetched files, Zero can read clean files directly from Git objects. This path requires a supported v2 index, at least 64 eligible files, and exact matches for Git creation time, last-write time and size. Zero also requires a matching live change time and a single regular file link. It reads object contents with one local `git cat-file --batch` and queries attributes in parallel. It verifies the live fingerprints again before using the results. Paths with conversion filters, working-tree encodings, ident expansion, size changes, assume-unchanged flags or ambiguous metadata use ordinary file reads. Ignored files and content exclusions still apply. Git objects supply bytes for Zero's own independent snapshot. This step creates no commits or Git references.

On a Windows follow-up, Zero can use the previous completed snapshot in the same thread as the new baseline. It requires a stable, complete snapshot, identical repository and Git state, and the same eligible paths. Zero validates all cached fingerprints and reads the remaining files to verify their exact hashes, including untracked and modified files. More than 32 such files, any mismatch or an unavailable fingerprint query triggers the regular incremental scan. A match skips the second Git status query and links the existing blobs to the new turn independently so pruning the original turn cannot affect restore.

Zero keeps a process-local cache of clean file fingerprints for up to four checkouts and 50,000 entries combined. Cache entries contain no file contents. On Windows versions with `GetFileInformationByName`, Zero checks cached paths by name, including file identity, size, modification time, change time and link count. This still visits each cached path. Clean matches can reuse the stored blob without opening the file for reading. Zero avoids directory listing timestamps because they can lag while an editor holds a file open.

After a stable final checkpoint, Zero also keeps one versioned, checksummed list of fingerprints per checkout in `git.sqlite3`. It references the saved turn and expires with it. On restart, Zero checks the source snapshot, repository identity, linked blobs, current Git state and live file fingerprints before reuse. A missing or invalid cache falls back to ordinary inspection.

If the query is unavailable or uncertain, Zero falls back to checking the open file. Dirty and untracked files require fresh reads, as do files without a trustworthy fingerprint. Restore always verifies live bytes. Each turn links unique blobs in a batch. A final checkpoint skips links already owned by its baseline. Retention runs when a new baseline is saved. Deleting a link reclaims its blob only when the last reference disappears.

The `zero:git` event for a successful capture includes `checkpoint.elapsedMs`, `inspectionMs`, `persistenceMs`, `captured`, `warmed`, `gitBlobs`, `directReuse`, `reused` and `avoidedOpens`. The Git blob count identifies files sourced from Git objects. Direct reuse indicates a verified copy of the prior completed snapshot. Persistence measures snapshot serialization through commit. Warmed files came from the background read. Reused files already had stored blobs, and `avoidedOpens` counts the subset verified by name on Windows.

Only modified regular files with verified before and after bytes can be restored. Missing preimages, missing postimages, detected concurrent drift, renames, type changes, conflicts, changed index entries, changed HEAD, changed repository identity and changed live bytes block restore. Checkpoints cannot identify an external editor that wrote during the task. Review the reverse diff first. Recovery copies in the recovery directory are retained for manual inspection. Restore changes file bytes only. It leaves the index, refs and external actions alone. Worktree creation failures retain reservations for inspection and never trigger automatic deletion.

Run `cargo test -p zero git::` for disposable repository and checkpoint fixtures. Remote GitHub operations require separate opt-in validation.
