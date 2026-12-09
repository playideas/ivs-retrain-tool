# Build the cell tool installer (IVS_Cell_Setup_x.y.z.exe)
& "$PSScriptRoot\build.ps1" -Tool cell
exit $LASTEXITCODE
