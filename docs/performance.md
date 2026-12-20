# Windows performance lab

Measure the same release binary in each mode. The [performance plan](../IMPLEMENTATION_PLAN.md#performance-lab) defines the product gates. Short runs detect instrumentation failures. They cannot certify a release.

The sampler rechecks the entire inventory when Windows reports a WebView2 process that exited during enumeration. Other missing process data still invalidates the run. A host stall over one second increments `lateSamples` and disqualifies that run from passing, while preserving the remaining measurements for diagnosis.

## Prepare

Use 64-bit Windows PowerShell 5.1, an updated Windows 11 host and the installed WebView2 runtime. The memory sampler needs [PROCESS_MEMORY_COUNTERS_EX2](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2). The latency tool also needs Node, the project's locked JavaScript dependencies and Microsoft Edge for its optional self-test. Run from the repository root.

~~~powershell
bun install --frozen-lockfile
bun run tauri build --no-bundle
powershell.exe -NoProfile -File tools\bench\Test-Sampler.ps1
node tools/bench/latency.mjs --self-test --samples 4 --scroll-seconds 1
~~~

The PowerShell self-test compiles an ephemeral host and child under the temporary directory. It checks that a missing renderer invalidates the sample, an unrelated browser is excluded, a reparented browser is found, and WebView2, Git and Codex are classified once. The Edge self-test uses an isolated HTML fixture. Neither set of numbers measures Zero.

## Memory, CPU and startup

End any earlier benchmark run. Run one mode at a time and leave the application visible, unminimized and idle. Finish builds and close unrelated heavy workloads first. Keep power mode, display scale, refresh rate, hardware and runtime fixed for comparisons. Record the logical viewport and deviations from 1440 × 900 alongside the results.

| Mode | Workload |
| --- | --- |
| A | Native host without a visible webview |
| B | Blank shell and its WebView2 processes |
| C | Populated workspace backed by a synthetic SQLite database with Codex disabled |
| D | Same fixture with Codex enabled. Confirm the separately reported Codex group is present before treating the result as a connected run. |

~~~powershell
# Confirm first paint, a visible renderer and tray teardown.
.\tools\bench\Measure-Zero.ps1 -Mode C -Trials 1 -SettleSeconds 3 -SampleSeconds 5 -Tray

# Full reference sampling, five launches per mode by default.
.\tools\bench\Measure-Zero.ps1 -Mode A
.\tools\bench\Measure-Zero.ps1 -Mode B
.\tools\bench\Measure-Zero.ps1 -Mode C -Tray -FailOnMiss
.\tools\bench\Measure-Zero.ps1 -Mode D

# Warm launch after the first successful C run.
.\tools\bench\Measure-Zero.ps1 -Mode C -StartupOnly -Trials 30 -FailOnMiss

# Run once immediately after reboot, on each of five separate boots.
.\tools\bench\Measure-Zero.ps1 -Mode C -StartupOnly -ColdLaunch -Trials 1 -FailOnMiss
~~~

Use `-Exe` for an installed copy and `-Installer` to record the actual delivered installer size. `-DataRoot` selects a dedicated laboratory directory. Never use a normal Zero data directory. The default is `%LOCALAPPDATA%\ZeroBench`. Profiles persist per mode for warm launches. Choose a new directory to measure first-ever setup separately.

Only the benchmark child receives `ZERO_BENCH`, `ZERO_BENCH_DIR` and an isolated WebView2 profile. Each trial has fresh marker files. The application seeds 20 projects, 1,000 threads and 100,000 messages with a 10,000-message active thread in C and D. The harness checks the resulting counts. The external timer starts before process creation and stops when the app publishes its ready marker. Counts are checked afterwards. Verify actual composer input separately before certifying startup. The harness requests shutdown through the trial's quit marker.

Each timestamped report contains the host metadata, executable hash, trial summaries, raw JSON Lines and aggregate results. The first record in each series is a CPU baseline. Read `privateMB` for the host plus its UI and `combinedMB` to include Codex and external children. Each process includes private working set, private commit and total working set in bytes. Never sum the latter into private memory. The sampler follows descendants and matches the dedicated [WebView2 profile](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-model). A missing renderer, minimized window, failed counter read or retained tray webview invalidates the run.

Use the highest nearest-rank p95 over five 120-second windows after 60 seconds of settling. Visible idle must stay below 80 decimal MB. Tray idle must stay below 20 MB. Mean CPU per window must stay below 0.1% of machine capacity. CPU uses observed kernel and user time deltas, normalized by elapsed time and logical processor count. One-second inventory sampling can miss short-lived processes, so use a profiler for active builds and burst analysis. The warm startup p95 limit is 300 ms. Every individual cold run must stay below 800 ms. Verify distinct boot times in the metadata. Passing short samples alone does not satisfy these gates.

## UI latency and retained memory

~~~powershell
node tools/bench/latency.mjs --samples 4 --scroll-seconds 1
node tools/bench/latency.mjs --samples 100 --scroll-seconds 30 --hz 120 --fail-on-miss
node tools/bench/latency.mjs --samples 30 --cycles
~~~

The tool starts a disposable C profile under the system temporary directory. A loopback [Playwright connection to WebView2](https://playwright.dev/docs/webview2) is enabled for this child only. Do not use it with personal data. The script needs a packaged application and never attaches to an existing browser. The reported directory contains individual timings, viewport, scale, target refresh rate and frame intervals.

The test alternates between the long conversation and another project thread. Search uses deterministic titles, message fragments and empty results. Timings run from a synthetic click or input through a matching DOM update and two animation frames. This approximates visible readiness and includes UI debounce. It excludes physical input and display scanout. A wrong query, stale thread or missing message fails the sample. The p95 target for both paths is below 50 ms.

The scrolling test drives the timeline while a synthetic assistant answer streams through the application event path. It requires visible message mutations during the sample. Set `--hz` to the actual panel rate. Use the reported stalls over 50 ms and estimated missed frames to locate issues. This isolates the UI from live provider and network latency.

With `--cycles`, the runner measures a settled window before the interactions and another after ten tray transitions and restores. Compare the medians in `cycles.json`. Investigate growth above 5 MB or a sustained upward trend. Use `--settle 3 --window 5` only for a short diagnostic. Restoration times include benchmark marker polling. The debug connection adds overhead, so keep absolute idle-memory certification on the independent PowerShell harness.
