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
  npx tauri build --config $conf
  if ($LASTEXITCODE -ne 0) { throw "tauri build failed ($LASTEXITCODE)" }

  # Copy installer as IVS_<Tool>_Setup_<version>.exe
  $version = (Get-Content "src-tauri/tauri.conf.json" -Raw -Encoding UTF8 | ConvertFrom-Json).version
  $label = (Get-Culture).TextInfo.ToTitleCase($Tool)
  $nsisDir = Join-Path $desktop "src-tauri\target\release\bundle\nsis"
  $setup = Get-ChildItem $nsisDir -Filter "*.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
  $outDir = Join-Path $root "release"
  New-Item -ItemType Directory -Force $outDir | Out-Null
  $out = Join-Path $outDir "IVS_${label}_Setup_$version.exe"
  Copy-Item $setup.FullName $out -Force
  Write-Host "Installer: $out"
} finally {
  Pop-Location
}
