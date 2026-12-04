# Zips the release executable as dist/repo-atlas-v<version>-windows-<arch>.zip
param(
  [Parameter(Mandatory = $true)][string]$Target,
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$Arch
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target/$Target/release/repo-atlas.exe"
if (-not (Test-Path $exe)) { throw "missing $exe" }
$stage = Join-Path $root 'dist/stage'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $exe $stage
Copy-Item (Join-Path $root 'LICENSE') $stage -ErrorAction SilentlyContinue
$zip = Join-Path $root "dist/repo-atlas-v$Version-windows-$Arch.zip"
Remove-Item -Force $zip -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Get-ChildItem (Join-Path $root 'dist')
