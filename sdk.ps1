$local = Join-Path $env:LOCALAPPDATA 'Microsoft\dotnet'
if (Test-Path "$local\sdk\10.*") { $env:PATH = "$local;$env:PATH" }
dotnet --version
if ($LASTEXITCODE -ne 0) { throw 'Install the .NET 10 SDK.' }
