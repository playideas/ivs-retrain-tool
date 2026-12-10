# PyInstaller spec: inference worker -> onedir worker/dist/ivs_worker/ivs_worker.exe (design 13, M6)
# Build with scripts/build_worker.ps1 (runs from the repo root with the uv .venv).
#
# - onedir, console app: the Tauri app talks to it over stdin/stdout and hides the window
#   (CREATE_NO_WINDOW), so no window appears.
# - Adapters are loaded by name at run time (ivs_worker/infer/<adapter>.py), so every
#   ivs_worker submodule is listed as a hidden import.
# - ultralytics needs its cfg yaml files.
# - Training-only packages in the shared .venv are excluded so they are not pulled in by
#   optional imports.
from PyInstaller.utils.hooks import collect_data_files, collect_submodules

hiddenimports = collect_submodules("ivs_worker")
datas = collect_data_files("ultralytics")

excludes = [
    "anomalib",
    "lightning",
    "lightning_fabric",
    "pytorch_lightning",
    "FrEIA",
    "tensorboard",
    "IPython",
    "jupyter",
    "notebook",
    "PyInstaller",
]

a = Analysis(
    ["ivs_worker/__main__.py"],
    pathex=["."],
    hiddenimports=hiddenimports,
    datas=datas,
    excludes=excludes,
    noarchive=False,
)
pyz = PYZ(a.pure)
exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="ivs_worker",
    console=True,
    upx=False,
)
coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    upx=False,
    name="ivs_worker",
)
