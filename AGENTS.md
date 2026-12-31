# ScreenAsk

A Windows tray and macOS menu bar app that asks a coding agent about part of the screen: T3 Code, Claude Code, Codex, Antigravity or a custom command. The owner's own app, in daily use.

## Run

Needs stable Rust, Node.js, PowerShell 7 and WebView2. Build with `cargo build --locked --release`.

- Never start a build without `--check-ui` while the installed ScreenAsk is running. The app is single-instance, so the second launch makes the owner's copy start a capture.
- Stay off the owner's installed copy, its stored T3 credential and real T3 threads, except to update the copy to the latest release. `cargo run --release --example synthetic -- --live` creates a real thread, so ask first.

## Check

`pwsh -File ./check.ps1` runs every check. Turn on the commit hook with `git config core.hooksPath .githooks`.

- Faster while iterating: `cargo test --locked --release -p capture-core` or `-p t3-client`.
- Performance: [perf/README.md](perf/README.md), with baselines beside it.

## Prove

- `target/release/screenask --check-ui` drives hidden capture, notification, chat and Settings windows with generated pixels and a generated streamed reply. It exits 0 when they pass.
- A visible change needs a look at both kinds of surface. The capture overlay blurs its own page. The notification, chat and Settings windows blur the live desktop through [glass.rs](desktop/src/glass.rs), which a browser cannot show. No scripted way to open them exists yet.
- Core flows: capture, select, ask, streamed reply, follow-up, change the model in the card and the chat, close and reopen from the notification, Resume.
- Window code differs per system, so run `--check-ui` on the Mac too when it changes.
- README pictures: `node desktop/icons/draw.mjs` redraws the logo everywhere, including the SVGs. `node docs/images/render.mjs` redraws `overlay-states.png` from the pages in `ui/`, and `node docs/images/demo.mjs` re-records `demo.webp` from them. Their first lines say how to set them up. Re-record the demo only when the UI it shows changes visibly, since each copy adds about 5 MB to the repository's history.

## Ship

Pull request into `main`, squash-merged once the `Check` workflow passes on Windows and macOS. The repository is public under the MIT license.

- Changes to Markdown or `docs/` alone skip `Check`. `gh workflow run check.yml` runs it by hand.
- Confirm the run on `main` after merging.
- Pull requests from other people: read the diff before approving their workflow run.
- Install from source: quit ScreenAsk from the tray or menu bar, then run `pwsh -File ./install.ps1` or `bash desktop/install-mac.sh`.
- Live check: ScreenAsk starts in the tray or menu bar.
- Roll back: check out the earlier commit and install it. For a release, publish a higher version with the fix, because installed copies never go back to a lower one.
- Watch: nothing. The app keeps no logs and sends no telemetry.

### Release

The owner publishes each release. Installed copies update from the latest published one.

1. Set `version` in [desktop/Cargo.toml](desktop/Cargo.toml), the only place it lives, and run `cargo check` to update `Cargo.lock`. Merge that to `main`.
2. Tag that commit `v<version>` and push the tag. [release.yml](.github/workflows/release.yml) builds a draft with the Windows installer, the macOS disk image and `latest.json`.
3. Check the draft has the Windows installer, the macOS disk image and `latest.json`, then publish it with `gh release edit v<version> --draft=false --latest`.
4. Update the owner's copies. On the PC, run the installer with `/S`, which installs over `%LOCALAPPDATA%\Programs\ScreenAsk`. On the Mac, replace `~/Applications/ScreenAsk.app` with the one in the disk image. Quit the running copy first, then start the new one and confirm its version.

- The workflow needs the secrets `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `MACOS_CERTIFICATE` and `MACOS_CERTIFICATE_PASSWORD`. The owner keeps the originals outside the repository.
- Never replace the updater key: installed copies would refuse every later update. A new macOS certificate makes everyone allow Screen Recording again.

## Exceptions

None.
