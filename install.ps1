$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot
./check.ps1
$folder = Join-Path $env:LOCALAPPDATA 'Programs\ScreenAsk'
$exe = Join-Path $folder 'ScreenAsk.exe'
$running = Get-Process -Name ScreenAsk -ErrorAction SilentlyContinue | Where-Object Path -eq $exe
if ($running) { throw 'Quit ScreenAsk from the tray before updating.' }
New-Item -ItemType Directory -Path $folder -Force | Out-Null
Copy-Item -LiteralPath ./target/release/screenask.exe -Destination $exe
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'ScreenAsk.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = $exe
$link.IconLocation = "$exe,0"
$link.WorkingDirectory = $folder
$link.Description = 'Ask T3 about part of your screen'
$link.Save()
Start-Process -FilePath "$env:windir\explorer.exe" -ArgumentList ('"{0}"' -f $shortcut) -WindowStyle Hidden
