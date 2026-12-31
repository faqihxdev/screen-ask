---
name: screenask
description: Installs and sets up ScreenAsk, the Windows and macOS app that sends part of the screen and a question to a coding agent. Use when the user asks to install, set up, configure, update or fix ScreenAsk, to choose which agents or folders it uses, or to connect another command-line tool to it.
license: MIT
---

# Set up ScreenAsk

ScreenAsk sends a screenshot and a question to T3 Code, Claude Code, Codex, Antigravity or any command. The settings format is in [docs/tools.md](https://raw.githubusercontent.com/faqihxdev/screen-ask/main/docs/tools.md). Read it before step 3.

If you opened this file from a URL, fetch the `references/` files it links from `https://raw.githubusercontent.com/faqihxdev/screen-ask/main/skills/screenask/`.

Rules for the whole setup:

- Download ScreenAsk only from `github.com/faqihxdev/screen-ask`.
- Leave SmartScreen, Gatekeeper and each agent's permission settings as they are. The user changes those.
- Ask only the two questions in step 3, and before updating an installed copy. If nobody can answer, use the defaults, skip the update and say so.

## 1. Install ScreenAsk

Follow [references/install.md](references/install.md) to find the installed copy, or to install or update from the latest release. Keep the path of the executable it finds. The steps below call it `<screenask>`.

If ScreenAsk is missing and there is no release for this system, stop and tell the user. Build from source only if they ask.

## 2. Find the agents

| Id | Installed when |
| --- | --- |
| `claude` | `claude --version` works |
| `codex` | `codex --version` works |
| `antigravity` | `agy --version` works |
| `t3` | `~/.t3/bin/t3` exists (`t3.cmd` on Windows) |

For any other tool the user names, follow [references/custom-tools.md](references/custom-tools.md) after step 3. If you find none and they name none, stop and tell the user.

## 3. Write the settings

Ask both questions in one message, with these defaults:

- **Which folders can agents work in?** Default: the root of the git repository you are in, if any. Never the home folder or a drive root. Scratch, an empty folder, is always available.
- **Which tool comes first?** Default: the agent you are, if step 2 found it. Otherwise the first one found.

The file is `%APPDATA%\ScreenAsk\settings.json` on Windows and `~/Library/Application Support/ScreenAsk/settings.json` on macOS.

1. If it exists, read it and copy it to `settings.json.bak` beside it. If it is not valid JSON, show the user the error and stop.
2. Change only these keys and keep every other one:
   - `default`: the chosen id. It must be an enabled tool.
   - `folders`: add the chosen folders to the ones already there, without duplicates. Use absolute paths, with `/` on Windows too.
   - `tools.<id>.enabled`: only for ids in the table that have no `enabled` yet. Use `true` for an agent you found and `false` for one you didn't. If an agent you found is already set to `false`, leave it and tell the user.
3. Save as UTF-8 without a byte order mark. In PowerShell, use `ConvertTo-Json -Depth 10` and `[IO.File]::WriteAllText($path, $json)`. The default depth breaks the command arrays, and `Set-Content -Encoding utf8` in version 5.1 adds the mark.
4. Read the file back and parse it.

## 4. Check each tool

Each check sends one real request to the tool. Run it for every tool you enabled or added, except `t3`:

```powershell
& '<screenask>' --check-tool claude | Out-Host; $LASTEXITCODE   # Windows PowerShell or pwsh
```

```sh
PATH=/usr/bin:/bin:/usr/sbin:/sbin '<screenask>' --check-tool claude; echo $?   # macOS
```

The pipe makes PowerShell wait for ScreenAsk. The short `PATH` on macOS is the one ScreenAsk gets when it starts from Finder.

A check passes when it prints a reply and exits 0. If it fails, use the table below, fix the cause and run it again. After two failed fixes, or when only the user can fix it, leave the tool's settings in place and report the error. If that tool is the default, set `default` to one that passed.

For `t3`, ask the user to open T3 Code and choose **Connect to T3 Code** in ScreenAsk's Settings or its tray or menu bar menu. Tell them it asks for full access to T3 Code.

## 5. Hand over

Open ScreenAsk if it is not running. Then tell the user, briefly:

- The shortcut: **Win + Shift + D** on Windows, **Control + Option + Space** on macOS. Drag a box, type a question, press **Enter**.
- On macOS, the first capture asks for **Screen Recording**. Only they can allow it, under System Settings > Privacy & Security. They then reopen ScreenAsk.
- Which tools passed, which failed and why, the default tool and the allowed folders.
- **Settings** in the tray or menu bar changes all of this later.

## Troubleshooting

| Problem | Do this |
| --- | --- |
| The tool works in a terminal, but ScreenAsk can't find it | Apps started from the desktop can have a different `PATH`. Quit and reopen ScreenAsk. For a custom tool, use absolute paths in its command. |
| The check says the tool needs input or approval | The tool stopped for a permission it can't ask for in the background. Tell the user which one. They decide whether to allow it in that tool's own settings. |
| The check reports a sign-in error | Ask the user to run the tool once in a terminal and sign in. |
| The check prints nothing and a capture starts | This copy is too old for `--check-tool`. Press **Esc**, then update it with step 1. |
| Settings are ignored or show an error | Parse the file. Look for a byte order mark, a trailing comma or an unescaped `\` in a path. |
| T3 Code won't connect | Open the T3 Code desktop app once so it installs its CLI, then connect again. |
| The shortcut does nothing | Another app has it. Use **Capture** in the tray or menu bar. |
