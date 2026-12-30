# Connect another command-line tool

The tool must run a prompt without a terminal window to type in, and be able to read an image from a path. Read its `--help` and its docs for the installed version to find:

- the flag that runs one prompt and exits
- the flag that prints JSON, and which fields hold the reply and the session id
- the flag that continues a session by id

Use a wrapper script when the tool has sessions, when it needs the prompt on stdin, or on Windows when `(Get-Command <tool>).Source` ends in `.cmd` or `.ps1`. PowerShell can change quotes in a prompt passed on as an argument, and ScreenAsk refuses `.cmd` and `.bat` files other than npm and Scoop launchers. Otherwise a `text` command is enough.

Pick a short lowercase id, such as `gemini`. Do not reuse `t3`, `claude`, `codex` or `antigravity`.

## A text command

Add this under `tools`, with the absolute path from `command -v <tool>` or `(Get-Command <tool>).Source`:

```json
"mytool": {
  "enabled": true,
  "name": "My Tool",
  "new": ["/absolute/path/to/mytool", "--print", "{prompt}\n\nRead the screenshot at {image} first."],
  "output": "text"
}
```

Everything the tool prints on stdout becomes the reply, shown as it is printed. The chat has no reply box, because there is no session to continue.

## A wrapper script

The scripts below connect Gemini CLI. For another tool, change the marked part. Save the script in a `tools` folder beside `settings.json`.

A wrapper prints one JSON object per line: `session`, then `text`. If the tool can stream, print `{"delta": "…"}` for each piece of the reply as it comes, and `{"activity": "Running tests"}` for each step the tool reports, and flush every line. Send anything else to stderr. Exit with the tool's own code when it fails, so ScreenAsk shows the error.

### Windows: `gemini.ps1`

```powershell
param([string]$Prompt, [string]$Image, [string]$Session)
$ErrorActionPreference = 'Stop'
$utf8 = New-Object Text.UTF8Encoding $false
[Console]::InputEncoding = $utf8
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8
if ($Image) { $Prompt += "`n`nRead the screenshot at $Image first." }

# Change from here for another tool. The prompt goes in on stdin.
$tool = 'C:/path/to/gemini.ps1'   # From (Get-Command gemini).Source
$flags = @('--output-format', 'json')
if ($Image) { $flags += '--include-directories', (Split-Path $Image) }
if ($Session) { $flags += '--resume', $Session }
$out = $Prompt | & $tool @flags
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$reply = ($out -join "`n") | ConvertFrom-Json
$id = $reply.session_id
$text = $reply.response
# To here.

if ($id) { @{ session = $id } | ConvertTo-Json -Compress }
@{ text = $text } | ConvertTo-Json -Compress
```

```json
"gemini": {
  "enabled": true,
  "name": "Gemini CLI",
  "new": ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "C:/Users/me/AppData/Roaming/ScreenAsk/tools/gemini.ps1", "-Prompt:{prompt}", "-Image:{image}"],
  "resume": ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "C:/Users/me/AppData/Roaming/ScreenAsk/tools/gemini.ps1", "-Session:{session}", "-Prompt:{prompt}", "-Image:{image}"],
  "output": "jsonl"
}
```

Keep each value in the same argument as its name. In `"-Prompt", "{prompt}"`, PowerShell reads a question that starts with `-` as another parameter.

### macOS: `gemini.sh`

```sh
#!/bin/sh
set -eu
# Add the folders that `command -v gemini` and `command -v node` print.
PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$PATH"
prompt='' image='' session=''
while [ $# -ge 2 ]; do
  case $1 in
    --prompt) prompt=$2 ;;
    --image) image=$2 ;;
    --session) session=$2 ;;
  esac
  shift 2
done
[ -z "$image" ] || prompt="$prompt

Read the screenshot at $image first."

# Change from here for another tool. The prompt goes in on stdin.
set -- --output-format json
[ -z "$image" ] || set -- "$@" --include-directories "$(dirname "$image")"
[ -z "$session" ] || set -- "$@" --resume "$session"
out=$(printf '%s' "$prompt" | gemini "$@")
printf '%s' "$out" | jq -c '(.session_id // empty | {session: .}), {text: .response}'
# To here.
```

```json
"gemini": {
  "enabled": true,
  "name": "Gemini CLI",
  "new": ["/bin/sh", "/Users/me/Library/Application Support/ScreenAsk/tools/gemini.sh", "--prompt", "{prompt}", "--image", "{image}"],
  "resume": ["/bin/sh", "/Users/me/Library/Application Support/ScreenAsk/tools/gemini.sh", "--session", "{session}", "--prompt", "{prompt}", "--image", "{image}"],
  "output": "jsonl"
}
```

`jq` comes with recent macOS versions. If `command -v jq` finds nothing, ask before running `brew install jq`.

## Check it

1. Run the wrapper by hand with a short prompt, an image path with a space in it, and then the session id it printed. Each run must print valid JSON lines.
2. Run `--check-tool <id>` as in step 4 of the skill.
