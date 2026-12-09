# Creates the "Fan Curve" shortcut in the user's Start Menu (and with -Desktop on the desktop) pointing at publish\FanCurveApp.exe.
# No admin, nothing installed: only the .lnk files. -Remove deletes them. -Dir <folder> writes the shortcut there instead (for tests).
param([switch]$Desktop, [switch]$Remove, [string]$Dir)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'publish\FanCurveApp.exe'
$targets = @()
if ($Dir) { $targets += $Dir } else { $targets += [Environment]::GetFolderPath('Programs') }
if ($Desktop) { $targets += [Environment]::GetFolderPath('Desktop') }
if (-not $Remove -and -not (Test-Path $exe)) {
    throw "not built yet: $exe (build: dotnet publish `"$PSScriptRoot\FanCurveApp.csproj`" -c Release -o `"$PSScriptRoot\publish`")"
}
$shell = New-Object -ComObject WScript.Shell
foreach ($d in $targets) {
    $lnk = Join-Path $d 'Fan Curve.lnk'
    if ($Remove) { Remove-Item -LiteralPath $lnk -ErrorAction SilentlyContinue; "removed $lnk"; continue }
    if (-not (Test-Path $d)) { New-Item -ItemType Directory -Path $d | Out-Null }
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = $exe
    $s.WorkingDirectory = Split-Path $exe
    $s.Description = 'Fan curve on/off, sliders and live temps'
    $s.Save()
    "created $lnk"
}
