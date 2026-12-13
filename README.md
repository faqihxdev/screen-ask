# ScreenAsk

A Windows tray and macOS menu bar app for asking T3 Code about anything on your screen.

Press **Win + Shift + D** on Windows or **Control + Option + Space** on macOS to freeze the display under your pointer. Drag a box, type or dictate a question, and press **Enter**. ScreenAsk opens a new thread in **Scratch** or the project you choose. You can keep working and open the thread from the reply notification.

[Checks](https://github.com/faqihxdev/screenask/actions/workflows/check.yml)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/screenask-still.png">
  <img src="docs/images/screenask-demo.svg" alt="ScreenAsk demo. A traveller selects a flight itinerary, circles the 17:30 arrival, and asks how long they have before a 7 pm dinner. T3 replies that they have 90 minutes.">
</picture>

## Architecture

The [desktop app](desktop/src/) runs in the background with Rust and Tauri 2. When you start a capture, `xcap` reads one frame from the monitor under your pointer. The [capture overlay](ui/) displays that frame and sends the crop coordinates, pen strokes, prompt, and project back to Rust.

[capture-core](capture-core/src/lib.rs) validates the crop, draws the strokes onto the selected pixels, and encodes a PNG. The toolbar, prompt, and dimming stay out of the image. [t3-client](t3-client/src/) uploads the PNG to T3 Code over the local loopback connection, launches the thread, and checks the run for a reply. The desktop app creates the capture and notification windows on demand.

![ScreenAsk architecture. The desktop app coordinates the shortcut, overlay, and notifications. It passes the frozen frame and selection to capture-core, then sends the resulting PNG and prompt through t3-client to local T3 Code.](docs/images/architecture.svg)

## Highlights

| Capability | How it works |
| --- | --- |
| Area or full display | Drag to select an area or press **Space** for the current display. Drag inside the crop to move it, drag a corner to resize it, or drag outside to start over. |
| Pen and undo | Circle a detail with **Pen** or use the curved arrow to undo a stroke. Marks stay on the same pixels as you adjust the crop, switch to **Screen**, or return to **Area**. |
| Voice or keyboard | The prompt takes focus after selection. With Dictate running, hold **Caps Lock** to speak and release it to paste the transcript. |
| Project selection | Keep **Scratch** for a quick question or search for a project to give T3 the relevant workspace. Each new thread inherits its project's defaults. |
| Background replies | A notification confirms the launch. Another previews the answer or tells you when T3 needs input. Choose **Open** to continue in the thread. |
| Delivery recovery | If delivery fails, retry with the same image and prompt. If the connection expired, **Connect and retry** pairs again before resending. |

### Overlay states

![ScreenAsk capture tools, a prompt with Scratch selected, project search, and notifications for a reply and a failed delivery.](docs/images/overlay-states.png)

## Setup

Install stable Rust and the native build tools for your platform. Open the T3 Code desktop app once to install its local CLI, and choose a model that accepts images. Quit ScreenAsk before installing an update. Run the commands below from the repository root.

### Windows

Install WebView2, Node.js, and PowerShell 7. The installer runs the project checks, which also require Clippy and rustfmt.

```powershell
pwsh -File ./install.ps1
```

The installer adds a Start menu shortcut for your account and launches ScreenAsk. Left-click the tray icon to capture or right-click for the menu.

### macOS

Install the Xcode Command Line Tools, then run the installer.

```sh
bash desktop/install-mac.sh
```

The script installs and launches `~/Applications/ScreenAsk.app`. Allow **Screen Recording** on first capture and reopen ScreenAsk if prompted. The local build uses an ad hoc signature, so macOS may ask for permission again after an update.

### Connect to T3 Code

Choose **Connect to T3 Code** from the tray or menu bar. ScreenAsk requests **Full access** for the connection. A project running in Full access mode can execute commands and change files without further approval. Check the project's settings before sending a task.

Use **Refresh projects** after adding a project. The same menu lets you open the latest thread, enable **Start at sign-in**, or choose **Show notification** to reach its buttons by keyboard.

### Shortcuts

| Keys | Action |
| --- | --- |
| Win + Shift + D | Start a capture on Windows |
| Control + Option + Space | Start a capture on macOS |
| Space | Select the full display when no area is selected |
| F2 | Hide or restore the controls to draw underneath them |
| Ctrl + Z / Command + Z | Undo a pen stroke or the latest text edit |
| ↑ / ↓, then Enter | Choose a project from the search results |
| Shift + Enter | Insert a line break in the prompt |
| Enter | Send the question and selection to T3 Code |
| Esc | Cancel a drag, close the picker, restore hidden controls, or leave Pen mode. Press again as needed to cancel the capture. |

## Access and privacy

- **Capture.** ScreenAsk keeps the frozen display in memory and leaves the clipboard untouched. When you send, T3 Code receives the prompt and a PNG of the selected pixels and visible marks. Its configured provider processes the prompt and image.
- **Connection.** ScreenAsk pairs through the T3 CLI and stores the credential with Windows DPAPI or the macOS login Keychain. It requests `orchestration:read`, `orchestration:operate`, `settings:write`, and `source-control:write`. Revoke access in T3 Code under **Sharing & access**.
- **Notifications.** Previews can show your prompt and the answer. A failed submission stays in memory until you retry, dismiss it, or quit. Quitting stops reply checks and leaves launched threads running.

## Windows performance

On Windows 11 x64, the [release executable at ce79e94](https://github.com/faqihxdev/screenask/commit/ce79e948b92df2cafae44c1e9d4afa94e77d5b54) measured 6.6 MiB on disk. In one idle measurement, the tray process had a 19.6 MiB working set and no WebView2 child processes. During capture, ScreenAsk also holds a full display frame in memory and renders the overlay.

## Development

```powershell
git config core.hooksPath .githooks
pwsh -File ./check.ps1
```

The [check script](check.ps1) requires PowerShell 7 and Node.js on both platforms. It checks crate dependencies, JavaScript syntax, formatting, and Clippy, then runs the Rust tests, builds the release binary, and exercises both webviews with synthetic data. CI runs the same checks on Windows and macOS.

| Command | What it verifies |
| --- | --- |
| `cargo test --locked --workspace --release` | Rust tests for cropping, markup, pairing, and T3 requests |
| `target/release/screenask --check-ui` | Hidden capture and notification windows using generated pixels, without reading a display or contacting T3 |
| `cargo run --release --example synthetic` | Project discovery through an existing T3 connection |

**Live test.** Adding `-- --live` to the last command creates a real Scratch thread and asks the configured provider to read four digits from a generated image.
