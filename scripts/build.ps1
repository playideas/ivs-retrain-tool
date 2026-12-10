# Usage: build.ps1 -Tool cell|sorting [-Dev]
#   IVS_TOOL selects profiles/<tool>.json and src-tauri/tauri.<tool>.conf.json
param(
  [Parameter(Mandatory = $true)][ValidateSet("cell", "sorting")][string]$Tool,
  [switch]$Dev
)
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$desktop = Join-Path $root "apps\desktop"
$env:IVS_TOOL = $Tool
$env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path
$conf = "src-tauri/tauri.$Tool.conf.json"

Push-Location $desktop
try {
  if (-not (Test-Path node_modules)) { npm ci; if ($LASTEXITCODE -ne 0) { throw "npm ci failed" } }
  if ($Dev) {
    npx tauri dev --config $conf
    exit $LASTEXITCODE
  }
  # No installer: a single exe that runs directly. Models are embedded in the exe (build.rs)
  # and unpacked to %LOCALAPPDATA%\<identifier>\resources on first run.
  if (-not (Test-Path (Join-Path $root "models\$Tool\*\meta.json"))) {
    throw "models\$Tool is empty. Unzip the ivs_models zip at the repo root first (models\README.md)."
  }
  npx tauri build --no-bundle --config $conf
  if ($LASTEXITCODE -ne 0) { throw "tauri build failed ($LASTEXITCODE)" }

  # Release folder: release\IVS_<Tool>_<version>\
  #   IVS_<Tool>_<version>.exe   run this (no installer)
  #   worker\                    PyInstaller worker; copied to %LOCALAPPDATA% on first run
  $version = (Get-Content "src-tauri/tauri.conf.json" -Raw -Encoding UTF8 | ConvertFrom-Json).version
  $label = (Get-Culture).TextInfo.ToTitleCase($Tool)
  $exe = Join-Path $desktop "src-tauri\target\release\ivs-$Tool.exe"
  $outDir = Join-Path $root "release\IVS_${label}_$version"
  New-Item -ItemType Directory -Force $outDir | Out-Null
  Copy-Item $exe (Join-Path $outDir "IVS_${label}_$version.exe") -Force

  $workerDist = Join-Path $root "worker\dist\ivs_worker"
  if (-not (Test-Path (Join-Path $workerDist "ivs_worker.exe"))) {
    & "$PSScriptRoot\build_worker.ps1"
    if ($LASTEXITCODE -ne 0) { throw "worker build failed" }
  }
  robocopy $workerDist (Join-Path $outDir "worker") /MIR /NFL /NDL /NJH /NJS /NP | Out-Null
  if ($LASTEXITCODE -ge 8) { throw "copying worker failed ($LASTEXITCODE)" }
  $global:LASTEXITCODE = 0
  Write-Host "Release: $outDir"
} finally {
  Pop-Location
}
