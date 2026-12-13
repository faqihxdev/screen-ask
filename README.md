# ScreenAsk

Press **Ctrl + Alt + Space** on Windows or **Control + Option + Space** on macOS. Drag over part of the display under your pointer, or press **Space** to select the display.

- Drag a corner to resize the selection. Drag inside to move it, or outside to select a different area. **Screen** expands to the display and **Area** returns to the previous crop.
- Choose **Pen** to draw. Use the curved arrow to undo a mark. **F2** hides or restores the controls so you can draw underneath them. **Esc** leaves Pen mode before cancelling the capture.
- Type a question or dictate into the focused prompt. With Dictate, release Caps Lock and wait for the transcript. **Shift + Enter** inserts a line break.
- Keep **Scratch** or search for a T3 project. **Enter** sends the selection and starts a new thread using that project's defaults. **Esc** closes the project list or cancels capture.
- Open a reply from the notification. Choose **Show notification** in the tray or menu bar menu to reach its buttons by keyboard. The menu also opens the latest thread, refreshes projects and toggles **Start at sign-in**. On Windows, left-click the icon to capture and right-click for the menu.

## Install from source

Install stable Rust with Clippy and rustfmt, the native build tools for your platform, and the T3 Code desktop app with an image-capable model. Open T3 Code once to install its local CLI. Quit any running copy of ScreenAsk before updating.

- **Windows** requires WebView2, Node.js and PowerShell 7. Run `pwsh -File ./install.ps1`. The executable and Start menu shortcut are installed for your account. Existing sign-in shortcuts keep working.
- **Mac** requires Xcode command line tools. Run `bash desktop/install-mac.sh`. Open ScreenAsk from your Applications folder. Allow Screen Recording on first capture and reopen the app if macOS requests it. The local build uses an ad hoc signature. Updates may require renewed approval.

## Access and privacy

Choose **Connect to T3 Code** in the menu to allow full access. ScreenAsk pairs through T3’s local CLI and stores the connection using Windows DPAPI or the Mac login Keychain. The T3 connection requests orchestration read and operate, settings write and source control write. A project using Full access can run commands and change files without additional prompts. Revoke access in T3 Code under Sharing & access.

The frozen display stays in memory. Sending uploads the selected pixels and pen marks as a PNG to local T3 Code. Its configured provider receives your prompt and image. The clipboard is untouched. Notifications preview prompts and answers. A failed delivery stays in memory until you retry, dismiss it or quit. Quitting stops reply checks and leaves launched threads running.

## Development

Run `pwsh -File ./check.ps1` with Node.js and PowerShell 7. It checks dependency boundaries, JavaScript syntax, formatting, Clippy, Rust tests, the release build and both embedded webviews with synthetic data. Enable the same pre-commit checks with `git config core.hooksPath .githooks`.

The native checks can also run directly with `cargo test --workspace --release` and `target/release/screenask --check-ui`. The UI check runs hidden, without capturing a display or contacting T3.

With an existing connection, `cargo run --release --example synthetic` counts available projects. Adding `-- --live` creates one real Scratch thread from a generated image and checks its reply. This uses the configured provider.
