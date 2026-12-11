# PyInstaller spec: inference worker -> onedir worker/dist/ivs_worker/ivs_worker.exe (design 13, M6)
# Build with scripts/build_worker.ps1 (runs from the repo root with the uv .venv).
#
# - onedir, console app: the Tauri app talks to it over stdin/stdout and hides the window
#   (CREATE_NO_WINDOW), so no window appears.
# - Adapters are loaded by name at run time (ivs_worker/infer/<adapter>.py), so every
#   ivs_worker submodule is listed as a hidden import.
# - ultralytics needs its cfg yaml files. Training mode (ivs_worker --train) also needs the
#   modules ultralytics imports by name at run time (utils/callbacks/*, trainers), so every
#   ultralytics submodule is listed too. Optional integrations import their package inside
#   try blocks, so missing packages (clearml, comet, ...) are fine.
# - Training-only packages in the shared .venv are excluded so they are not pulled in by
#   optional imports.
from PyInstaller.utils.hooks import collect_data_files, collect_submodules

hiddenimports = collect_submodules("ivs_worker") + collect_submodules("ultralytics")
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
    # UTF-8 mode, like PYTHONUTF8=1 in development: a frozen exe ignores the PYTHON* environment
    # variables, so without this stderr is written in the ANSI code page (cp949) and the app's
    # UTF-8 log reader stops at the first Korean line.
    [("X utf8", None, "OPTION")],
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
