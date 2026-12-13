$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot
. ./sdk.ps1
if (Get-Process -Name ScreenAsk -ErrorAction SilentlyContinue) { throw 'Quit ScreenAsk from the tray before updating.' }
./check.ps1
$folder = Join-Path $env:LOCALAPPDATA 'Programs\ScreenAsk'
dotnet publish app -c Release --no-restore --no-self-contained -o $folder
$exe = Join-Path $folder 'ScreenAsk.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'ScreenAsk.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = $exe
$link.IconLocation = "$exe,0"
$link.WorkingDirectory = $folder
$link.Description = 'Ask T3 about part of your screen'
$link.Save()
Start-Process -FilePath $exe -WindowStyle Hidden
