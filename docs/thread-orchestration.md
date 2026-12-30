# Coordinating Zero threads

A **task specialist** is a separate Zero thread with a specific assignment.
It has its own conversation, draft and queue. It can work while you continue
in the original thread, then return a handoff with its findings, changed
files and blockers. For example, ask one specialist to investigate a failing
test while another updates the documentation. **Previous agents** shows the
Codex subagents that worked inside a conversation.

Open **Thread details** in the header and choose **Task specialists** →
**New specialist**. Give the task a title and a brief. A specialist starts
read-only by default.
For a writer, enable **Allow edits** and list its intended output
files, one workspace-relative path per line. Zero checks and reserves them
together at dispatch. Reservations coordinate concurrent work and do not
change filesystem permissions. See [shared checkouts](shared-worktrees.md)
for limitations on external tools and undeclared writes.

## Plan a review

1. Delegate two independent tasks, such as implementation and a read-only
   investigation of edge cases. They can start together.
2. Create a reviewer and choose both tasks under **Wait for handoffs**.
   The reviewer receives their results once both runs finish successfully.
3. Expand a task to read the brief, output paths, handoff and blockers. Open
   its thread to see the full conversation or answer an approval. Use **Steer**
   for a live turn. A stale turn ID is rejected.
4. **Pause dispatch** holds future work. Cancel queued jobs individually.
   Stop active work from its own thread.

The dashboard shows every open job first and fills any remaining space
up to 64 entries with recent jobs. Full history stays in each thread.

Zero has no global run limit or per-coordinator job limit. A coordinator
can keep working while its specialists run. Approvals in one thread leave
other threads free to start. Each thread runs one turn at a time. Dependencies,
conflicting file reservations and paused dispatch can still delay a job.
Provider rate limits and available system resources still apply.

## Access

Every Zero thread can find and read all other threads in this local history,
including threads in other projects, folders and worktrees. Name a thread
in your prompt to coordinate with it. No setup is required. Archived
conversations are readable. Restore a thread before directing new work to it.

Only user and assistant messages are shared. Drafts, tool logs and approval
controls stay private. Follow-ups run in the target thread's working
directory. Declare writer paths relative to that directory. Job management
and handoffs remain with the coordinator that submitted the work.

Plan-mode agents cannot dispatch. A read-only coordinator cannot direct a
writer. Writable specialists inherit the parent's policy up to normal edit
access. A delegated turn cannot recursively create more work. Native provider
subagents continue to use their separate, restricted tool surface.

## Native agent tool

Use `zero_threads` with an `action` field. Zero resolves the caller from the
live provider session. Use the returned IDs when referring to tasks and jobs.

| Action | Arguments and behavior |
| --- | --- |
| `list` | Find threads and current turn IDs, plus your own jobs. Filter by title, project or ID with `query`. Use `limit` (default 40, maximum 100) and pass `nextBefore` as `before` to continue. |
| `read` | Give a `targetId`, optionally `query`, `limit` and an exclusive `before` sequence. Continue with `nextBefore`. |
| `delegate` | Give `title`, `brief`, `requestId`, optional prerequisite job IDs in `after`, and `readOnly: false` with `paths` for a writer. |
| `create_threads` | Give a `requestId` and `threads` with 1–20 entries. Each entry takes the same arguments as `delegate`, except `requestId`. The response lists `jobs` in input order. Submit more batches while earlier jobs are running. |
| `send` | Give `targetId`, `brief`, `requestId`, optional `after` and a writer's `paths`. The target must be idle with no draft or pending queue. |
| `steer` | Give `targetId`, current `turnId`, `requestId` and `brief`. Check the thread if delivery is uncertain. |
| `wait` | Subscribe to state changes for `jobIds` or `targetIds` for up to 25 seconds per request. Check `timedOut` and the returned states. Wait again only on unfinished jobs. |
| `result` | Give a `jobId` to retrieve the handoff for the exact run. |

Use a fresh request ID for each intent. Retrying an identical delegation or
follow-up with the same ID returns the existing job. The final assistant
message can end with a block like this one.

```zero-handoff
{"summary":"Fixed the projection and verified six hits.","artifacts":["src/studio/annotation.mjs"],"blockers":[]}
```

The fallback is a bounded excerpt of the final reply. A missing result,
reported blocker, interrupted run, failed checkpoint or superseded dependency
prevents automatic handoff. Inspect the issue and create a revised task.

## Recovery

Zero saves each submission in one transaction. If any batch entry fails validation, the entire batch rolls back. Dispatch
links the job to its run in the same transaction as the outgoing message.
After restart, unsent jobs wait for **Resume**. An interrupted run requiring
review is never automatically replayed. Check the actual outcome before
starting another task.
