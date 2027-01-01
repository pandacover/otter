# Zero

A Windows desktop workspace for Codex, built with Svelte, Rust and Tauri.

[Download for Windows x64](https://github.com/pandacover/otter/releases/latest)

## First run

1. Install WebView2 and the [Codex CLI](https://developers.openai.com/codex/cli/). Check that `codex --version` runs from a fresh terminal.
2. Open **Settings → Providers** to check your Codex connection. The provider uses the CLI's normal configuration and sign-in. Prior sessions from the app-specific Codex home may need a new thread to continue.
3. Add a project or start without one. Use **Ctrl+K** for commands and search, **Ctrl+N** for a new thread and **Ctrl+D** for diffs. Select a repository root to enable Git checkpoints.
4. Choose a model with **Ctrl+Shift+M** and permissions with **Ctrl+Shift+A**. Use **Ctrl+S** to stash a draft across threads. While a turn runs, **Ctrl+Enter** switches between steering and queueing for one message with the default send shortcut.

## Data and permissions

[Conversations and drafts](docs/session.md) are local. Codex processes submitted messages and attachments through your configured provider. Review [file changes](docs/git.md) before reverting. [Project actions](docs/automation.md) run with your Windows account. Review imported commands before running them. [Preview and capture](docs/visual.md) covers screenshots, video and page selection.

This version targets the shared desktop workflows in [T3 Code at 890b3d0](https://github.com/pingdotgg/t3code/tree/890b3d0835437944f9bfcb6c26437706b5d62a4a). The local storage model, embedded WebView2 navigation and some Git and automation flows differ. See [third-party notices](public/THIRD_PARTY_NOTICES.txt).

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

Licensed under [Apache 2.0](LICENSE).
