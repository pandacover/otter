# Windows desktop smoke test

Run on an interactive Windows desktop with Node.js, Bun, Rust, WebView2 and the Windows build tools available. From the repository root, build the frontend and the opt-in native test binary.

~~~powershell
bun install --frozen-lockfile
bun run build
cargo build --locked --features custom-protocol,smoke-test
node tools/smoke/native.mjs --exe target/debug/zero.exe
~~~

Add `--studio` to run the Studio journey alone. It requires Blender in the
standard Windows install location. It opens the sample in background Blender,
saves a surface note and project direction, reloads both, previews and applies a procedural material, and verifies a
specialist turn against the local fixture.

The harness refuses a binary without the test-only profile setting. It checks the runtime profile before issuing task commands. Never distribute a build with the smoke-test feature enabled.

The test starts Zero three times with a disposable app directory and a new WebView2 profile for each launch. Playwright attaches only to that launch's ephemeral loopback endpoint. A local copy of the Node executable named codex.exe runs the fixture over stdio. The test child environment excludes API credentials and normal user tool paths. The fixture never runs the command shown in the approval card.

The first launch connects to the local fixture, creates a scratch task, exercises all five permission choices across the journey, checks Plan and Build payloads, streams a response, confirms an approval, steers a turn, promotes a queued follow-up and stops with another prompt pending. It edits an earlier message into a separate draft and returns to the original task. The second launch verifies saved history, resumes the same native thread, checks read-only denial, then loses the fixture process mid-turn. The final launch verifies that unresolved work remains visible and that no turn or queued instruction ran twice. Both light and dark appearance settings are exercised.

Use `--keep` to retain evidence under the printed Windows temporary directory. Failures preserve evidence automatically. The application is closed before the next launch. Run `node tools/smoke/native.mjs --self-test` to check the simulator alone.

The suite exercises real desktop UI, Rust orchestration, storage and process supervision. It does not validate live Codex authentication, model behavior or a public installer upgrade. Git is intentionally absent from the child PATH so scratch work runs without repository tooling.

The first prompt includes a locally generated WebM clip. A synthetic paste exercises attachment storage, preview decoding and the video path sent to the fixture without modifying the desktop clipboard. The suite also checks the populated conversation background and scrolling rules.
