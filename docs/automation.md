# Actions and workflows

Open a project thread and choose **Automation**. The panel uses the current checkout as its working folder. Saved actions, workflows, guidance and activity are local to that checkout. The app stores them in `automation.sqlite` in its data folder. Commands and output can be sensitive. Keep secrets out of both.

## Actions

Use **Actions → Add** to write a command, or **Import scripts** to review a suggestion from `t3.json` in the checkout root. For example,

```json
{
  "$schema": "https://t3.codes/schema/t3.json",
  "scripts": [
    { "name": "Test", "command": "bun test", "icon": "test" },
    { "name": "Build", "command": "bun run build", "icon": "build" }
  ]
}
```

The file can contain comments, a leading byte order mark and trailing commas. It must stay inside the checkout and fit in 1 MiB. The importer accepts up to 50 scripts. Names and commands are trimmed and must contain text. Icons are `play` (default), `test`, `lint`, `configure`, `build` or `debug`. One invalid entry invalidates the file. Saved actions remain available. The menu hides suggestions matching a saved name ignoring case, or an exact saved command.

Review the entire command and the code it calls. **Save action** creates a local copy. It runs nothing. A branch change or edit to `t3.json` cannot change the saved command. Select the action to review its folder and command, then choose **Run now**. Use the gear to edit or delete it. Either operation pauses schedules that use it.

Commands run as the signed-in Windows user in noninteractive Windows PowerShell without profiles. The checked-out directory is available as `$env:T3CODE_PROJECT_ROOT`. Command text is executable shell code. Names, paths and URLs are never inserted as shell source. The runner captures output, closes standard input and groups child processes for cancellation. It does not restrict filesystem or network access. Dependencies and project scripts invoked by a saved command can change. Use manual runs or **Ask before running** for code you need to review each time.

The editor preserves `runOnWorktreeCreate`, `async`, `runOnSettle`, `stopOnSettle`, `previewUrl` and `autoOpenPreview`. Automatic worktree hooks and preview opening are not connected to this panel. Repository layout commands are never run here.

## Workflows

Choose **Workflows → New workflow**. Add up to eight saved actions in order. **Stop on first error** controls whether an ordinary failed command skips later steps. A step marked **Ask before running** waits for confirmation in the originating thread. The time limit is five minutes per command and twenty minutes total, including approval time.

- **Run manually** saves a workflow for **Run now**.
- **Once** takes a local date and time.
- **Interval** repeats every specified number of minutes, starting at the optional first run or one interval after saving.
- **Fixed time** runs at a local time on selected weekdays. No selection means every day. A nonexistent local time is skipped. A repeated local time runs only on its first occurrence.

Review all commands and confirm before enabling a schedule. **Pause** stops future runs. **Resume** starts a new interval or uses the next local occurrence. Edit a one-time task to schedule it again. To update a changed command, edit the workflow and replace the affected step.

Keep the app running and the computer awake. Missed starts, conflicting checkouts and overlapping runs are skipped. An interrupted workflow pauses for review after restart. Inspect possible side effects before retrying. Past executable definitions and workflows are archived in the local database on upgrade. Recreate commands after reviewing them.

## Pull requests

In **PRs**, paste a GitHub URL such as `https://github.com/owner/repository/pull/42` and choose **Watch for changes**. Install GitHub CLI in its standard Windows location and sign in first. Polling is read-only. Checks run every two minutes with a shared five-second gap between requests. Repeated errors back off and pause the watch after four attempts. Choose **Resume** to retry. Merge or closure ends the watch.

Activity records new check failures per commit, passing checks, increases in comment and review counts, and new branch conflicts. The app does not save comment bodies, start an agent, post replies or rerun checks. Large GitHub responses over 1 MiB cannot be processed. Choose **Stop watching** to remove a watch.

## Guidance and activity

**Guidance** saves up to 16 KiB of project instructions. Enable **Include saved guidance** to use them on new requests. Selecting a skill adds its reference to the composer.

**Activity** lists the latest 100 project events. Expand a result to inspect the command and the last 30 KiB of each output stream. **Add to composer** inserts a draft with the last 8,000 characters. Check the draft for secrets and untrusted instructions before sending.
