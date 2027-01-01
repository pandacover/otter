# Windows desktop smoke test

Run on Windows with Node.js, Bun, Rust, WebView2 and the Windows build tools available. From the repository root, build the frontend and the opt-in native test binary.

~~~powershell
bun install --frozen-lockfile
bun run build
cargo build --locked --features custom-protocol,smoke-test
node tools/smoke/native.mjs --exe target/debug/zero.exe
~~~

The harness refuses a binary without the test-only profile setting. It checks the runtime profile before issuing task commands. Never distribute a build with the smoke-test feature enabled.

The test starts Zero three times with its window hidden using a disposable app directory and a new WebView2 profile for each launch. Playwright attaches only to that launch's ephemeral loopback endpoint. A local copy of the Node executable named codex.exe runs the fixture over stdio. The test child environment excludes API credentials and normal user tool paths. The fixture never runs the command shown in the approval card.

The first launch connects to the fixture, starts a thread without a project, selects all four permission modes, streams a response, confirms an approval, steers, sends a queued message, interrupts and forks. The next launches check history, supervised decline, recovery after disconnection and absence of duplicate sends.

Use `--keep` to retain evidence under the printed Windows temporary directory. Failures preserve evidence automatically. The application is closed before the next launch. Run `node tools/smoke/native.mjs --self-test` to check the simulator alone.

The suite exercises real desktop UI, Rust orchestration, storage and process supervision. It does not validate live Codex authentication, model behavior or a public installer upgrade. Git is intentionally absent from the child PATH so scratch work runs without repository tooling.

The first prompt includes a locally generated WebM clip. A synthetic paste exercises attachment storage, preview decoding and the video path sent to the fixture without modifying the desktop clipboard. The suite also checks the populated conversation background and scrolling rules.
