# Fails unless every DLL clipdeck.exe imports is part of Windows itself or
# is shipped next to it in the package directory.
# usage: check-windows-deps.ps1 EXE PACKAGE_DIR
param([string]$Exe, [string]$PackageDir)
$ErrorActionPreference = 'Stop'

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -property installationPath
$dumpbin = Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" | Select-Object -First 1
$imports = & $dumpbin.FullName /nologo /dependents $Exe |
  Where-Object { $_ -match '^\s+(\S+\.dll)\s*$' } | ForEach-Object { $Matches[1].ToLower() }

# The C runtime must be linked in, never imported (no VC++ redistributable).
$runtime = $imports | Where-Object { $_ -match '^(vcruntime|msvcp|ucrtbased|concrt|vccorlib)' }
if ($runtime) { Write-Error "clipdeck.exe imports the Visual C++ runtime: $runtime" }

$missing = @()
foreach ($dll in $imports) {
  $system = (Test-Path "$env:SystemRoot\System32\$dll") -or ($dll -like 'api-ms-win-*') -or ($dll -like 'ext-ms-*')
  $shipped = Test-Path (Join-Path $PackageDir $dll)
  if (-not $system -and -not $shipped) { $missing += $dll }
  Write-Host ("{0,-40} {1}" -f $dll, $(if ($shipped) { 'shipped' } elseif ($system) { 'Windows' } else { 'MISSING' }))
}
if ($missing) { Write-Error "DLLs neither in Windows nor in the package: $($missing -join ', ')" }
