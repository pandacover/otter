# Zero

A Windows desktop workspace for Codex. Keep tasks organized by project, steer active work, review changes and return to a conversation after the window has closed.

[Download for Windows x64](https://github.com/pandacover/otter/releases/latest) · [Product requirements](PRD.md) · [Implementation plan](IMPLEMENTATION_PLAN.md)

## First run

1. Install the current-user Windows package. Zero needs the Microsoft Edge WebView2 runtime and a working [Codex CLI](https://developers.openai.com/codex/cli/) installation. Verify that `codex --version` works in a fresh Windows session.
2. Open **Settings → Codex → Connect**. Zero uses the existing sign-in or lets Codex start a browser login. A missing CLI or unavailable account leaves local history accessible.
3. Open a project folder or create a scratch task. Choose the permission scope, model and effort before sending. For Git features, open the repository root.
4. Use **Ctrl+K** to search, **Activity** to check progress and **Changes and files** to review work. A finished turn and a passing build are different outcomes.
5. Use **Settings → About → Check for updates** to install a newer signed Windows version and restart in place. The initial installer is not Authenticode signed. See [updates and signature verification](docs/updates.md).

## Working safely

- When Zero asks about closing, **Keep running** moves live work into the Windows tray. Quitting stops the app and pauses schedules. Use **Needs review** to examine an interrupted operation before deciding whether to repeat it.
- Local projects, drafts, attachments and logs use your Windows account's filesystem permissions. They may contain sensitive content. Codex processes prompts through your configured account. Removing local history does not remove Git data or Codex history.
- [Git and review](docs/git.md) explains worktrees, checkpoint coverage and selective restoration. GitHub operations require the authenticated GitHub CLI. Back up important files separately.
- [Automation](docs/automation.md) covers project instructions, executable trust, schedules and PR watches. Approved Windows actions run as your Windows user outside the Codex sandbox.
- [Blender Studio](docs/studio.md) connects 3D assets to the current task. Inspect meshes, share viewport captures with the agent and review proposed edits. Save headless changes before disconnecting.
- [Visual workspace](docs/visual.md) covers browser previews, restricted HTML, element selection and capture. Review anything you attach before sending.

## Build on Windows

Use Windows x64, the Visual Studio C++ build tools with a Windows SDK, Rust stable MSVC, Bun 1.4.5, Node.js 24 and WebView2. The app uses Rust, Tauri 2, Svelte 5, SQLite and Codex App Server over stdio. There is no separate application server.

~~~powershell
bun install --frozen-lockfile
bun run tauri dev
~~~

Run the checks and create the current-user NSIS installer from the repository root.

~~~powershell
bun run check
bun run test
bun run build
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
bun run package:windows
~~~

Build outputs are under `target/release/bundle/nsis`. The [Windows workflow](.github/workflows/windows.yml) builds the application on main and pull requests. Only version tags publish release assets. Keep the private signing key outside the checkout.

## Verification

[Native smoke tests](tools/smoke/README.md) exercise the desktop against a disposable Codex simulator. [Performance measurements](docs/performance.md) track the complete WebView2 group with synthetic histories. [Session contracts](docs/session.md) describe the local bridge. Production builds should never include the smoke-test feature.

This is an early release. The 80 MB visible idle target is still under investigation. The first release does not establish upgrade compatibility with an older public build. No mobile app, integrated terminal or embedded editor is included.

Licensed under [Apache 2.0](LICENSE).
