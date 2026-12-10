# Build the sorting tool release folder (release\IVS_Sorting_x.y.z\: exe + worker\, no installer)
& "$PSScriptRoot\build.ps1" -Tool sorting
exit $LASTEXITCODE
