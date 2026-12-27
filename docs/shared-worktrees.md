# Working in the same checkout

Interactive threads in Zero can work on different files in one Git checkout, subject to the configured concurrency limit. Zero resolves each working directory to its checkout root. Two sibling project folders in that checkout share reservations. A separate Git worktree has independent files and reservations.

Select **Sharing with** above the composer to see active writers, command activity and up to sixteen reserved paths per writer. Another task's ordinary shell command does not prevent sending a prompt. Each task receives a short notice at dispatch if the checkout is shared. Native file reads and searches report current file reservations and peer activity. These notices do not expose another task's prompts or command text.

## File reservations

For a planned edit, use `zero_read` with `forEdit` set to true when the tool schema offers it. The read returns the file contents and digest, plus `reservedForEdit` on each result. A false value means Zero could not reserve the path. A running command alone does not prevent a reservation. Work on other files and read again after the conflicting operation finishes. Ordinary reads and searches stay available and can report a path that another task has read or reserved.

Existing conversations with an older dynamic tool schema can continue without the optional flag. Every `zero_edit` reserves the file before execution, checks the complete source digest, rechecks the bytes before replacement and verifies the saved result. A conflicting native edit is rejected before the worker runs. Reservations stay with the turn through checkpoint capture. Cancellation, interruption or an uncertain write never triggers an automatic retry.

## Commands and approvals

Ordinary shell commands can run concurrently. Each thread keeps its configured permissions, sandbox and approval requirements. A shared checkout does not grant write access to a read-only thread. The configured parallel task limit still applies.

When the tool schema offers it, use `zero_shell` with `writePaths` to declare one to sixteen known output files relative to the workspace. Zero checks the entire list before launching the command. A conflict prevents the command from starting and leaves the other requested paths available. Reservations are held through the turn's checkpoint. They do not restrict what a shell can access. Older tool schemas can use `zero_read` with `forEdit` for existing files when available.

Zero checks proposed file changes against other tasks' reservations before offering approval and again when receiving a decision. A command or permission request still goes through the usual approval policy. Zero cannot infer all write targets of arbitrary commands. Undeclared writes, tools that execute without asking, other applications and separate Zero processes can bypass coordination. Use separate worktrees for builds with common output paths or broad changes.

## Git operations

In-app staging, unstaging, commits, restores, worktree removal, pushes and pull request operations require exclusive access. Status, diffs, previews and creating an isolated worktree stay available. Scheduled jobs retain their existing exclusive reservations.

Zero also checks common direct Git invocations in native shells and command approval requests. For example, `git status` can run during overlap, while `git add` needs exclusive access. An observed Git mutation temporarily blocks new writable runs and native writes. This check cannot reliably detect scripts, aliases or every command wrapper. A notification about a built-in command can arrive after execution has already started.

## Rewinding

If a turn shared its checkout, Zero records only verified native edits for restoration. The before and after file contents must match the recorded chain of edits. Changes made by a peer, shell or editor cannot be attributed safely from the checkout diff alone. Check the restore preview and keep unverified changes for manual review.
