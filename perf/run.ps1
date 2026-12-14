param(
    [string]$Main = "$PSScriptRoot/../target/release/screenask.exe",
    [string]$Candidate,
    [ValidateRange(1,101)][int]$Runs = 7,
    [int]$Monitor = 0,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
$paths = @((Resolve-Path -LiteralPath $Main).Path)
if ($Candidate) { $paths += (Resolve-Path -LiteralPath $Candidate).Path }
function Get-Median([double[]]$Values) {
    $sorted = @($Values | Sort-Object)
    ($sorted[[int][Math]::Floor(($sorted.Count-1)/2)] + $sorted[[int][Math]::Floor($sorted.Count/2)]) / 2
}
function Measure-Sample([string]$Path) {
    $report = [IO.Path]::ChangeExtension($Path,'perf.json')
    $start = [DateTime]::UtcNow
    $process = Start-Process -FilePath $Path -ArgumentList '--check-ui',"$Monitor",'--perf' -PassThru -WindowStyle Hidden -Wait
    if ($process.ExitCode -ne 0) { throw "Benchmark failed with exit $($process.ExitCode)" }
    if (!(Test-Path -LiteralPath $report) -or (Get-Item -LiteralPath $report).LastWriteTimeUtc -lt $start) {
        throw 'Build with --features perf before running this script.'
    }
    Get-Content -Raw -LiteralPath $report | ConvertFrom-Json
}
$rows = @()
foreach ($path in $paths) { $null = Measure-Sample $path }
foreach ($i in 1..$Runs) {
    $order = if ($paths.Count -eq 1) { 0 } elseif ($i%2) { 0,1 } else { 1,0 }
    foreach ($index in $order) {
        $row = Measure-Sample $paths[$index]
        $row | Add-Member version @('main','candidate')[$index]
        $rows += $row
    }
}
$summary = foreach ($name in $rows[0].PSObject.Properties.Name) {
    if ($name -eq 'version') { continue }
    $result = [ordered]@{metric=$name}
    foreach ($v in @('main','candidate')[0..($paths.Count-1)]) {
        $values = @($rows | Where-Object version -eq $v | ForEach-Object { $_.$name })
        $median = Get-Median $values
        $mad = Get-Median @($values | ForEach-Object { [Math]::Abs($_-$median) })
        $result[$v] = [Math]::Round($median,5)
        $result[$v+'MAD'] = [Math]::Round($mad,5)
    }
    if ($Candidate -and $result.main) {
        $result.changePct = [Math]::Round(100*($result.candidate/$result.main-1),2)
    }
    [pscustomobject]$result
}
if ($Out) {
    [ordered]@{runs=$Runs; monitor=$Monitor; summary=$summary; samples=$rows} |
        ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $Out
}
$summary | Format-Table -AutoSize
