# ScreenAsk

Press **Ctrl + Alt + Space** anywhere on Windows to ask T3 Code about the screen under your pointer. Drag a rectangle or press **Space** for that monitor. The prompt takes keyboard focus as soon as you finish selecting.

- **Pen** marks up the selection. Draw as many strokes as you need. The curved arrow undoes the last one. Choose **Area** to start a new crop.
- Type or hold **Caps Lock** with Dictate running. Wait for your transcript to appear. **Shift + Enter** inserts a line break.
- Choose **Scratch** for a general question or select a T3 project to work in its checkout. **Enter** starts a new thread using the project's default T3 access mode. **Esc** cancels.
- Click **Open** on a reply notification or right-click the tray icon to open the latest thread. Refresh the project list there after adding a project. Click the tray icon to capture if another app owns the shortcut.

## Installation

Use Windows with the .NET 10 SDK, PowerShell 7 and a running local T3 Code desktop app with image-capable models. Run `pwsh -File ./install.ps1`. Quit from the tray menu before installing an update.

Right-click the ScreenAsk tray icon and select **Start at sign-in** to toggle automatic launch for your Windows account. A check mark means the shortcut is in your Startup folder. Quitting ScreenAsk leaves that preference in place. T3 Code must be running to send a capture.

Click **Connect** to allow full access. In projects that use Full access, the agent can run commands and change files without asking for approval. T3 requires orchestration read and operate permissions plus settings and source control write access for this connection. ScreenAsk exchanges a one-minute local pairing code for an MCP session encrypted for your Windows account. To revoke access, open Sharing & access in T3 Code.

## Privacy

The frozen monitor image stays in memory. Sending uploads a PNG of the selected pixels and pen marks to T3. T3 and its configured provider process the prompt and attachment. ScreenAsk leaves the clipboard alone. Dictate handles its own transcription and pasting. Notification previews contain your prompt and answer. Quitting stops reply checks and leaves launched threads running in T3.

## App icon

The tray and executable share the Focus icon. After editing the vector, rebuild the Windows icon from the repository root with ImageMagick 7.

```powershell
magick -background none -size 1024x1024 app/Focus.svg -depth 8 -compress Zip -define icon:auto-resize=256,128,96,64,48,40,32,24,20,16 app/Focus.ico
```

## Verification

Run `pwsh -File ./check.ps1` to build and test offline. In PowerShell, run `. ./sdk.ps1` first for these optional checks:

- `dotnet run --project tests -c Release -- --desktop` checks the monitor dimensions in memory and registers the shortcut briefly. Quit ScreenAsk first.
- `dotnet run --project tests -c Release -- --connect` pairs if needed and verifies the connection's full-access ceiling without starting a thread.
- `dotnet run --project tests -c Release -- --probe` pairs if needed, lists projects, uploads a generated PNG and requests its removal.
- `dotnet run --project tests -c Release -- --live` creates one real Scratch thread with a generated image and verifies the reply. This uses the configured provider.
