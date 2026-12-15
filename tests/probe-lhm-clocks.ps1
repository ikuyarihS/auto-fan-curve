# v1.2.2 read-only probe of the real CPU clock sensors: loads LibreHardwareMonitorLib.dll the way fan-curve.ps1 does
# (Add-Type -Path, a Computer with IsCpuEnabled, Open, the first Cpu hardware), reads the CPU only (no board, no fan
# controller, nothing written to any sensor or control), prints every Clock sensor's name and value, then the result of
# fan-curve.ps1's own Get-CpuClock (lifted from the script's source, never copied) on those real sensors. It never stops,
# starts or restarts the RazerFanCurve task or FanCurveApp; it only opens LHM in its own powershell process and closes it.
# Run from the repo root (as admin, like the fan task, for the clocks LHM reads through PawnIO; without admin it prints
# what LHM gives):
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/probe-lhm-clocks.ps1 [-Dll <LibreHardwareMonitorLib.dll>]
#     [-Samples 3] [-Fixture <out.json>]
# -Dll: default the config's lhmDll, else the installed copy (E:\Program Files (x86)\auto-fan-curve\lhm or the folder
#       of the installed fan-curve.ps1), else lhm\ next to this repo's fan-curve.ps1.
# -Fixture: also write the sensors of the last sample as a fixture (tests/fixtures/lhm-clocks-*.json shape:
#       { cpu, admin, at, sensors: [ { type, name, value } ] }).
# Exit 0 = the CPU read (clock sensors listed, even none); 2 = no dll or no LHM CPU.
param([string]$Dll = '', [int]$Samples = 3, [string]$Fixture = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$script = Join-Path $root 'fan-curve.ps1'
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $Dll) {
    $cands = @()
    foreach ($cfgPath in @('E:\Program Files (x86)\auto-fan-curve\fan-curve.json', (Join-Path $root 'fan-curve.json'))) {
        try { if (Test-Path -LiteralPath $cfgPath) { $c = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json; if ($c.lhmDll) { $cands += [string]$c.lhmDll } } } catch {}
    }
    $cands += @('E:\Program Files (x86)\auto-fan-curve\lhm\LibreHardwareMonitorLib.dll', 'E:\Program Files (x86)\auto-fan-curve\LibreHardwareMonitorLib.dll',
        (Join-Path $root 'LibreHardwareMonitorLib.dll'), (Join-Path $root 'lhm\LibreHardwareMonitorLib.dll'))
    foreach ($p in $cands) { if ($p -and (Test-Path -LiteralPath $p)) { $Dll = $p; break } }
}
if (-not $Dll -or -not (Test-Path -LiteralPath $Dll)) { Write-Output 'probe: LibreHardwareMonitorLib.dll not found (pass -Dll)'; exit 2 }
Write-Output ('probe: {0} (admin: {1})' -f $Dll, $admin)

# fan-curve.ps1's own Get-CpuClock and Test-IsNum, from its source
$perr = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($script, [ref]$null, [ref]$perr)
foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -in @('Get-CpuClock', 'Test-IsNum') }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
$sim = $false; $script:simHdr = $null; $script:simLd = $null; $script:cpuHwAt = $null

Add-Type -Path $Dll
$lhm = New-Object LibreHardwareMonitor.Hardware.Computer
$lhm.IsCpuEnabled = $true
$rc = 0
try {
    $lhm.Open()
    $cpuHw = $lhm.Hardware | Where-Object { $_.HardwareType -eq 'Cpu' } | Select-Object -First 1
    if (-not $cpuHw) { Write-Output 'probe: LHM shows no CPU'; $rc = 2 }
    else {
        Write-Output ('probe: CPU {0}' -f $cpuHw.Name)
        $last = @()
        for ($i = 1; $i -le [math]::Max(1, $Samples); $i++) {
            $cpuHw.Update(); Start-Sleep -Milliseconds 1000; $cpuHw.Update()
            $last = @($cpuHw.Sensors | Where-Object { [string]$_.SensorType -eq 'Clock' } | ForEach-Object {
                [ordered]@{ type = 'Clock'; name = [string]$_.Name; value = $(if ($null -ne $_.Value) { [math]::Round([double]$_.Value, 1) } else { $null }) } })
            Write-Output ('sample {0}: {1} clock sensor(s)' -f $i, $last.Count)
            foreach ($s in $last) { Write-Output ('  {0,-32} {1}' -f $s.name, $(if ($null -ne $s.value) { '{0:0.0} MHz' -f $s.value } else { '(no value)' })) }
            $script:cpuHwAt = $null
            $ck = Get-CpuClock
            Write-Output ('  Get-CpuClock: cpuMHz {0}, cpuMaxMHz {1}' -f $(if ($null -ne $ck.avg) { '{0:0}' -f $ck.avg } else { '(none)' }), $(if ($null -ne $ck.max) { '{0:0}' -f $ck.max } else { '(none)' }))
        }
        if ($Fixture) {
            $o = [ordered]@{ cpu = [string]$cpuHw.Name; admin = $admin; at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss'); sensors = $last }
            [IO.File]::WriteAllText($Fixture, ($o | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding($false)))
            Write-Output ('probe: fixture written: {0}' -f $Fixture)
        }
    }
} finally { try { $lhm.Close() } catch {} }
exit $rc