# Git and review

Open the repository root. Use **Ctrl+D** to review changes, compare branches or commits, browse files, and inspect a turn. The Git panel also supports staging, worktrees and pull requests. Install Git and authenticate the GitHub CLI for GitHub operations.

Zero records turn checkpoints under `refs/t3/orchestration-v2/checkpoints/`. It uses a temporary index so capturing work does not stage files in your checkout. A snapshot can include untracked files and other people's edits in the same checkout. Keep secrets out of the working tree and review local refs before using a mirror push.

On a previous prompt, **Edit from here** offers two choices. **Revert and keep changes** restores the prompt in the composer and rewinds the conversation. **Revert files too** also restores covered paths and can discard your own edits. Save important work separately. File restoration requires available Git checkpoints and a successful preview. Linked files, submodule changes and uncertain file states can block it. Old database checkpoints are not converted to Git refs.
