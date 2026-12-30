$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot
if ($IsWindows -and !$env:RUSTUP_TOOLCHAIN -and (rustup toolchain list) -match '^1\.98\.1-') {
    $env:RUSTUP_TOOLCHAIN = '1.98.1'
}
$workspace = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
foreach ($package in $workspace.packages) {
    foreach ($dep in $package.dependencies | Where-Object path) {
        if ($package.name -ne 'screenask' -or $dep.name -notin 'capture-core','t3-client','agent-tools') {
            throw "Forbidden dependency $($package.name) -> $($dep.name). Compose features in desktop/src/main.rs."
        }
    }
}
foreach ($file in Get-ChildItem ui -Filter '*.js') { node --check $file.FullName }
cargo fmt --all -- --check
cargo clippy --locked --workspace --release --all-targets -- -D warnings
cargo test --locked --workspace --release
cargo build --locked --release
if ($IsWindows) {
    $test = Start-Process -FilePath ./target/release/screenask.exe -ArgumentList '--check-ui' -PassThru -Wait -WindowStyle Hidden
    if ($test.ExitCode) { throw "WebView smoke test failed ($($test.ExitCode))" }
} else {
    ./target/release/screenask --check-ui
}
Write-Host 'Embedded capture, notification, Quick answer and Settings checks passed.'
