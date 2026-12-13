$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot
. ./sdk.ps1
$allowed = @{
  shared = @()
  capture = @('shared')
  t3 = @('shared')
  app = @('shared','t3','capture')
  tests = @('shared','t3','capture','app')
}
$files = Get-ChildItem -Recurse -File -Include *.csproj,*.cs | Where-Object FullName -NotMatch '[\\/](obj|bin)[\\/]'
$projects = @($files | Where-Object Extension -eq '.csproj')
if ($projects.Count -ne $allowed.Count) { throw 'Declare each project in check.ps1.' }
foreach ($file in $files) {
  $path = [IO.Path]::GetRelativePath($PSScriptRoot,$file.FullName)
  $layer = $path.Split([IO.Path]::DirectorySeparatorChar)[0]
  if (!$allowed.ContainsKey($layer)) { throw "Unknown layer in $path" }
  if ($file.Extension -ne '.csproj') { continue }
  [xml]$xml = Get-Content -LiteralPath $file -Raw
  foreach ($ref in $xml.SelectNodes('//ProjectReference')) {
    $target = (Resolve-Path -LiteralPath (Join-Path $file.Directory $ref.Include)).Path
    if ($target -notin $projects.FullName -or (Split-Path (Split-Path $target) -Leaf) -notin $allowed[$layer]) {
      throw "Forbidden dependency $path -> $($ref.Include). Compose features in app."
    }
  }
}
dotnet build tests -c Release --nologo
dotnet run --project tests -c Release --no-build
