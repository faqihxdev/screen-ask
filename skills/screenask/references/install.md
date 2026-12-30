# Install or update ScreenAsk

1. Run the find script for your system.
2. Read `tag_name` from `https://api.github.com/repos/faqihxdev/screen-ask/releases/latest`. It needs no sign-in. A 404 means there is no release yet.
3. If ScreenAsk is missing, install it. If it is older than the release, ask the user before updating, and ask them to quit it from the tray or menu bar first. If it is current, go back to the skill. If there is no release, keep the installed copy and skip step 4 of the skill, because the copy may be too old for `--check-tool`.

Before you install, tell the user that the system may warn once about an app from an unknown publisher. They decide whether to continue.

## Windows

Find the executable and its version:

```powershell
$links = Get-ChildItem ([Environment]::GetFolderPath('Programs')), ([Environment]::GetFolderPath('CommonPrograms')) -Recurse -Filter 'ScreenAsk*.lnk' -ErrorAction SilentlyContinue
$shell = New-Object -ComObject WScript.Shell
$exe = @(
    $links | ForEach-Object { $shell.CreateShortcut($_.FullName).TargetPath }
    "$env:LOCALAPPDATA\ScreenAsk\screenask.exe"
    "$env:LOCALAPPDATA\Programs\ScreenAsk\ScreenAsk.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if ($exe) { $exe; (Get-Item $exe).VersionInfo.ProductVersion } else { 'not installed' }
```

Download the installer:

```powershell
$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
$dir = Join-Path $env:TEMP "screenask-$([guid]::NewGuid())"
New-Item -ItemType Directory $dir | Out-Null
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64|aarch64' } else { 'x64|x86_64|amd64' }
$release = Invoke-RestMethod 'https://api.github.com/repos/faqihxdev/screen-ask/releases/latest'
$asset = $release.assets | Where-Object name -like '*.exe' | Sort-Object { $_.name -notmatch $arch } | Select-Object -First 1
$setup = Join-Path $dir $asset.name
Invoke-WebRequest $asset.browser_download_url -OutFile $setup -UseBasicParsing
if ("sha256:$((Get-FileHash $setup).Hash)" -ne $asset.digest) { throw 'The download does not match the release.' }
$setup
```

Check that the name fits this processor, then run it:

```powershell
(Start-Process $setup -ArgumentList '/S' -Wait -PassThru).ExitCode
```

`/S` installs without a window. If it fails, run the installer without it and let the user click through. Run the find script again, then remove `$dir`.

## macOS

Find the app and its version:

```sh
for app in /Applications/ScreenAsk.app "$HOME/Applications/ScreenAsk.app"; do
  [ -d "$app" ] || continue
  ls "$app"/Contents/MacOS/*
  defaults read "$app/Contents/Info" CFBundleShortVersionString
done
```

The first line printed is the executable. No output means it is not installed. If it is in `~/Applications`, update it there instead of adding a second copy.

Download the installer:

```sh
app=/Applications/ScreenAsk.app   # Or the copy the find script found.
dir=$(mktemp -d)
(
  set -e
  case $(uname -m) in arm64) arch='arm64|aarch64|universal' ;; *) arch='x64|x86_64|universal' ;; esac
  curl -fsSL https://api.github.com/repos/faqihxdev/screen-ask/releases/latest |
    jq -r --arg arch "$arch" '[.assets[] | select(.name | endswith(".dmg"))]
      | sort_by(.name | test($arch) | not) | .[0] | [.browser_download_url, .digest] | @tsv' > "$dir/asset"
  read -r url digest < "$dir/asset"
  echo "$url"
  curl -fsSL "$url" -o "$dir/ScreenAsk.dmg"
  echo "${digest#sha256:}  $dir/ScreenAsk.dmg" | shasum -a 256 -c -
)
```

Check that the name fits this processor, then install it. An older copy moves into `$dir`:

```sh
(
  set -e
  hdiutil attach -nobrowse -readonly -mountpoint "$dir/mount" "$dir/ScreenAsk.dmg"
  [ ! -d "$app" ] || mv "$app" "$dir/old.app"
  ditto "$dir/mount/ScreenAsk.app" "$app"
  hdiutil detach "$dir/mount"
  open -g "$app"
)
```

If `jq` is missing, download the `.dmg` with `gh release download -R faqihxdev/screen-ask -p '*.dmg' -D "$dir"`. If macOS blocks the app, the user can allow it under System Settings > Privacy & Security > **Open Anyway**. Run the find script again, then remove `$dir`.
