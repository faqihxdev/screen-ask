# Tools

ScreenAsk sends a capture to one of these tools:

| Tool | Id | How |
| --- | --- | --- |
| T3 Code | `t3` | Connects to the running app |
| Claude Code | `claude` | Runs `claude -p` in the background |
| Codex | `codex` | Runs `codex exec` in the background |
| Antigravity | `antigravity` | Runs `agy -p` in the background |
| Anything else | your own id | Runs the command you give it |

Pick the tool in the capture card, then where it goes: a new session in one of your folders or in Scratch, or a reply to one of the tool's last 20 ScreenAsk sessions. The picker shows when more than one tool is on. T3 Code joins it once it is connected.

Each session has a chat window that opens when you send. It shows the reply while it is written, with one line under it for what the agent is doing now. Type in the box below to go on. If a run fails, **Retry** sends the same question and capture again. **Open** continues the session in the tool's own terminal or app.

When you reply to a session, the chat shows up to 200 of its last messages, including the ones you typed in the tool itself:

| Tool | Text while it is written | Messages from |
| --- | --- | --- |
| T3 Code | A paragraph at a time | T3 Code |
| Claude Code | A few words at a time | `~/.claude/projects` |
| Codex | A message at a time, because `codex exec` sends no less | `~/.codex/sessions` |
| Antigravity | A few words at a time | `~/.gemini/antigravity-cli` |
| Anything else | As the command prints it | What you asked through ScreenAsk |

ScreenAsk only reads those folders, and follows `CLAUDE_CONFIG_DIR` and `CODEX_HOME`. If a tool changes how it saves sessions, the chat falls back to what you asked through ScreenAsk.

The chip beside the send button picks the model, its reasoning and its speed. ScreenAsk remembers your last pick for each tool.

Until you pick one, the chip shows what the tool itself starts with. The list tags that model, for example **Codex default**, and clicking it goes back to following the tool:

| Tool | Where its default comes from |
| --- | --- |
| T3 Code | The default model in its settings, for all projects or the one you chose |
| Claude Code | The folder's settings, then yours, then the default Claude Code lists for your account |
| Codex | Your `config.toml`, then the first model Codex lists for your account |

When ScreenAsk can't tell, the list has a **Default model** row instead. That happens when you replace the built-in command, when a folder's `.codex/config.toml` picks a model, or when a folder's Claude Code settings set `ANTHROPIC_` variables. The tool then picks the model itself.

| Tool | Models | Reasoning | Fast |
| --- | --- | --- | --- |
| T3 Code | The ones T3 Code offers | Where the model has levels | Where the model has it |
| Claude Code | The latest ones Claude Code lists for your account. ScreenAsk asks it at most once an hour, without sending a message | Low to Max | No |
| Codex | The ones Codex lists for your account in `~/.codex/models_cache.json` | Where the model has levels | New sessions only. Codex keeps the speed a session started with |
| Anything else | `models` in the settings file | No | No |

Reasoning and Fast need the built-in `new` and `resume` commands. If you replace those, the chip offers the model alone.

Runs use each tool's own permission settings. ScreenAsk adds no permission flags. A run that stops for approval shows as needing your input.

## Settings file

Settings opens from the tray or menu bar. Agents can edit the file directly:

- Windows: `%APPDATA%\ScreenAsk\settings.json`
- macOS: `~/Library/Application Support/ScreenAsk/settings.json`

ScreenAsk reads it again before each capture, so changes apply without a restart.

```json
{
  "default": "claude",
  "folders": ["C:/Users/me/code/site", "C:/Users/me/code/api"],
  "tools": {
    "t3": { "enabled": true },
    "claude": { "enabled": true },
    "codex": { "enabled": false },
    "gemini": {
      "name": "Gemini CLI",
      "new": ["gemini", "-p", "{prompt}\n\nThe screenshot is at {image}"],
      "output": "text"
    }
  }
}
```

- `default`: the tool the capture card picks first. After that it starts with the tool you used last, until `default` changes.
- `folders`: where command tools can run. Each capture can also go to Scratch, an empty folder ScreenAsk keeps.
- `tools`: built-in ids need only `enabled`. Any field you set replaces the preset's. A listed tool is on unless `enabled` is `false`.

## Custom tools

| Field | Meaning |
| --- | --- |
| `name` | Shown in the capture card |
| `new` | Command that starts a session |
| `resume` | Command that continues one. Without it, replies have no reply box and the capture card lists no sessions |
| `open` | Command that opens a session in the tool's own terminal or app. ScreenAsk opens a terminal only for the built-in commands, so start one here if the tool needs it |
| `output` | `text`, `jsonl`, `claude`, `codex` or `antigravity` |
| `models` | Models to choose from, passed as `{model}`, which belongs in `resume` too. Without `models`, the tool uses its own default. For Claude Code and Codex it replaces the built-in list |

Commands are arrays, run without a shell, in the chosen folder. On Windows, npm and Scoop launchers work because ScreenAsk starts the program behind them. Other `.cmd` and `.bat` files are refused, because they can run parts of your question as commands. Use the program itself or a PowerShell script.

Placeholders:

| Placeholder | Value |
| --- | --- |
| `{prompt}` | What you typed |
| `{image}` | Absolute path of the capture PNG |
| `{image_dir}` | The folder that holds the capture PNG |
| `{folder}` | The folder the run uses |
| `{session}` | Session id from an earlier run |
| `{model}` | The chosen model. No value for **Default model** |

An argument whose placeholder has no value, such as `{image}` in a typed reply, is dropped with the flag right before it when that flag starts with `-`. An argument that also holds `{prompt}` stays, and loses only the line with the missing value.

### Output

- `text`: all of stdout is the reply. The chat shows it as the command prints it.
- `jsonl`: one JSON object per line. These show progress in the chat:
  - `{"delta": "…"}` adds text to the reply, in Markdown.
  - `{"activity": "Reading notes.md"}` replaces the line that says what the agent is doing. With an empty value it says "Working".

  Of these, ScreenAsk keeps the last value:
  - `{"session": "abc"}` lets replies continue this session through `resume`.
  - `{"text": "…"}` is the whole reply, in Markdown. It replaces the deltas. Without it, the deltas are the reply.
  - `{"status": "completed" | "waiting" | "failed"}`, `completed` by default.
  - `{"link": "https://…"}` is what **Open** opens when there is no `open` command.
- `claude`, `codex` and `antigravity` read those tools' own JSON output.

A non-zero exit fails the run and shows the tool's own error message, or the end of stderr. A run stops after 30 minutes.

A wrapper script that prints `jsonl` connects any tool. Ask your agent to set one up with the [ScreenAsk skill](../skills/screenask/SKILL.md).

## What stays on this computer

ScreenAsk keeps these in `%LOCALAPPDATA%\dev.faqihx.screenask` on Windows and `~/Library/Application Support/dev.faqihx.screenask` on macOS:

- `captures`: the PNG of each run that has a session, so follow-ups can look at it again and the chat can show it. Each one is in its own folder and is deleted after 3 days, at the next capture or start. A run without a session, or one that failed, deletes its PNG when it ends. Captures sent to T3 Code are kept the same way.
- `chats`: for each session in `sessions.json`, your questions and the replies, so the chat has something to show when the tool keeps no history. They go when the session leaves that list. For T3 Code it only notes which capture belongs to which run, for 3 days.
- `chat-window.json`: the size and position of the last chat window you moved.
- `sessions.json`: the last 20 sessions of each tool that can resume, with their id, folder, model, time and the first line of your question.

The models Claude Code lists are in `claude_models.json`, in `%LOCALAPPDATA%\ScreenAsk` on Windows and `~/Library/Application Support/ScreenAsk` on macOS.

## Check a tool

```sh
screenask --check-tool claude
```

This sends a small test image to the tool, prints the reply, and exits 0 when the reply arrives. It works for built-in tools that are not enabled too. On Windows, add `| Out-Host` in PowerShell to wait for the reply and set `$LASTEXITCODE`.
