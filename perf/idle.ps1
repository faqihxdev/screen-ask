param([ValidateRange(3,61)][int]$Samples = 7)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $env:LOCALAPPDATA 'Programs\ScreenAsk\ScreenAsk.exe'
$tray = Get-Process -Name ScreenAsk | Where-Object Path -eq $exe
if (@($tray).Count -ne 1) { throw 'Start the installed release and close all its windows.' }
foreach ($i in 1..$Samples) {
    if (Get-CimInstance Win32_Process -Filter "ParentProcessId = $($tray.Id) AND Name = 'msedgewebview2.exe'") {
        throw 'ScreenAsk has an open WebView. Repeat while idle.'
    }
    $tray.Refresh()
    [pscustomobject]@{sample=$i; workingSetMiB=$tray.WorkingSet64/1MB; privateMiB=$tray.PrivateMemorySize64/1MB; cpuSeconds=$tray.CPU}
    if ($i -lt $Samples) { Start-Sleep -Seconds 1 }
}
