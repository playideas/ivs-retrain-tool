# Build the inference worker with PyInstaller (onedir) -> worker\dist\ivs_worker\
#   ivs_worker.exe + _internal\ + BUILD_ID (the app copies the folder to
#   %LOCALAPPDATA%\<identifier>\resources\worker on first run and re-copies when BUILD_ID changes)
# The worker is the same for both tools.
# Training (ivs_worker --train) also needs, inside the worker folder:
#   builder\  IVS.DATASET.BUILDER exes + opencv dll   (from .tools\ivs_dataset_builder\, git-ignored)
#   weights\  YOLO base weights yolov8s.pt, yolov8m.pt (from .tools\weights\, git-ignored)
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$worker = Join-Path $root "worker"
$builderSrc = Join-Path $root ".tools\ivs_dataset_builder"
$weightsSrc = Join-Path $root ".tools\weights"
foreach ($f in @("$builderSrc\cd_dataset_build.exe", "$builderSrc\sm_dataset_build.exe", "$weightsSrc\yolov8s.pt", "$weightsSrc\yolov8m.pt")) {
  if (-not (Test-Path $f)) { throw "Missing $f (see docs/GETTING_STARTED.md, section 7)" }
}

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
  # PyInstaller imports every ultralytics submodule; without this Ultralytics pip-installs missing
  # optional packages (e.g. lap for the trackers) into .venv while it is being analyzed.
  $env:YOLO_AUTOINSTALL = "false"
  & (Join-Path $root ".venv\Scripts\python.exe") -m PyInstaller --noconfirm --clean `
    --distpath dist --workpath build build_worker.spec
  if ($LASTEXITCODE -ne 0) { throw "PyInstaller failed ($LASTEXITCODE)" }
  $out = Join-Path $worker "dist\ivs_worker"
  New-Item -ItemType Directory -Force (Join-Path $out "builder"), (Join-Path $out "weights") | Out-Null
  Copy-Item "$builderSrc\*.exe", "$builderSrc\*.dll" (Join-Path $out "builder") -Force
  Copy-Item "$weightsSrc\*.pt" (Join-Path $out "weights") -Force
  $id = (Get-Date -Format "yyyyMMdd_HHmmss")
  Set-Content (Join-Path $out "BUILD_ID") $id -Encoding ascii -NoNewline
  $mb = [math]::Round(((Get-ChildItem $out -Recurse -File | Measure-Object Length -Sum).Sum) / 1MB)
  Write-Host "Worker: $out ($mb MB, BUILD_ID $id)"
} finally {
  Pop-Location
}
