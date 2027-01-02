# <img src="desktop/icons/logo.svg" width="24" height="24" alt="" /> ScreenAsk

Ask your coding agent about anything on your screen. Press a shortcut, drag a box, circle what matters, and the question goes to T3 Code, Claude Code, Codex, Antigravity or any command, with the reply streaming into a small chat window.

A Windows tray and macOS menu bar app in beta. Your capture goes only to the agent you pick, with redactions blacked out first.  
[Demo](#demo) · [Architecture](#architecture) · [Highlights](#engineering-highlights) · [Install](#install) · [Set up with an agent](#set-up-with-an-agent) · [Checks](.github/workflows/check.yml)

<a id="demo"></a>

<img alt="ScreenAsk demo. A checkout total is wrong. The user boxes and circles it, picks Claude Code and a model, and asks why. The reply streams into a chat window, and a follow-up fixes the total on the page." src="docs/images/demo.webp" />

## Architecture

The Rust desktop app freezes one frame, the capture overlay returns your selection, and capture-core crops it, draws your pen marks and blacks out redactions before any PNG exists. t3-client hands it to T3 Code over loopback, or agent-tools runs your CLI agent and reads its output as it streams; only the agent talks to its model provider.

<img alt="ScreenAsk architecture. A shortcut starts the desktop app, which shows a frozen frame in the capture overlay. capture-core turns the selection into a PNG with redactions blacked out. Agent clients send it to T3 Code over loopback or to Claude Code, Codex, Antigravity or a command, and stream the reply into the chat window. Earlier messages are read from each tool's session files. Only the agents reach the model providers." src="docs/images/architecture.svg" />

## Engineering highlights

| Area | Implementation |
| --- | --- |
| **Redaction** | [capture-core](capture-core/src/lib.rs) draws pen ink first, then replaces redacted pixels with opaque black, so ink can't leak through a redaction. The toolbar, prompt and dimming never reach the image. |
| **Command safety** | [agent-tools](agent-tools/src/command.rs) never hands a question to `cmd.exe`, which reads arguments again as code. npm, pnpm and Scoop shims are resolved to the program they start, and a timeout stops the whole process tree. |
| **Local only** | [t3-client](t3-client/src/rpc.rs) refuses any T3 address that isn't plain loopback, such as `127.0.0.1.evil.test` or `http://x@localhost`. The credential is kept with Windows DPAPI or the macOS Keychain. |
| **Sent once** | A capture goes to T3 in one send request. When T3 doesn't confirm it, ScreenAsk discards the upload instead of sending again, and one click never sends a question twice. Tests in [routing.rs](t3-client/src/rpc/routing.rs) and [chat.rs](desktop/src/chat.rs) cover both. |
| **Checked windows** | `screenask --check-ui` drives hidden capture, notification, chat and Settings windows with generated pixels and a streamed reply, on Windows and macOS in [CI](.github/workflows/check.yml). Updates are signed and install only when you choose **Restart**. |

## Install

- **Windows:** [download the installer](https://github.com/faqihxdev/screen-ask/releases/latest/download/ScreenAsk-Windows-x64-setup.exe) and run it. If SmartScreen appears, choose **More info**, then **Run anyway**.
- **macOS:** [download the disk image](https://github.com/faqihxdev/screen-ask/releases/latest/download/ScreenAsk-macOS-universal.dmg) and drag ScreenAsk to Applications. If macOS blocks it, choose **Open Anyway** in **System Settings > Privacy & Security**.

Settings opens on first start: turn on the agents you use. Then press **Win + Shift + D** (Windows) or **Control + Option + Space** (macOS), drag a box, type a question and press **Enter**. The warnings appear because the downloads have no paid Microsoft or Apple certificate.

## Set up with an agent

Paste this into Claude Code, Codex, Antigravity, Cursor or T3 Code. It follows the [setup skill](skills/screenask/SKILL.md):

```text
Set up ScreenAsk for me by following https://github.com/faqihxdev/screen-ask/blob/main/skills/screenask/SKILL.md
```

Your agent installs ScreenAsk, finds the agents on your computer, asks which folders they may use, and checks that each one replies. To set it up by hand, follow [docs/tools.md](docs/tools.md).

<details>
<summary><strong>Keep the skill</strong>: for later changes, such as adding a tool</summary>

Run the line for your agent. It needs Node.js 22.20 or later. T3 Code uses the skills of the agent it runs.

| Agent | Command |
| --- | --- |
| Claude Code | `npx skills add faqihxdev/screen-ask -g -a claude-code` |
| Codex | `npx skills add faqihxdev/screen-ask -g -a codex` |
| Antigravity | `npx skills add faqihxdev/screen-ask -g -a antigravity-cli` |
| Cursor | `npx skills add faqihxdev/screen-ask -g -a cursor` |

</details>

<details>
<summary><strong>Features</strong>: selection, pen and redaction, chat, models, destinations</summary>

| Capability | How it works |
| --- | --- |
| Area or full display | Drag to select an area or press **Space** for the current display. Drag inside the crop to move it, drag a corner to resize it, or drag outside to start over. |
| Last area | Start a fresh capture on the same display and press **R** to select the area you last submitted. Review the new image and redraw any redactions before sending. |
| Pen and redaction | Circle a detail with **Pen** or drag a solid black rectangle with **Redact**. Marks stay anchored as you adjust the crop. The curved arrow undoes the latest visible mark. |
| Voice or keyboard | Built-in voice works without extra apps: Quick Ask (**Win + Shift + E** on Windows, **Control + Option + A** on macOS) listens automatically, stops after a brief pause and sweeps a short countdown ring around Send, while typing cancels the mic immediately. In Capture and Chat, click the mic button to dictate. Works out of the box with Windows or macOS Speech, or add an optional Gemini API key in Settings for Gemini Live. |
| Chat | Each session has its own window. The reply appears while it is written, with one line for what the agent is doing now. Type below it to go on, copy a message or a code block, or continue in the tool with **Open**. The window remembers its size and position. |
| Whole conversation | Reply to an earlier session and the chat shows what was said in it, including what you typed in T3 Code, Claude Code, Codex or Antigravity, with your captures from the last 3 days. |
| Model, reasoning and speed | The chip beside the send button shows what your question runs with, such as **6.3 Astra High** and a bolt for Fast. Click it to change any of them, in the card or in a chat. ScreenAsk remembers your choice for each tool. A chat keeps its own, and a change there applies from your next message. Until you choose, it shows what the tool itself starts with, tagged in the list as its default, such as **Codex default**. |
| Scratch | For a one-off question, leave the project on **Scratch**. In T3 Code, a Scratch thread settles itself after its reply, so it leaves the active list. |
| Follow-ups | After your first send, **Resume** or **Ctrl + R** (**Command + R**) selects the last thread you used through ScreenAsk. **Last chat** in the tray or menu bar brings back the latest chat until you quit. |
| Tools | With more than one tool on, the first button in the card picks who gets the capture. ScreenAsk remembers the last one. Command tools offer your folders, their recent sessions and their models. See [docs/tools.md](docs/tools.md). |
| Projects and threads | Click **Scratch** to see recent T3 threads. Search with partial words in any order: `tok bri` finds “Tokyo itinerary” in “Brief”. Use the chevron on a project to browse its threads. |
| Background replies | Close the chat and keep working. A notification appears when the reply is there or when the agent needs you, and clicking it opens the chat again. |
| Delivery recovery | **Retry** keeps the image and prompt. If T3 doesn't confirm a follow-up, choose **Open** to see whether it arrived before you choose **Send again**. |
| Tray and menu bar | **Settings…** reopens Settings, which saves to a [settings file](docs/tools.md) as you change it. The same menu refreshes projects, opens the latest thread, turns on **Start at sign-in**, and offers **Show notification** to reach its buttons by keyboard. |

![ScreenAsk capture tools, Resume, the model chip, the thread and project picker, a chat with a reply being written, and the notification for a reply.](docs/images/overlay-states.png)

</details>

<details>
<summary><strong>Shortcuts</strong>: capture, overlay and chat keys</summary>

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
| Enter | Send the question and selection, or the reply typed in a chat |
| Esc | Cancel a drag, close the picker, restore controls or leave a drawing tool. Press again as needed to cancel. In a chat, close it. What you typed stays for next time. |

</details>

<details>
<summary><strong>Access and privacy</strong>: what is sent, stored and read</summary>

- **Capture.** ScreenAsk keeps the frozen display in memory. Last area remembers the display and crop coordinates only until you quit. Each new capture starts with fresh pixels and no marks. When you send, the chosen tool and its provider receive the prompt and cropped PNG with redactions applied. The PNG also stays on this computer for 3 days. For command tools, so do your questions and the replies. See [what stays on this computer](docs/tools.md#what-stays-on-this-computer). Only **Copy** writes a reply to the clipboard.
- **Voice.** The microphone stays closed until you start voice input or open Quick Ask with auto-listen on, and closes as soon as you stop, cancel or type. Without a Gemini API key, speech recognition uses built-in Windows Speech or macOS Speech (on-device when supported). With an optional Gemini API key (stored with Windows DPAPI or the macOS Keychain), ScreenAsk streams microphone audio directly to Google's Gemini Live API for transcription.
- **T3 Code.** Turn on **T3 Code** in Settings and choose **Connect**. ScreenAsk pairs through the T3 CLI and requests **Full access**: `orchestration:read`, `orchestration:operate`, `settings:write` and `source-control:write`. A project in Full access mode can run commands and change files without further approval, so check the project's settings before sending a task. Revoke access in T3 Code under **Sharing & access**.
- **Destinations.** ScreenAsk refreshes project and thread metadata in the background. It saves only the last successful thread ID and last named project ID locally for the picker. Titles stay in memory.
- **Chats.** To show a session's earlier messages, ScreenAsk reads them from T3 Code or from the files the tool keeps in your home folder. It changes nothing there and sends them nowhere. The latest chat stays in memory until you quit. Chat windows hide during capture. Markdown images do not load remote content. Web links open only when selected.
- **Updates.** Once a day, ScreenAsk asks GitHub for the latest version and downloads it when it is newer. It installs only when you choose **Restart**.
- **Notifications.** Previews can show your prompt and the answer. A failed question stays in its chat until you retry it, close the chat and start another, or quit. Quitting stops reply checks and leaves launched threads running.

</details>

<details>
<summary><strong>Build from source</strong>: Windows and macOS installers</summary>

Install stable Rust and the native build tools for your platform. For T3 Code, open the T3 Code desktop app once to install its local CLI, and choose a model that accepts images. Quit ScreenAsk before installing an update, then run from the repository root:

| System | Needs | Command |
| --- | --- | --- |
| Windows | WebView2, Node.js, PowerShell 7, Clippy and rustfmt | `pwsh -File ./install.ps1` |
| macOS | Xcode Command Line Tools | `bash desktop/install-mac.sh` |

The Windows installer runs the project checks, adds a Start menu shortcut and launches ScreenAsk. The macOS script installs `~/Applications/ScreenAsk.app`. Allow **Screen Recording** on first capture. The local build has an ad hoc signature, so macOS may ask again after an update; downloaded releases keep the permission.

</details>

<details>
<summary><strong>Development</strong>: checks, proof and performance</summary>

```powershell
git config core.hooksPath .githooks
pwsh -File ./check.ps1
```

The [check script](check.ps1) needs PowerShell 7 and Node.js. It checks crate dependencies, JavaScript syntax, formatting and Clippy, runs the Rust tests, builds the release binary and exercises every window with synthetic data. CI runs the same checks on Windows and macOS.

| Command | What it verifies |
| --- | --- |
| `cargo test --locked --workspace --release` | Cropping, markup, pairing, T3 requests and each agent's output format |
| `target/release/screenask --check-ui` | Hidden capture, notification, chat and Settings windows using generated pixels, without reading a display or contacting T3 |
| `cargo run --release --example synthetic` | Project and thread discovery through an existing T3 connection. Adding `-- --live` creates a real Scratch thread. |

On Windows 11 x64, the [release executable at ce79e94](https://github.com/faqihxdev/screen-ask/commit/ce79e948b92df2cafae44c1e9d4afa94e77d5b54) measured 6.6 MiB on disk. Idle, the tray process had a 19.6 MiB working set and no WebView2 child processes. See [perf/README.md](perf/README.md).

</details>

Found a bug? [Open an issue](https://github.com/faqihxdev/screen-ask/issues).

## License

[MIT](LICENSE)
