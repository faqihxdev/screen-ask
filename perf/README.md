# Windows release measurements

Use PowerShell 7 on the same machine with background builds stopped. Run from the repository root.

```powershell
cargo build --locked --release --features perf
Copy-Item target/release/screenask.exe target/release/main.exe
./perf/run.ps1 -Main target/release/main.exe -Out target/before.json
# After building the candidate with the same command
./perf/run.ps1 -Main target/release/main.exe -Candidate target/release/screenask.exe -Out target/pair.json
./perf/idle.ps1
```

The opt-in executable runs hidden with `--check-ui 0 --perf`. Use a separate executable path per concurrent caller. The harness writes a sibling report ending in `.perf.json`. One warm-up per build precedes seven fresh processes per case. Pairs alternate AB and BA. Results are medians and median absolute deviations (MAD). Compare milliseconds on the same display and scale, and check both PNG byte counts. Treat differences smaller than 5% or twice the larger MAD as inconclusive. Repeat close calls. Inspect output and exercise the affected controls before shipping.

## Cases

- **setup** measures entry to Tauri setup through display lookup. The synthetic path skips startup registration, authentication and directory refresh. **idle** samples the installed tray process separately, with no open WebView. Record working set and private bytes in MiB. Process age and the OS memory manager affect working set.
- **overlay** measures creating the hidden WebView, transferring a synthetic native-sized RGBA frame and drawing it through the reveal request. It excludes OS screen acquisition and display compositing. **resize** averages 240 geometry updates with layout. **pen** averages 360 incremental drawing calls. Neither measures GPU presentation.
- **shared** records whether WebView2 used a shared buffer. **verifiedPixels** counts the pixels checked against the synthetic coordinate pattern after the interaction timers stop.
- **search** averages six alternating queries that return the same 600 threads, including layout. The first query builds the rows and the next five can reuse them. **narrow** alternates 12 one-result searches with different matches. Both verify result counts.
- **crop** and **full** average three lossless encodes of an 800 × 450 crop and a 2560 × 1440 synthetic frame with text-like blocks, gradients, 200 ink points and opaque redaction. Input preparation is outside the timer.
- **delivery** measures preparing, uploading, launching and reading an immediate answer from a loopback fixture. Each sample is the median of five exchanges. No account, real capture, model inference, connection setup or polling sleep is involved.
- **completion_latency** measures the interval between a simulated reply becoming available and the client reading it. Run `cargo test --release -p t3-client --features perf completion_latency -- --nocapture`. The fixture makes the answer available after 500 ms by default. Set `REPLY_MS` to vary this delay. The result describes detection latency for that particular completion time.
- **markdown** averages 50 conversions of a repeated table, heading, link and code block. **chatWindow** spans creating a hidden chat WebView through drawing a short streamed reply. **chat** is the subset from the ready window on: nine steps, each drawn by the page before the next one starts, with Markdown conversion, IPC and DOM update.

The baseline uses Windows, Ryzen 9 7900X, Rust 1.98.1, monitor 0 at 2560 × 1600 and 150% scaling. Timings apply to these fixtures. Use `-Runs`, `-Monitor` and `-Out` to reproduce them or establish a new baseline.
