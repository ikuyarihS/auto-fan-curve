# Run once in an ADMIN PowerShell. Creates a logon task that runs fan-curve.ps1 elevated and hidden.
# -TaskName  task name (default RazerFanCurve: the name the app controls; keep it unless the app is set to another)
# -Config    a config path for the task (default: fan-curve.json next to fan-curve.ps1, written with safe defaults on first run)
# -NoStart   register only, do not start the task now
# -Remove    unregister the task (the script restores the fan's auto mode when it exits normally)
param([string]$TaskName = 'RazerFanCurve', [string]$Config = '', [switch]$NoStart, [switch]$Remove)
$ErrorActionPreference = 'Stop'
if ($Remove) {
    if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) { Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false; "removed task $TaskName" }
    else { "no task $TaskName" }
    return
}
# a browser-downloaded zip marks every file (Mark-of-the-Web); clear it on the .ps1, .dll and .exe files (this folder and
# its subfolders, lhm\*.dll too) so they load. Filtered by extension: -Include does nothing with -LiteralPath in PS 5.1
Get-ChildItem -LiteralPath $PSScriptRoot -Recurse -File | Where-Object { $_.Extension -in '.ps1', '.dll', '.exe' } | Unblock-File
$script = Join-Path $PSScriptRoot 'fan-curve.ps1'
$argLine = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$script`""
if ($Config) { $argLine += " -Config `"$((Resolve-Path -LiteralPath $Config).Path)`"" }
$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $argLine
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
if (-not $NoStart) { Start-ScheduledTask -TaskName $TaskName }
Get-ScheduledTask -TaskName $TaskName | Select-Object TaskName, State
