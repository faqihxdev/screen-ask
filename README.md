# ScreenAsk

A Windows tray and macOS menu bar app for asking your coding agent about anything on your screen. It works with T3 Code, Claude Code, Codex, Antigravity and any command you give it.

ScreenAsk is in beta. Expect rough edges, and [report them](https://github.com/faqihxdev/screen-ask/issues).

Press **Win + Shift + D** on Windows or **Control + Option + Space** on macOS to freeze the display under your pointer. Drag a box, then type or dictate a question. Press **Enter** to start or continue a conversation, or **Ctrl + Enter** (**Command + Enter** on macOS) for a **Quick answer**. A chat window opens and shows the reply while it is written.

[Checks](https://github.com/faqihxdev/screen-ask/actions/workflows/check.yml)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/screenask-still.png">
  <img src="docs/images/screenask-demo.svg" alt="ScreenAsk demo. A traveller selects a flight itinerary, circles the 17:30 arrival, and asks how long they have before a 7 pm dinner. T3 replies that they have 90 minutes.">
</picture>

## Install

- **Windows:** [Download the installer](https://github.com/faqihxdev/screen-ask/releases/latest/download/ScreenAsk-Windows-x64-setup.exe) and run it. If SmartScreen appears, choose **More info**, then **Run anyway**.
- **macOS:** [Download the disk image](https://github.com/faqihxdev/screen-ask/releases/latest/download/ScreenAsk-macOS-universal.dmg) and drag ScreenAsk to Applications. If macOS blocks it, choose **Open Anyway** in **System Settings > Privacy & Security**.

Your system warns you because the downloads have no paid Microsoft or Apple certificate. ScreenAsk checks for updates daily and asks before it restarts.

Settings opens the first time. Turn on the tools you use there, or [let your agent set it up](#use-it-with-your-agent).

## Use it with your agent

Paste this into Claude Code, Codex, Antigravity, Cursor or T3 Code:

```text
Set up ScreenAsk for me by following https://github.com/faqihxdev/screen-ask/blob/main/skills/screenask/SKILL.md
```

Your agent installs ScreenAsk, finds the agents on your computer, asks which folders they can use, and checks that each one replies. To set it up by hand, follow [docs/tools.md](docs/tools.md).

To keep the [skill](skills/screenask/SKILL.md) for later changes, such as adding a tool, run the line for your agent. It needs Node.js 22.20 or later.

| Agent | Command |
| --- | --- |
| Claude Code | `npx skills add faqihxdev/screen-ask -g -a claude-code` |
| Codex | `npx skills add faqihxdev/screen-ask -g -a codex` |
| Antigravity | `npx skills add faqihxdev/screen-ask -g -a antigravity-cli` |
| Cursor | `npx skills add faqihxdev/screen-ask -g -a cursor` |

T3 Code uses the skills of the agent it runs.

## Architecture

The [desktop app](desktop/src/) runs in the background with Rust and Tauri 2. When you start a capture, `xcap` reads one frame from the monitor under your pointer. The [capture overlay](ui/) displays that frame and sends the crop coordinates, pen strokes, prompt, and chosen tool and destination back to Rust.

[capture-core](capture-core/src/lib.rs) validates the crop, draws the strokes, replaces redacted pixels with opaque black, and encodes a PNG. The toolbar, prompt, and dimming stay out of the image. [t3-client](t3-client/src/) uploads the PNG to T3 Code over the local loopback connection, starts or continues a thread, and checks the run for a reply. [agent-tools](agent-tools/src/) runs Claude Code, Codex, Antigravity or your own command with the PNG and reads its reply as it comes. It also reads the session's earlier messages from the tool's own files. The desktop app creates the capture, chat and notification windows on demand.

![ScreenAsk architecture. The desktop app coordinates the shortcut, overlay, and chat windows. It passes the frozen frame and selection to capture-core, then sends the resulting PNG and prompt through t3-client to local T3 Code.](docs/images/architecture.svg)

## Highlights

| Capability | How it works |
| --- | --- |
| Area or full display | Drag to select an area or press **Space** for the current display. Drag inside the crop to move it, drag a corner to resize it, or drag outside to start over. |
| Last area | Start a fresh capture on the same display and press **R** to select the area you last submitted. Review the new image and redraw any redactions before sending. |
| Pen and redaction | Circle a detail with **Pen** or drag a solid black rectangle with **Redact**. Marks stay anchored as you adjust the crop. The curved arrow undoes the latest visible mark. |
| Voice or keyboard | The prompt takes focus after selection. With Dictate running, hold **Caps Lock** to speak and release it to paste the transcript. |
| Chat | Each session has its own window. The reply appears while it is written, with one line for what the agent is doing now. Type below it to go on, copy a message or a code block, or continue in the tool with **Open**. The window remembers its size and position. |
| Whole conversation | Reply to an earlier session and the chat shows what was said in it, including what you typed in T3 Code, Claude Code, Codex or Antigravity, with your captures from the last 3 days. |
| Quick answer | Ask a one-off question with its own model, outside your normal destination. |
| Follow-ups | After your first successful send, **Resume** or **Ctrl + R** (**Command + R** on macOS) selects the last thread you used through ScreenAsk. Review the destination, then press **Enter** to send. |
| Tools | With more than one tool on, the first button in the card picks who gets the capture. ScreenAsk remembers the last one. Command tools offer your folders, their recent sessions and Quick answers. See [docs/tools.md](docs/tools.md). |
| Projects and threads | Click **Scratch** to see recent T3 threads. Search with partial words in any order. For example, `tok bri` finds “Tokyo itinerary” in “Brief”. Choose a project for a new thread, or use the chevron to browse its threads. Going back restores your search and position. |
| Background replies | Close the chat and keep working. A notification appears when the reply is there or when the agent needs you, and clicking it opens the chat again. |
| Delivery recovery | **Retry** keeps the image and prompt. If T3 doesn't confirm a follow-up, choose **Open** to see whether it arrived before you choose **Send again**. |

### Quick answer

Use the chevron beside **Quick answer** to search T3 models, starting with your favourites. ScreenAsk starts with **Claude Opus 5.5** at **High**. Choose another model if that provider is unavailable. Reasoning and speed controls follow the selected provider’s capabilities. ScreenAsk remembers these preferences separately for each model and provider.

Quick answer always starts a fresh Scratch thread. It leaves your normal destination, T3 defaults and **Resume** history alone. ScreenAsk asks for a concise answer and automatically settles the thread after a successful reply. Opening it from the chat keeps it active or reactivates it. Failed runs and requests for input stay active.

Choose **Last chat** in the tray or menu bar to bring back the latest chat, Quick answers included, until you quit.

### Overlay states

![ScreenAsk capture tools, Resume, Quick answer, the thread and project picker, a chat with a reply being written, and the notification for a reply.](docs/images/overlay-states.png)

## Build from source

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

The script installs and launches `~/Applications/ScreenAsk.app`. Allow **Screen Recording** on first capture and reopen ScreenAsk if prompted. The local build uses an ad hoc signature, so macOS may ask for permission again after an update. Downloaded releases keep it.

## Settings

ScreenAsk opens Settings the first time it starts. Turn on the tools you use, or choose **Set up with your agent** and paste the prompt to your coding agent. **Settings…** in the tray or menu bar opens it again. Changes save to a [settings file](docs/tools.md) as you make them.

## Connect to T3 Code

Turn on **T3 Code** in Settings and choose **Connect**. ScreenAsk requests **Full access** for the connection. A project running in Full access mode can execute commands and change files without further approval. Check the project's settings before sending a task.

Use **Refresh projects** to reload projects and threads immediately. The same menu lets you open the latest thread, enable **Start at sign-in**, or choose **Show notification** to reach its buttons by keyboard.

## Shortcuts

| Keys | Action |
| --- | --- |
| Win + Shift + D | Start a capture on Windows |
| Control + Option + Space | Start a capture on macOS |
| Space | Select the full display when no area is selected |
| R | Reuse the last submitted area before making a selection |
| F2 | Hide or restore the controls to draw underneath them |
| Ctrl + Z / Command + Z | Undo a pen stroke, redaction, or text edit |
| Ctrl + T / Command + T | Choose the tool while composing a question |
| Ctrl + K / Command + K | Search projects and threads while composing a question |
| Ctrl + R / Command + R | Select the last ScreenAsk thread while composing a question |
| ↑ / ↓, then Enter | Choose a destination and return to the prompt |
| → on a project | Browse its threads. Press Esc to return to all destinations. |
| Shift + Enter | Insert a line break in the prompt or the chat |
| Ctrl + Enter / Command + Enter | Ask a one-off question in Scratch using the Quick answer model |
| Enter | Send the question and selection, or the reply typed in a chat |
| Esc | Cancel a drag, close the picker, restore controls or leave a drawing tool. Press again as needed to cancel. In a chat, close it. What you typed stays for next time. |

## Access and privacy

- **Capture.** ScreenAsk keeps the frozen display in memory. Last area remembers the display and crop coordinates only until you quit. Each new capture starts with fresh pixels and no marks. When you send, the chosen tool and its provider receive the prompt and cropped PNG with redactions applied. The PNG also stays on this computer for 3 days, except for Quick answers in T3 Code. For command tools, so do your questions and the replies. See [what stays on this computer](docs/tools.md#what-stays-on-this-computer). Only **Copy** writes a reply to the clipboard.
- **Destinations.** ScreenAsk refreshes project and thread metadata in the background. It saves only the last successful thread ID and last named project ID locally for the picker. Titles stay in memory.
- **Connection.** ScreenAsk pairs through the T3 CLI and stores the credential with Windows DPAPI or the macOS login Keychain. It requests `orchestration:read`, `orchestration:operate`, `settings:write`, and `source-control:write`. Revoke access in T3 Code under **Sharing & access**.
- **Chats.** To show a session's earlier messages, ScreenAsk reads them from T3 Code or from the files the tool keeps in your home folder. It changes nothing there and sends them nowhere. The latest chat stays in memory until you quit. Chat windows hide during capture. Markdown images do not load remote content. Web links open only when selected.
- **Quick answers.** Model preferences are stored locally. Settled conversations remain in T3.
- **Updates.** Once a day, ScreenAsk asks GitHub for the latest version and downloads it when it is newer. It installs only when you choose **Restart**.
- **Notifications.** Previews can show your prompt and the answer. A failed question stays in its chat until you retry it, close the chat and start another, or quit. Quitting stops reply checks and leaves launched threads running.

## Windows performance

On Windows 11 x64, the [release executable at ce79e94](https://github.com/faqihxdev/screen-ask/commit/ce79e948b92df2cafae44c1e9d4afa94e77d5b54) measured 6.6 MiB on disk. In one idle measurement, the tray process had a 19.6 MiB working set and no WebView2 child processes. During capture, ScreenAsk also holds a full display frame in memory and renders the overlay.

## Development

```powershell
git config core.hooksPath .githooks
pwsh -File ./check.ps1
```

The [check script](check.ps1) requires PowerShell 7 and Node.js on both platforms. It checks crate dependencies, JavaScript syntax, formatting, and Clippy, then runs the Rust tests, builds the release binary, and exercises every window with synthetic data. CI runs the same checks on Windows and macOS.

| Command | What it verifies |
| --- | --- |
| `cargo test --locked --workspace --release` | Rust tests for cropping, markup, pairing, and T3 requests |
| `target/release/screenask --check-ui` | Hidden capture, notification, chat and Settings windows using generated pixels, without reading a display or contacting T3 |
| `cargo run --release --example synthetic` | Project and thread discovery through an existing T3 connection |

**Live test.** Adding `-- --live` to the last command creates a real Scratch thread and asks the configured provider to read four digits from a generated image.

## License

[MIT](LICENSE)
