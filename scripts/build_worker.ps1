# Build the inference worker with PyInstaller (onedir) -> worker\dist\ivs_worker\
#   ivs_worker.exe + _internal\ + BUILD_ID (the app copies the folder to
#   %LOCALAPPDATA%\<identifier>\resources\worker on first run and re-copies when BUILD_ID changes)
# The worker is the same for both tools.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$worker = Join-Path $root "worker"

Push-Location $root
try {
  # cu128 torch + PyInstaller (puts the CUDA build back even if the dev env was synced with --group cpu)
  uv sync --group build
  if ($LASTEXITCODE -ne 0) { throw "uv sync failed" }
} finally {
  Pop-Location
}

Push-Location $worker
try {
  & (Join-Path $root ".venv\Scripts\python.exe") -m PyInstaller --noconfirm --clean `
    --distpath dist --workpath build build_worker.spec
  if ($LASTEXITCODE -ne 0) { throw "PyInstaller failed ($LASTEXITCODE)" }
  $out = Join-Path $worker "dist\ivs_worker"
  $id = (Get-Date -Format "yyyyMMdd_HHmmss")
  Set-Content (Join-Path $out "BUILD_ID") $id -Encoding ascii -NoNewline
  $mb = [math]::Round(((Get-ChildItem $out -Recurse -File | Measure-Object Length -Sum).Sum) / 1MB)
  Write-Host "Worker: $out ($mb MB, BUILD_ID $id)"
} finally {
  Pop-Location
}
