# Build the cell tool release folder (release\IVS_Cell_x.y.z\: exe + worker\, no installer)
& "$PSScriptRoot\build.ps1" -Tool cell
exit $LASTEXITCODE
