$local = Join-Path $env:LOCALAPPDATA 'Microsoft\dotnet'
if (Test-Path "$local\sdk\10.*") { $env:PATH = "$local;$env:PATH" }
if ((dotnet --version) -notlike '10.*') { throw 'Install the .NET 10 SDK.' }
