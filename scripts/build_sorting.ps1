# Build the sorting tool installer (IVS_Sorting_Setup_x.y.z.exe)
& "$PSScriptRoot\build.ps1" -Tool sorting
exit $LASTEXITCODE
