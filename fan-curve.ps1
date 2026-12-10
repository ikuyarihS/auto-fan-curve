# Auto fan curve for Windows PCs and laptops: fan rpm from max(CPU, GPU) temp.
# The fan is written through one backend interface (Set-FanRpm, Test-FanState, Restore-FanOnExit), picked by config
# "backend": auto (default: razer, then lhm, then none), razer (razer-ctl razer-cli), lhm (LibreHardwareMonitor fan
# controls on desktop boards it can write) or none (monitor-only: temps and the curve are logged, the fan is never written).
# No config yet: built-in defaults (no machine paths, no device id, no location) are written to fan-curve.json next to this script.
# CPU temp/load (and GPU temp) come from the ThrottleStop log file (cpuSource "throttlestop", the default when
# throttleStopIni is set;
# LogFileDirectory is read from throttleStopIni, rows older than throttleStopStaleSec are stale, default 120 s since
# ThrottleStop flushes its log in batches about once per 60 s); then HWiNFO shared memory,
# only when hwinfoEnabled is true (HWiNFO is then started by this script when it runs elevated); then
# LibreHardwareMonitor; GPU temp only is the last resort. With hwinfoEnabled false HWiNFO64 is never started.
# Usage: fan-curve.ps1 [-Once] [-DryRun]   (-Once/-DryRun never start, adopt or restart HWiNFO)
#   -Config <path>   run on a config copy: the log and the ambient cache (ambient.json) go next to that copy
#   -AmbientOnce     fetch the outdoor temp once (Open-Meteo), write the cache, log the outdoor temp and exit (0 ok, 1 failed)
#   -SimTemps "60,66,74"  test mode: simulated max(cpu,gpu) temp per poll, always dry-run, simulated clock (+SimStepSec
#                    per poll, default intervalSec), no sleep, no sensors, no razer-cli, no network, no single-instance lock
#   -SimAmbientC 32  test mode: simulated outdoor temp (else the cached ambient.json next to the config is used, if any)
#   -Generate        a starting curve from the fan backend's rpm range and the temp targets; with -DryRun printed only
#   -Calibrate       steps the fan through its range and logs the steady temp per level; aborts past calibrateMaxC
#                    or after calibrateNullMax (default 3) temp reads in a row with no temp (sensor loss)
#   -RestoreAuto     puts the fan back in the backend's auto mode (the app runs it hidden after Turn off) and exits
#   -Help            lists every switch and exits 0 (reads and writes nothing)
param([switch]$Once, [switch]$DryRun, [string]$Config = '', [switch]$AmbientOnce, [string]$SimTemps = '', [int]$SimStepSec = 0, [string]$SimAmbientC = '', [switch]$Generate, [switch]$Calibrate, [switch]$RestoreAuto, [switch]$Help)

$ErrorActionPreference = 'Stop'
if ($Help) {
    Write-Output @'
fan-curve.ps1 - auto fan curve for Windows PCs and laptops (backends: razer, lhm, none = monitor-only)
Usage: powershell -NoProfile -ExecutionPolicy Bypass -File fan-curve.ps1 [switches]
  (no switch)            run the loop (the scheduled task runs this): fan rpm from max(CPU, GPU) temp
  -Once                  one poll, then exit (the fan is left as set)
  -DryRun                never write the fan; log what would be set
  -Config <path>         use this fan-curve.json; the log and ambient.json go next to it
  -AmbientOnce           fetch the outdoor temp once (Open-Meteo), write ambient.json, exit 0 ok / 1 failed
  -SimTemps "60,66,74"   test mode: simulated temps per poll ("cpu:gpu" pairs too, e.g. "80:72"), always dry-run
  -SimStepSec <s>        test mode: simulated seconds per poll (default intervalSec)
  -SimAmbientC <C>       test mode: simulated outdoor temp
  -Generate [-DryRun]    build a curve from the backend's rpm range and cpuTargetC/gpuTargetC; -DryRun prints it, writes nothing
  -Calibrate             step the fan from max to min rpm, hold each level (calibrateHoldSec), log the steady temp;
                         aborts and restores auto when a temp reaches calibrateMaxC (default 90) or after
                         calibrateNullMax (default 3) reads in a row with no temp (sensor loss); exit 3 on abort,
                         exit 4 when another instance (the fan task) runs
  -RestoreAuto           put the fan back in the backend's auto mode (onExit, as on a normal exit) and exit:
                         0 done, 1 restore failed, 4 another fan-curve.ps1 holds the fan (the task, or a calibrate run)
  -SimTemps "70,-"       a "-" token is a poll with no temp (sensor loss)
  -Help                  this list
Config keys: app/README.md, section "Driving it from Claude Code / scripts".
'@
    exit 0
}
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
# a -Config path that does not exist yet is allowed (first run, -Generate -DryRun): the full path, nothing created
$cfgPath = if ($Config) { [System.IO.Path]::GetFullPath($Config) } else { Join-Path $here 'fan-curve.json' }
$cfgDir = Split-Path -Parent $cfgPath
# built-in defaults (generic: no machine paths, no device id, no location); a key missing from the config takes its default
$cfgDefaults = [ordered]@{
    backend = 'auto'; onExit = 'auto'; intervalSec = 3; avgSamples = 4; hysteresisC = 3
    minRpm = 2600; maxRpm = 5000; fallbackRpm = 4000; verifyEveryLoops = 5
    curve = @(@(50, 2600), @(60, 3000), @(68, 3500), @(74, 4000), @(80, 4600), @(86, 5000))
}
$cfgNote = $null
if (Test-Path -LiteralPath $cfgPath) {
    $cfg = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
} else {
    # first run: no config yet; the fan backend is detected; with no location set nothing is fetched and the room-temp
    # floor (on by default) uses roomTempC alone
    $cfg = [pscustomobject]$cfgDefaults
    if ($SimTemps -eq '' -and -not $DryRun) {
        try { ($cfgDefaults | ConvertTo-Json -Depth 4) | Set-Content -LiteralPath $cfgPath -Encoding utf8; $cfgNote = "config: none found, wrote defaults to $cfgPath" }
        catch { $cfgNote = "config: none found, defaults in memory (write failed: $($_.Exception.Message))" }
    } else { $cfgNote = 'config: none found, defaults in memory' }
}
foreach ($k in $cfgDefaults.Keys) { if ($null -eq $cfg.$k) { $cfg | Add-Member -NotePropertyName $k -NotePropertyValue $cfgDefaults[$k] -Force } }
$logPath = Join-Path $cfgDir 'fan-curve.log'
$invC = [System.Globalization.CultureInfo]::InvariantCulture
$sim = ($SimTemps -ne '')
if ($sim) { $DryRun = [switch]$true }
$script:simNow = Get-Date
function Get-Now { if ($sim) { return $script:simNow } else { return (Get-Date) } }

# rpm the fan backend accepts, steps of 100: razer-cli set_fan_rpm takes 2000..5000; lhm 500..10000 (sent as percent);
# the limits are the chosen backend's ($script:fanMin, $script:fanMax), so no value ever goes below a backend's min
$script:fanMin = 2000; $script:fanMax = 5000
function Get-ValidRpm($r) {
    $x = [int]([math]::Round(([double]$r) / 100.0, [MidpointRounding]::AwayFromZero) * 100)
    return [int][math]::Max($script:fanMin, [math]::Min($script:fanMax, $x))
}

# -Generate: a starting curve from the backend's rpm range (config backend: lhm 500..10000, else 2000..5000, inside
# minRpm..maxRpm) and the temp targets (cpuTargetC 75, gpuTargetC 70): minRpm at the lower target - 30 C, maxRpm at
# the lower target + 10 C. No sensor and no fan is touched. -DryRun prints it only; else only the "curve" key is
# written (the old file kept as fan-curve.json.bak).
if ($Generate) {
    $bk = if ($cfg.backend) { ([string]$cfg.backend).Trim().ToLower() } else { 'auto' }
    $rng = if ($bk -eq 'lhm') { @(500, 10000) } else { @(2000, 5000) }
    $script:fanMin = $rng[0]; $script:fanMax = $rng[1]
    $hi = Get-ValidRpm $(if ($null -ne $cfg.maxRpm) { $cfg.maxRpm } else { $rng[1] })
    $lo = [int][math]::Min($hi, (Get-ValidRpm $(if ($null -ne $cfg.minRpm) { $cfg.minRpm } else { $rng[0] })))
    $tc = if ($null -ne $cfg.cpuTargetC) { [double]$cfg.cpuTargetC } else { 75.0 }
    $tg = if ($null -ne $cfg.gpuTargetC) { [double]$cfg.gpuTargetC } else { 70.0 }
    $t = [int][math]::Round([math]::Min($tc, $tg))
    $temps = @(($t - 30), ($t - 20), ($t - 12), ($t - 5), $t, ($t + 10))
    $frac = @(0.0, 0.15, 0.35, 0.55, 0.75, 1.0)
    $pts = @(); $prev = 0
    for ($i = 0; $i -lt 6; $i++) {
        $r = [int]([math]::Round(($lo + ($hi - $lo) * $frac[$i]) / 100.0, [MidpointRounding]::AwayFromZero) * 100)
        $r = [int][math]::Max($prev, [math]::Max($lo, [math]::Min($hi, $r))); $prev = $r
        $pts += , @([int]$temps[$i], $r)
    }
    $o = [ordered]@{ backend = $bk; range = "$($rng[0])-$($rng[1])"; minRpm = $lo; maxRpm = $hi; cpuTargetC = $tc; gpuTargetC = $tg; curve = $pts }
    Write-Output ('generate: ' + ($o | ConvertTo-Json -Depth 4 -Compress))
    if ($DryRun -or $SimTemps -ne '') { Write-Output 'generate: dry-run, nothing written'; exit 0 }
    $raw = if (Test-Path -LiteralPath $cfgPath) { Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json } else { [pscustomobject]$cfgDefaults }
    if (Test-Path -LiteralPath $cfgPath) { Copy-Item -LiteralPath $cfgPath -Destination "$cfgPath.bak" -Force }
    $raw | Add-Member -NotePropertyName curve -NotePropertyValue $pts -Force
    ($raw | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $cfgPath -Encoding utf8
    Write-Output "generate: curve written to $cfgPath (the old file kept as fan-curve.json.bak)"
    exit 0
}

function Write-Log([string]$msg) {
    $line = '{0} {1}' -f ((Get-Now).ToString('yyyy-MM-dd HH:mm:ss')), $msg
    Write-Output $line
    try {
        if ((Test-Path $logPath) -and (Get-Item $logPath).Length -gt 1MB) {
            Move-Item $logPath "$logPath.1" -Force
        }
        Add-Content -Path $logPath -Value $line -Encoding utf8
    } catch {}
}

# Single instance (skip for -Once so a test can run beside the service).
$mutex = $null
if (-not $Once -and -not $sim -and -not $AmbientOnce) {
    $created = $false
    # env FANCURVE_TEST_MUTEX=<name>: tests use their own lock, never the live task's
    $mutexName = if ($env:FANCURVE_TEST_MUTEX) { 'Global\FanCurveTest-' + $env:FANCURVE_TEST_MUTEX } else { 'Global\RazerFanCurve' }
    $mutex = New-Object System.Threading.Mutex($true, $mutexName, [ref]$created)
    # the loop (a second task start) exits 0; a one-shot -Calibrate or -RestoreAuto did not do its job: exit 4
    if (-not $created) { Write-Log 'another instance runs; exit'; $mutex = $null; if ($Calibrate -or $RestoreAuto) { exit 4 }; exit 0 }
}

# ---- razer-cli (razer backend) ----
# razer-cli: config razerCli, else razer-cli.exe next to this script (or in razer-ctl\), else on PATH
$script:razerCliPath = $null
function Resolve-RazerCli {
    foreach ($p in @([string]$cfg.razerCli, (Join-Path $here 'razer-cli.exe'), (Join-Path $here 'razer-ctl\razer-cli.exe'))) {
        if ($p -and (Test-Path -LiteralPath $p)) { return $p }
    }
    $g = Get-Command 'razer-cli.exe' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($g) { return $g.Source }
    return $null
}
function Invoke-Razer([string[]]$cliArgs) {
    $ErrorActionPreference = 'Continue'
    # a configured USB pid picks that device (manual -p); without one razer-cli detects the device itself (auto)
    $sel = if ($cfg.pid) { @('manual', '-p', [string]$cfg.pid) } else { @('auto') }
    $out = & $script:razerCliPath @sel @cliArgs 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) { throw "razer-cli $($cliArgs -join ' ') exit $LASTEXITCODE" }
    return $out
}
function Get-RespArgs([string]$out) {
    $m = [regex]::Match($out, 'Response Packet \{ status: (\d+).*?args: \[([0-9, ]+)\]')
    if (-not $m.Success) { throw 'no response packet' }
    if ([int]$m.Groups[1].Value -ne 2) { throw "status $($m.Groups[1].Value)" }
    return @($m.Groups[2].Value -split ',\s*' | ForEach-Object { [int]$_ })
}
function Get-FanState {
    # returns @{ manual = bool; rpm = @(z1, z2) }
    $rpm = @(); $manual = $true
    foreach ($z in 1, 2) {
        $a = Get-RespArgs (Invoke-Razer @('cmd', '0x0d82', '0', "$z", '0', '0'))
        if ($a[3] -ne 1) { $manual = $false }
        $r = Get-RespArgs (Invoke-Razer @('cmd', '0x0d81', '0', "$z", '0'))
        $rpm += $r[2] * 100
    }
    return @{ manual = $manual; rpm = $rpm }
}
# ---- fan backends: one interface (Set-FanRpm, Test-FanState, Restore-FanOnExit), picked by config "backend" ----
#   auto (default): razer when razer-cli is found and answers (or a pid is configured), else lhm when LibreHardwareMonitor
#   finds a writable fan control, else none. Each backend clamps to its own limits (Get-ValidRpm).
#   razer: razer-ctl razer-cli (Razer laptops), 2000..5000 rpm in steps of 100, auto mode = razer-cli fan auto
#   lhm:   LibreHardwareMonitor Super I/O fan controls (desktop boards it can write; needs admin), rpm sent as percent of
#          maxRpm, never below lhmMinPct (default 30), auto mode = the board default (SetDefault)
#   none:  monitor-only (backend "none", or no writable fan found): nothing is written, never a crash; auto re-detects
$backendPref = if ($cfg.backend) { ([string]$cfg.backend).Trim().ToLower() } else { 'auto' }
if ($backendPref -notin @('auto', 'razer', 'lhm', 'none')) { Write-Log "config: backend '$backendPref' unknown (auto, razer, lhm or none), using auto"; $backendPref = 'auto' }
$script:fan = @{ name = 'none'; hasAuto = $false; why = 'not detected' }
$script:lhmControls = @()
$lhmMinPct = 30
if ($null -ne $cfg.lhmMinPct) { try { $lhmMinPct = [int][math]::Max(0, [math]::Min(100, [int]$cfg.lhmMinPct)) } catch {} }
function Set-FanBackend([string]$name, [string]$why) {
    $script:fan = @{ name = $name; hasAuto = ($name -in @('razer', 'lhm')); why = $why }
    if ($name -eq 'lhm') { $script:fanMin = 500; $script:fanMax = 10000 } else { $script:fanMin = 2000; $script:fanMax = 5000 }
}
function Get-LhmPct([int]$rpm) {
    $p = [math]::Round(100.0 * $rpm / [math]::Max(1, $maxRpm))
    return [double][math]::Max($lhmMinPct, [math]::Min(100, $p))
}
function Find-RazerBackend {
    if ($backendPref -notin @('auto', 'razer')) { return $false }
    $script:razerCliPath = Resolve-RazerCli
    if (-not $script:razerCliPath) { return $false }
    try { Get-FanState | Out-Null; Set-FanBackend 'razer' "razer-cli answered ($script:razerCliPath)"; return $true }
    catch {
        # a configured Razer setup keeps its backend through a failed first read (the loop's fallback handles errors)
        if ($backendPref -eq 'razer' -or $cfg.pid) { Set-FanBackend 'razer' "razer-cli configured, first read failed: $($_.Exception.Message)"; return $true }
        Write-Log "fan: razer-cli found but did not answer: $($_.Exception.Message)"
        return $false
    }
}
function Find-LhmBackend {
    if ($backendPref -notin @('auto', 'lhm') -or -not $lhm) { return $false }
    $ctl = @()
    foreach ($h in @($lhm.Hardware)) {
        foreach ($x in (@($h) + @($h.SubHardware))) {
            if (-not $x) { continue }
            try { $x.Update() } catch {}
            foreach ($s in @($x.Sensors)) { if ([string]$s.SensorType -eq 'Control' -and $s.Control -and (Test-LhmFanControl $s $x)) { $ctl += $s } }
        }
    }
    if ($ctl.Count -eq 0) { return $false }
    $script:lhmControls = $ctl
    Set-FanBackend 'lhm' ("LibreHardwareMonitor, {0} fan control(s): {1}" -f $ctl.Count, (($ctl | ForEach-Object { [string]$_.Name }) -join ', '))
    return $true
}
# which LHM fan controls the lhm backend may write: board fan headers only (Motherboard, SuperIO, EmbeddedController);
# never a pump or cooler (AIO / liquid pump headers, cooler devices) and never a GPU fan (the GPU driver keeps it);
# config lhmControls ["CPU Fan", ...] limits it to those control names
$lhmPumpRx = '(?i)pump|aio|liquid|coolant|cooler|water'
function Test-LhmFanControl($sensor, $hw) {
    $name = [string]$sensor.Name
    if ($name -match $lhmPumpRx -or [string]$hw.Name -match $lhmPumpRx) { return $false }
    if ([string]$hw.HardwareType -notin @('Motherboard', 'SuperIO', 'EmbeddedController')) { return $false }
    $allow = @($cfg.lhmControls | Where-Object { $_ } | ForEach-Object { [string]$_ })
    if ($allow.Count -gt 0 -and $name -notin $allow) { return $false }
    return $true
}
# measured fan rpm from LibreHardwareMonitor fan sensors (pumps left out), $null when none reads; only reads, never writes
function Read-FanRpm {
    if (-not $lhm) { return $null }
    $best = $null
    foreach ($h in @($lhm.Hardware)) {
        if ([string]$h.HardwareType -notin @('Motherboard', 'EmbeddedController')) { continue }
        foreach ($x in (@($h) + @($h.SubHardware))) {
            if (-not $x) { continue }
            try { $x.Update() } catch {}
            foreach ($s in @($x.Sensors)) {
                try {
                    if ([string]$s.SensorType -ne 'Fan' -or [string]$s.Name -match $lhmPumpRx -or $null -eq $s.Value) { continue }
                    $v = [double]$s.Value
                    if ($v -gt 0 -and ($null -eq $best -or $v -gt $best)) { $best = $v }
                } catch {}
            }
        }
    }
    if ($null -eq $best) { return $null }
    return [int][math]::Round($best)
}
function Select-FanBackend([switch]$SkipRazer) {
    if ($backendPref -eq 'none') { Set-FanBackend 'none' 'backend none: monitor-only'; return }
    if (-not $SkipRazer -and (Find-RazerBackend)) { return }
    if (Find-LhmBackend) { return }
    Set-FanBackend 'none' 'no writable fan found: monitor-only'
}
function Set-FanRpm([int]$rpm, [bool]$ensureManual) {
    $rpm = Get-ValidRpm $rpm
    if ($DryRun) { Write-Log "dry-run: would set $rpm rpm"; return }
    switch ($script:fan.name) {
        'razer' {
            if ($ensureManual) { Invoke-Razer @('fan', 'manual') | Out-Null }
            Invoke-Razer @('fan', 'rpm', "$rpm") | Out-Null
        }
        'lhm' { $p = Get-LhmPct $rpm; foreach ($c in $script:lhmControls) { $c.Control.SetSoftware([single]$p) } }
        default { }   # monitor-only: the fan is never written
    }
}
function Test-FanState([int]$want) {
    # true when the fan is under our control at $want; false makes the loop re-assert
    switch ($script:fan.name) {
        'razer' { $st = Get-FanState; return [bool]($st.manual -and @($st.rpm | Where-Object { $_ -ne $want }).Count -eq 0) }
        'lhm' {
            $p = Get-LhmPct $want
            foreach ($c in $script:lhmControls) {
                $k = $c.Control
                if ([string]$k.ControlMode -ne 'Software' -or [math]::Abs([double]$k.SoftwareValue - $p) -gt 1) { return $false }
            }
            return $true
        }
        default { return $true }
    }
}
function Restore-FanOnExit {
    # onExit "auto" (default): the backend's auto mode where it has one; onExit "fallback" (or no auto): the fallback rpm
    $mode = if ($cfg.onExit) { ([string]$cfg.onExit).Trim().ToLower() } else { 'auto' }
    if ($script:fan.name -notin @('razer', 'lhm')) { return }
    if ($mode -ne 'fallback' -and $script:fan.hasAuto) {
        if ($script:fan.name -eq 'razer') { Invoke-Razer @('fan', 'auto') | Out-Null }
        else { foreach ($c in $script:lhmControls) { $c.Control.SetDefault() } }
        Write-Log "exit: fan back to auto ($($script:fan.name))"
        return
    }
    Set-FanRpm $fallbackRpm $false; Write-Log "exit: set $fallbackRpm rpm"
}
# LibreHardwareMonitorLib.dll: config lhmDll, else next to this script (or in lhm\)
function Resolve-LhmDll {
    foreach ($p in @([string]$cfg.lhmDll, (Join-Path $here 'LibreHardwareMonitorLib.dll'), (Join-Path $here 'lhm\LibreHardwareMonitorLib.dll'))) {
        if ($p -and (Test-Path -LiteralPath $p)) { return $p }
    }
    return $null
}

# ---- temps (LHM also gives the lhm backend its fan controls) ----
if ($cfgNote) { Write-Log $cfgNote }
# PawnIO: the kernel driver LibreHardwareMonitor 0.9.5+ needs for the CPU temp (the old WinRing0 is on the Windows
# driver blocklist); this script never installs a driver, it only logs the missing one (the app shows the install step)
function Test-PawnIo {
    if ($env:FANCURVE_PAWNIO_STUB) { return ($env:FANCURVE_PAWNIO_STUB -eq 'installed') }
    try { return [bool](Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\PawnIO') } catch { return $false }
}
$lhm = $null; $cpuHw = $null; $script:gpuHw = @(); $script:pawnIo = $true
# -SimTemps: the 'sim' backend (dry-run), or monitor-only when the config says backend none (nothing is ever written)
if ($sim) { if ($backendPref -eq 'none') { Set-FanBackend 'none' 'backend none: monitor-only, simulated' } else { Set-FanBackend 'sim' 'simulated, dry-run' } }
if (-not $sim -and -not $AmbientOnce) {
    $razerOk = Find-RazerBackend
    # board sensors whenever razer-cli is not the backend: lhm writes its controls, monitor-only reads the fan rpm back
    $wantBoard = (-not $razerOk)
    try {
        $dll = Resolve-LhmDll
        if (-not $dll) { throw 'LibreHardwareMonitorLib.dll not found (config lhmDll, or next to fan-curve.ps1)' }
        # a zip downloaded in a browser marks every file (Mark-of-the-Web); PowerShell 5.1 refuses to load a marked dll
        try { Get-ChildItem -LiteralPath (Split-Path -Parent $dll) -Filter '*.dll' -File | Unblock-File -ErrorAction Stop } catch { Write-Log "LHM unblock failed: $($_.Exception.Message)" }
        Add-Type -Path $dll
        $lhm = New-Object LibreHardwareMonitor.Hardware.Computer
        $lhm.IsCpuEnabled = $true
        # GPU temp for NVIDIA, AMD and Intel GPUs (nvidia-smi stays as the fallback)
        $lhm.IsGpuEnabled = $true
        if ($wantBoard) { $lhm.IsMotherboardEnabled = $true; $lhm.IsControllerEnabled = $true }
        $lhm.Open()
        $cpuHw = $lhm.Hardware | Where-Object { $_.HardwareType -eq 'Cpu' } | Select-Object -First 1
        # discrete GPUs first, the integrated Intel GPU last
        $script:gpuHw = @($lhm.Hardware | Where-Object { [string]$_.HardwareType -in @('GpuNvidia', 'GpuAmd', 'GpuIntel') } |
            Sort-Object { if ([string]$_.HardwareType -eq 'GpuIntel') { 1 } else { 0 } })
    } catch { Write-Log "LHM unavailable: $($_.Exception.Message)" }
    $script:pawnIo = Test-PawnIo
    if ($script:pawnIo) { Write-Log 'cpu driver: PawnIO installed' }
    else { Write-Log 'cpu driver: PawnIO missing: LibreHardwareMonitor cannot read the CPU temp without it; click Install CPU temp driver in the app (official installer from https://pawnio.eu), then restart the task' }
    if (-not $razerOk) { Select-FanBackend -SkipRazer }
}

# -RestoreAuto: the app's Turn off stops the task (Stop-ScheduledTask ends the script, so its exit restore never runs),
# then runs this hidden: the same Restore-FanOnExit the loop runs on exit (onExit "auto": the backend's auto mode)
if ($RestoreAuto) {
    $rc = 0
    if ($DryRun) { Write-Log ("restore-auto: dry-run: would restore auto (fan backend {0})" -f $script:fan.name) }
    else {
        if ($script:fan.name -eq 'none' -and $backendPref -ne 'none') {
            # the configured backend did not open (lhm needs admin, razer-cli missing): nothing was restored
            if ($backendPref -eq 'auto') {
                # auto found nothing writable from this process: a monitor-only PC has nothing to restore, but a task that
                # drives the fan through LHM (admin) cannot be told apart from here, so report it unconfirmed
                Write-Log 'restore-auto: restore failed: no fan control found from here (backend auto); a monitor-only PC has nothing to restore, LHM fan control needs admin'
            }
            else { Write-Log ("restore-auto: restore failed: fan backend {0} did not open (got none)" -f $backendPref) }
            $rc = 1
        }
        else {
            try { Restore-FanOnExit; Write-Log ("restore-auto: fan back to auto (fan backend {0})" -f $script:fan.name) }
            catch { Write-Log "restore-auto: fan restore failed: $($_.Exception.Message)"; $rc = 1 }
        }
    }
    if ($lhm) { try { $lhm.Close() } catch {} }
    if ($mutex) { try { $mutex.ReleaseMutex() } catch {} }
    exit $rc
}

# ---- CPU source selection ----
# default: the ThrottleStop log only when a ThrottleStop.ini is configured, else HWiNFO (when on) then LHM
$cpuSourcePref = if ($cfg.cpuSource) { ([string]$cfg.cpuSource).Trim().ToLower() } elseif ($cfg.throttleStopIni) { 'throttlestop' } else { 'lhm' }
$hwinfoOn = ($cfg.hwinfoEnabled -eq $true)
$script:cpuSource = $null; $script:cpuSourceNow = $null; $script:cpuLoad = $null; $script:gpuFromLog = $null
# the LHM CPU temp sensor in use (CPU Package, else Core Max as a fallback): Get-CpuTemp sets it, Write-CpuSensor logs a change
$script:cpuSensor = $null; $script:cpuSensorNow = $null
function Set-CpuSource([string]$name) { $script:cpuSourceNow = $name }   # no output here: Get-CpuTemp returns a value
function Write-CpuSensor {
    # v1.0.1: which LHM CPU temp sensor the fan follows, logged once per change (never every poll). CPU Package first;
    # Core Max only as a fallback (the two can differ by 5-15 C on laptops, so a fallback is never silent)
    $n = $script:cpuSensorNow
    if (-not $n -or $n -eq $script:cpuSensor) { return }
    if ($n -eq 'Core Max') { Write-Log ('cpu sensor: Core Max (fallback: CPU Package missing or unreadable){0}' -f $(if ($script:cpuSensor) { " (was $($script:cpuSensor))" } else { '' })) }
    elseif ($script:cpuSensor) { Write-Log "cpu sensor: $n (was $($script:cpuSensor))" }
    else { Write-Log "cpu sensor: $n" }
    $script:cpuSensor = $n
}
function Write-CpuSource {
    # logged on start (first reading) and on every change; the app reads the last 'cpu source:' line
    $name = $script:cpuSourceNow
    if (-not $name -or $name -eq $script:cpuSource) { return }
    if ($script:cpuSource) { Write-Log "cpu source: $name (was $($script:cpuSource))" } else { Write-Log "cpu source: $name" }
    $script:cpuSource = $name
}

# ---- ThrottleStop log file (CPU temp + load + GPU temp); ThrottleStop runs 24/7 with Log File on ----
$tsIni = if ($cfg.throttleStopIni) { [string]$cfg.throttleStopIni } else { $null }
# ThrottleStop writes its log in batches about once per 60 s, so the newest row is often 60 s old while it logs
# normally; a 30 s cutoff flapped to gpu-only for most of each minute. Default 120 s, key throttleStopStaleSec (min 10).
$tsStaleSec = 120
if ($null -ne $cfg.throttleStopStaleSec) { try { $tsStaleSec = [math]::Max(10, [int]$cfg.throttleStopStaleSec) } catch {} }
$tsTailBytes = 4096
$latin1 = [System.Text.Encoding]::GetEncoding(28591)
$script:tsDir = $null; $script:tsIniTime = [datetime]::MinValue
$script:tsFile = $null; $script:tsCols = $null; $script:tsLen = 0L
function Get-ThrottleStopDir {
    # LogFileDirectory from ThrottleStop.ini, re-read only when the ini changes; default Logs next to the ini
    try {
        if (-not $tsIni -or -not (Test-Path -LiteralPath $tsIni)) { return $null }
        $t = (Get-Item -LiteralPath $tsIni).LastWriteTimeUtc
        if ($t -ne $script:tsIniTime) {
            $script:tsIniTime = $t
            $script:tsDir = Join-Path (Split-Path -Parent $tsIni) 'Logs'
            foreach ($l in [System.IO.File]::ReadAllLines($tsIni, $latin1)) {
                if ($l -match '^\s*LogFileDirectory\s*=\s*(.+?)\s*$') { $script:tsDir = $Matches[1]; break }
            }
        }
    } catch { return $null }
    return $script:tsDir
}
function Get-ThrottleStopColumns([string]$header) {
    # locate columns by header name; the degree sign of the temp column may arrive as any byte(s)
    $h = $header.TrimStart([char]0xEF, [char]0xBB, [char]0xBF, [char]0xFEFF).Trim() -split '\s+'
    $c = @{ date = -1; time = -1; temp = -1; load = -1; gpu = -1 }
    for ($i = 0; $i -lt $h.Count; $i++) {
        $x = $h[$i]
        if ($x -eq 'Date') { $c.date = $i }
        elseif ($x -eq 'Time') { $c.time = $i }
        elseif ($x -eq 'C0%') { $c.load = $i }
        elseif ($x -eq 'GPU') { $c.gpu = $i }
        elseif ($c.temp -lt 0 -and $x -cmatch '^[^A-Za-z0-9%]{0,3}C$') { $c.temp = $i }
    }
    if ($c.date -lt 0 -or $c.time -lt 0 -or $c.temp -lt 0 -or $c.load -lt 0) { return $null }
    $c.max = ($c.date, $c.time, $c.temp, $c.load | Measure-Object -Maximum).Maximum
    return $c
}
function ConvertFrom-ThrottleStopRow([string]$line, $c) {
    # returns @{ at; cpuTemp; cpuLoad; gpuTemp } or $null; extra trailing tokens (PL2, EDP) are ignored
    $tok = $line.Trim() -split '\s+'
    if ($tok.Count -le $c.max) { return $null }
    $inv = [System.Globalization.CultureInfo]::InvariantCulture
    $fl = [System.Globalization.NumberStyles]::Float
    $at = [datetime]::MinValue
    if (-not [datetime]::TryParseExact(($tok[$c.date] + ' ' + $tok[$c.time]), 'yyyy-MM-dd HH:mm:ss', $inv, [System.Globalization.DateTimeStyles]::None, [ref]$at)) { return $null }
    [double]$t = 0; [double]$l = 0; [double]$g = 0
    if (-not [double]::TryParse($tok[$c.temp], $fl, $inv, [ref]$t) -or $t -le 0 -or $t -ge 120) { return $null }
    $load = $null
    if ([double]::TryParse($tok[$c.load], $fl, $inv, [ref]$l) -and $l -ge 0 -and $l -le 100) { $load = $l }
    $gpuT = $null
    if ($c.gpu -ge 0 -and $tok.Count -gt $c.gpu -and [double]::TryParse($tok[$c.gpu], $fl, $inv, [ref]$g) -and $g -gt 0 -and $g -lt 120) { $gpuT = $g }
    return @{ at = $at; cpuTemp = $t; cpuLoad = $load; gpuTemp = $gpuT }
}
function Read-ThrottleStopFile([string]$path, [datetime]$now) {
    if (-not [System.IO.File]::Exists($path)) { return $null }
    $fs = $null
    try {
        $fs = New-Object System.IO.FileStream($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete))
        $len = $fs.Length
        if ($len -le 0) { return $null }
        # header (first line) is read once per file; again only when the file is new or shrank
        if ($script:tsFile -ne $path -or -not $script:tsCols -or $len -lt $script:tsLen) {
            $script:tsCols = $null; $script:tsFile = $null
            $n = [int][math]::Min($len, 1024); $buf = New-Object byte[] $n
            $fs.Position = 0; $got = $fs.Read($buf, 0, $n)
            $head = $latin1.GetString($buf, 0, $got)
            $nl = $head.IndexOf("`n"); if ($nl -lt 0) { return $null }
            $cols = Get-ThrottleStopColumns $head.Substring(0, $nl)
            if (-not $cols) { return $null }
            $script:tsCols = $cols; $script:tsFile = $path
        }
        $script:tsLen = $len
        # tail only: seek to the last few KB, never read the whole growing file
        $n = [int][math]::Min($len, [long]$tsTailBytes); $buf = New-Object byte[] $n
        $fs.Position = $len - $n
        $got = 0; while ($got -lt $n) { $k = $fs.Read($buf, $got, $n - $got); if ($k -le 0) { break }; $got += $k }
        $text = $latin1.GetString($buf, 0, $got)
        # a row is complete only once its newline is written (rows arrive in bursts): drop the unfinished tail
        $end = $text.LastIndexOf("`n"); if ($end -lt 0) { return $null }
        $lines = $text.Substring(0, $end).Split("`n")
        for ($i = $lines.Count - 1; $i -ge 0; $i--) {
            if ($i -eq 0 -and $len -gt $n) { break }   # first piece may be cut by the seek
            $row = ConvertFrom-ThrottleStopRow $lines[$i] $script:tsCols
            if (-not $row) { continue }
            $age = ($now - $row.at).TotalSeconds
            if ($age -gt $tsStaleSec -or $age -lt -$tsStaleSec) { return $null }   # stale (or clock jump): fall through
            return $row
        }
    } catch { return $null } finally { if ($fs) { $fs.Dispose() } }
    return $null
}
function Read-ThrottleStop {
    # returns @{ cpuTemp; cpuLoad; gpuTemp; at } from today's YYYY-MM-DD.txt, or $null (missing, unparsable, stale)
    $dir = Get-ThrottleStopDir
    if (-not $dir) { return $null }
    $now = Get-Date
    $r = Read-ThrottleStopFile (Join-Path $dir ($now.ToString('yyyy-MM-dd') + '.txt')) $now
    # just after midnight the newest fresh row can still sit in yesterday's file
    if (-not $r -and $now.TimeOfDay.TotalSeconds -lt $tsStaleSec) {
        $r = Read-ThrottleStopFile (Join-Path $dir ($now.AddDays(-1).ToString('yyyy-MM-dd') + '.txt')) $now
    }
    return $r
}
# prune ThrottleStop daily logs: on start and once per day; only YYYY-MM-DD.txt in LogFileDirectory older than
# throttleStopKeepDays (default 7, 0 = off), never today's file, never any other file; -DryRun only logs what it would prune
$tsKeepDays = if ($null -ne $cfg.throttleStopKeepDays) { [int]$cfg.throttleStopKeepDays } else { 7 }
$script:tsPruneDay = $null
function Invoke-ThrottleStopPrune {
    $today = (Get-Date).Date
    if ($script:tsPruneDay -eq $today) { return }
    $script:tsPruneDay = $today
    if ($tsKeepDays -le 0) { return }
    $dir = Get-ThrottleStopDir
    if (-not $dir -or -not (Test-Path -LiteralPath $dir -PathType Container)) { return }
    $cut = $today.AddDays(-$tsKeepDays)
    $inv = [System.Globalization.CultureInfo]::InvariantCulture
    $gone = @()
    foreach ($f in @(Get-ChildItem -LiteralPath $dir -File -ErrorAction SilentlyContinue)) {
        if ($f.Name -notmatch '^(\d{4}-\d{2}-\d{2})\.txt$') { continue }
        $d = [datetime]::MinValue
        if (-not [datetime]::TryParseExact($Matches[1], 'yyyy-MM-dd', $inv, [System.Globalization.DateTimeStyles]::None, [ref]$d)) { continue }
        if ($d -ge $cut -or $d -ge $today) { continue }
        if ($DryRun) { $gone += $f.Name; continue }
        try { Remove-Item -LiteralPath $f.FullName -Force -ErrorAction Stop; $gone += $f.Name } catch { Write-Log "throttlestop prune failed $($f.Name): $($_.Exception.Message)" }
    }
    if ($gone.Count -gt 0) {
        Write-Log ("throttlestop prune{0}: {1} file(s) older than {2} days in {3}: {4}" -f $(if ($DryRun) { ' (dry-run, would delete)' } else { '' }), $gone.Count, $tsKeepDays, $dir, ($gone -join ', '))
    }
}

# ---- HWiNFO shared memory (CPU temp + load); only when hwinfoEnabled; started by this elevated script, no UAC ----
$hwStarted = $null; $hwProc = $null
function Start-HwInfo {
    if (-not $cfg.hwinfoExe -or -not (Test-Path $cfg.hwinfoExe)) { return }
    $running = Get-Process -Name 'HWiNFO64' -ErrorAction SilentlyContinue
    # forget a tracked copy that has exited, so a reopened copy can be adopted
    if ($script:hwProc) { try { if ($script:hwProc.HasExited -ne $false) { $script:hwProc = $null; $script:hwStarted = $null } } catch { $script:hwProc = $null; $script:hwStarted = $null } }
    $hwProc = $script:hwProc; $hwStarted = $script:hwStarted
    # adopt any copy of the configured exe (one this task or the owner started), so the 11 h restart keeps shared memory alive
    if ($running -and -not $hwProc) {
        $own = $running | Where-Object { try { $_.Path -eq $cfg.hwinfoExe } catch { $false } } | Select-Object -First 1
        if ($own) { $script:hwProc = $own; $script:hwStarted = $own.StartTime; $hwProc = $own; $hwStarted = $own.StartTime }
    }
    # free HWiNFO stops shared memory after 12 h: restart the tracked copy of the configured exe
    if ($running -and $hwProc -and -not $hwProc.HasExited -and $hwStarted -and
        ((Get-Date) - $hwStarted).TotalHours -ge [double]$cfg.hwinfoRestartHours) {
        Write-Log 'HWiNFO restart (shared memory 12 h limit)'
        try { $hwProc.Kill(); $hwProc.WaitForExit(5000) | Out-Null } catch { Write-Log "HWiNFO kill failed: $($_.Exception.Message)" }
        $running = Get-Process -Name 'HWiNFO64' -ErrorAction SilentlyContinue
        if ($running) { Write-Log 'HWiNFO still running after kill; no second copy started'; return }
    }
    if (-not $running) {
        $hwProc = Start-Process -FilePath $cfg.hwinfoExe -WindowStyle Minimized -PassThru
        $script:hwProc = $hwProc; $script:hwStarted = Get-Date
        Write-Log "HWiNFO started pid=$($hwProc.Id)"
    }
}
function Read-HwInfo {
    # returns @{ cpuTemp; cpuLoad } or $null
    $mmf = $null; $view = $null
    try {
        $mmf = [System.IO.MemoryMappedFiles.MemoryMappedFile]::OpenExisting('Global\HWiNFO_SENS_SM2', [System.IO.MemoryMappedFiles.MemoryMappedFileRights]::Read)
        $view = $mmf.CreateViewAccessor(0, 0, [System.IO.MemoryMappedFiles.MemoryMappedFileAccess]::Read)
        # a frozen mapping (HWiNFO hung, or its free 12 h limit) must not steer the fans: poll_time older than 30 s = no data
        $poll = [DateTimeOffset]::FromUnixTimeSeconds([long]$view.ReadUInt64(12)).UtcDateTime
        if (([DateTime]::UtcNow - $poll).TotalSeconds -gt 30) { return $null }
        $offR = $view.ReadUInt32(32); $sizeR = $view.ReadUInt32(36); $numR = $view.ReadUInt32(40)
        $temp = $null; $load = $null; $buf = New-Object byte[] 128
        for ($i = 0; $i -lt $numR; $i++) {
            $base = [long]$offR + [long]$i * $sizeR
            $type = $view.ReadUInt32($base)
            if ($type -ne 1 -and $type -ne 7) { continue }   # 1 temp, 7 usage
            $view.ReadArray($base + 12, $buf, 0, 128) | Out-Null
            $label = [Text.Encoding]::ASCII.GetString($buf).Split([char]0)[0]
            $val = $view.ReadDouble($base + 284)
            if ($type -eq 1 -and $null -eq $temp -and $label -eq 'CPU Package') { $temp = $val }
            if ($type -eq 7 -and $null -eq $load -and $label -eq 'Total CPU Usage') { $load = $val }
            if ($null -ne $temp -and $null -ne $load) { break }
        }
        if ($null -ne $temp -and ($temp -le 0 -or $temp -ge 120)) { $temp = $null }
        return @{ cpuTemp = $temp; cpuLoad = $load }
    } catch { return $null }
    finally { if ($view) { $view.Dispose() }; if ($mmf) { $mmf.Dispose() } }
}

# ---- CPU watcher: log top processes when hot or busy ----
$watchLog = Join-Path $here $(if ($cfg.cpuWatch.log) { $cfg.cpuWatch.log } else { 'cpu-watch.log' })
$lastWatch = [datetime]::MinValue
function Invoke-CpuWatch($temp, $load) {
    if (-not $cfg.cpuWatch) { return }
    $hot = ($null -ne $temp -and $temp -ge [double]$cfg.cpuWatch.tempC)
    $busy = ($null -ne $load -and $load -ge [double]$cfg.cpuWatch.loadPct)
    if (-not ($hot -or $busy)) { return }
    if (((Get-Date) - $script:lastWatch).TotalSeconds -lt [double]$cfg.cpuWatch.cooldownSec) { return }
    $script:lastWatch = Get-Date
    try {
        $a = @{}; Get-Process | ForEach-Object { try { $a[$_.Id] = $_.TotalProcessorTime.TotalMilliseconds } catch {} }
        $sw = [Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Milliseconds 1000
        $b = @{}; Get-Process | ForEach-Object { try { $b[$_.Id] = @($_.ProcessName, $_.TotalProcessorTime.TotalMilliseconds) } catch {} }
        $ms = [math]::Max(1.0, $sw.Elapsed.TotalMilliseconds)
        $cores = [Environment]::ProcessorCount
        $top = $b.Keys | Where-Object { $a.ContainsKey($_) } | ForEach-Object {
            [pscustomobject]@{ n = $b[$_][0]; id = $_; pct = ($b[$_][1] - $a[$_]) * 100 / $ms / $cores }
        } | Sort-Object pct -Descending | Select-Object -First ([int]$cfg.cpuWatch.top)
        $parts = $top | ForEach-Object { '{0}({1}) {2:N1}%' -f $_.n, $_.id, $_.pct }
        $line = '{0} temp={1} load={2} top: {3}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $(if ($null -ne $temp) { $temp } else { 'n/a' }), $(if ($null -ne $load) { '{0:N0}%' -f $load } else { 'n/a' }), ($parts -join ', ')
        if ((Test-Path $watchLog) -and (Get-Item $watchLog).Length -gt 1MB) { Move-Item $watchLog "$watchLog.1" -Force }
        Add-Content -Path $watchLog -Value $line -Encoding utf8
    } catch {}
}

function Get-CpuTemp {
    # order: throttlestop -> HWiNFO (only when hwinfoEnabled) -> LHM -> none (GPU only)
    $script:cpuLoad = $null; $script:gpuFromLog = $null
    if ($cpuSourcePref -eq 'throttlestop') {
        $ts = Read-ThrottleStop
        if ($ts) { $script:cpuLoad = $ts.cpuLoad; $script:gpuFromLog = $ts.gpuTemp; Set-CpuSource 'throttlestop'; return [double]$ts.cpuTemp }
    }
    if ($hwinfoOn) {
        $hw = Read-HwInfo
        if ($hw -and $null -ne $hw.cpuTemp) { $script:cpuLoad = $hw.cpuLoad; Set-CpuSource 'hwinfo'; return [double]$hw.cpuTemp }
    }
    if ($cpuHw) {
        try {
            $cpuHw.Update()
            # v1.0.1: the CPU Total load under LHM too, so the cpu-watch busy trigger (cpuWatch.loadPct) works on lhm
            $ld = $cpuHw.Sensors | Where-Object { $_.SensorType -eq 'Load' -and $_.Name -eq 'CPU Total' } | Select-Object -First 1
            if ($ld -and $null -ne $ld.Value -and $ld.Value -ge 0 -and $ld.Value -le 100) { $script:cpuLoad = [double]$ld.Value }
            # CPU Package first; Core Max only when Package is missing or unreadable (Write-CpuSensor logs which one)
            foreach ($sn in @('CPU Package', 'Core Max')) {
                $s = $cpuHw.Sensors | Where-Object { $_.SensorType -eq 'Temperature' -and $_.Name -eq $sn } | Select-Object -First 1
                if ($s -and $null -ne $s.Value -and $s.Value -gt 0 -and $s.Value -lt 120) { $script:cpuSensorNow = $sn; Set-CpuSource 'lhm'; return [double]$s.Value }
            }
        } catch {}
    }
    Set-CpuSource 'gpu-only'
    return $null
}
function Get-GpuTemp {
    # order: LibreHardwareMonitor (NVIDIA, AMD, Intel; the hottest GPU core) -> nvidia-smi (NVIDIA only)
    $best = $null
    foreach ($g in @($script:gpuHw)) {
        try {
            $g.Update()
            $s = $g.Sensors | Where-Object { [string]$_.SensorType -eq 'Temperature' -and $_.Name -eq 'GPU Core' } | Select-Object -First 1
            if (-not $s) { $s = $g.Sensors | Where-Object { [string]$_.SensorType -eq 'Temperature' } | Select-Object -First 1 }
            if ($s -and $null -ne $s.Value) { $v = [double]$s.Value; if ($v -gt 0 -and $v -lt 120 -and ($null -eq $best -or $v -gt $best)) { $best = $v } }
        } catch {}
    }
    if ($null -ne $best) { return $best }
    $ErrorActionPreference = 'Continue'
    try {
        $raw = @(& nvidia-smi --query-gpu=temperature.gpu --format=csv,noheader,nounits 2>$null)
        $t = if ($raw.Count -gt 0) { [string]$raw[0] } else { '' }
        if ($LASTEXITCODE -eq 0 -and $t -match '^\s*(\d+)\s*$') { $v = [double]$Matches[1]; if ($v -gt 0 -and $v -lt 120) { return $v } }
    } catch {}
    return $null
}

# ---- rpm limits (validated: 2000..5000, steps of 100) ----
$maxRpm = Get-ValidRpm $(if ($null -ne $cfg.maxRpm) { $cfg.maxRpm } else { 5000 })
$minRpm = [int][math]::Min($maxRpm, (Get-ValidRpm $(if ($null -ne $cfg.minRpm) { $cfg.minRpm } else { 2600 })))
$fallbackRpm = Get-ValidRpm $(if ($null -ne $cfg.fallbackRpm) { $cfg.fallbackRpm } else { 4000 })

# ---- curve ----
$points = @($cfg.curve | ForEach-Object { , @([double]$_[0], (Get-ValidRpm $_[1])) })
function Get-CurveRpm([double]$t) {
    if ($t -le $points[0][0]) { $r = $points[0][1] }
    elseif ($t -ge $points[-1][0]) { $r = $points[-1][1] }
    else {
        for ($i = 0; $i -lt $points.Count - 1; $i++) {
            $a = $points[$i]; $b = $points[$i + 1]
            if ($t -ge $a[0] -and $t -le $b[0]) {
                $r = $a[1] + ($b[1] - $a[1]) * ($t - $a[0]) / ($b[0] - $a[0]); break
            }
        }
    }
    $r = [int]([math]::Round($r / 100) * 100)
    return [int][math]::Max($minRpm, [math]::Min($maxRpm, (Get-ValidRpm $r)))
}

# ---- reactive parts (each with an on/off switch in fan-curve.json, default on) ----
function Get-CfgNum([string]$name, [double]$def) { $v = $cfg.$name; if ($null -eq $v) { return $def }; try { return [double]$v } catch { return $def } }
function Get-CfgOn([string]$name) { $v = $cfg.$name; if ($null -eq $v) { return $true }; return ($v -eq $true) }
# rise boost: raw max temp up >= riseC since the previous poll -> +boostRpm on the curve target for boostHoldSec.
# v1.0.1: the rise must hold for 2 consecutive polls (a one-poll jitter never boosts) and the averaged temp must be at
# least boostMinTempC (default 65 C: a cool CPU gets no boost). A boost shorter than $boostShortSec drops at once when it
# ends (no slow ramp-down after it, so a short boost leaves no sawtooth)
$boostOn = Get-CfgOn 'boostEnabled'
$riseC = Get-CfgNum 'riseC' 2
# config key boostMinTempC (HOW-TO-TUNE.md); app: Rise boost > Boost from
$boostMinC = [math]::Max(0.0, [math]::Min(100.0, [double](Get-CfgNum 'boostMinTempC' 65)))
$boostShortSec = 20
$boostRpm = [int]([math]::Max(0, [math]::Min(3000, [math]::Round((Get-CfgNum 'boostRpm' 400) / 100.0, [MidpointRounding]::AwayFromZero) * 100)))
$boostHoldSec = [math]::Max(0, (Get-CfgNum 'boostHoldSec' 15))
# slow ramp-down: at most rampDownStep rpm per rampDownEverySec on the way down; ramp-up stays immediate
$rampOn = Get-CfgOn 'rampDownEnabled'
$rampStep = [int]([math]::Max(100, [math]::Round((Get-CfgNum 'rampDownStep' 100) / 100.0, [MidpointRounding]::AwayFromZero) * 100))
$rampEvery = [math]::Max(1, (Get-CfgNum 'rampDownEverySec' 15))
# ambient floor: room above ambientBaseC raises minRpm by ambientRpmPerC per C (capped at maxRpm); unknown or older
# than 2 h = no change. Humidity never changes the fan, so it is neither logged nor shown (ambient.json keeps the raw value).
$ambOn = Get-CfgOn 'ambientEnabled'
$ambBase = Get-CfgNum 'ambientBaseC' 25
$ambPerC = [math]::Max(0, (Get-CfgNum 'ambientRpmPerC' 100))
$ambEvery = [math]::Max(60, (Get-CfgNum 'ambientEverySec' 900))
$ambTimeoutSec = 10
$ambStaleSec = 7200
# indoor estimate (the owner is almost always indoors): roomTempC (default 26 C; the older key indoorSetpointC is read
# when roomTempC is missing) is the base of the ambient floor. Unheated homes track the weather, so the Open-Meteo
# OUTDOOR temp moves the estimate a lot:
# indoor = roomTempC + clamp((outdoor - roomTempC) * outdoorNudge, -outdoorNudgeMaxC, +outdoorNudgeMaxC)
# (defaults 0.6 and 6 C: outdoor 18.5 -> 21.5, outdoor 35 -> 31.4); no outdoor temp (no location, failed or stale
# fetch) = roomTempC alone. Set outdoorNudge 0 to pin the estimate to roomTempC (the owner override).
# Every key is held inside its README range (roomTempC 10..40, outdoorNudge 0..1, outdoorNudgeMaxC 0..10); a room
# temp outside is logged and clamped
$indoorSetC = 26.0
if ($null -ne $cfg.roomTempC) { try { $indoorSetC = [double]$cfg.roomTempC } catch {} }
elseif ($null -ne $cfg.indoorSetpointC) { try { $indoorSetC = [double]$cfg.indoorSetpointC } catch {} }
if ([double]::IsNaN($indoorSetC)) { $indoorSetC = 26.0 }
$roomRaw = $indoorSetC
# double literals: [math]::Min(1, 0.1) picks the int overload in PowerShell and returns 0
$indoorSetC = [double][math]::Max(10.0, [math]::Min(40.0, [double]$indoorSetC))
if ($roomRaw -ne $indoorSetC) { Write-Log ('roomTempC {0} C is outside 10..40: using {1} C' -f $roomRaw.ToString([cultureinfo]::InvariantCulture), $indoorSetC.ToString([cultureinfo]::InvariantCulture)) }
$outNudge = [math]::Max(0.0, [math]::Min(1.0, [double](Get-CfgNum 'outdoorNudge' 0.6)))
$outNudgeMaxC = [math]::Max(0.0, [math]::Min(10.0, [double](Get-CfgNum 'outdoorNudgeMaxC' 6.0)))
# location (owner-selectable in the app): location { name, latitude, longitude }; flat latitude/longitude also read
# no built-in location: until one is set nothing is fetched and the room-temp floor uses roomTempC alone
$locName = $null; $locLat = 0.0; $locLon = 0.0; $locSet = $false
try {
    $lo = $cfg.location
    $nm = if ($lo -and $lo.name) { $lo.name } elseif ($cfg.locationName) { $cfg.locationName } else { $null }
    $la = if ($lo -and $null -ne $lo.latitude) { $lo.latitude } elseif ($null -ne $cfg.latitude) { $cfg.latitude } else { $null }
    $ln = if ($lo -and $null -ne $lo.longitude) { $lo.longitude } elseif ($null -ne $cfg.longitude) { $cfg.longitude } else { $null }
    if ($null -ne $la -and $null -ne $ln) {
        $la = [double]$la; $ln = [double]$ln
        if ($la -ge -90 -and $la -le 90 -and $ln -ge -180 -and $ln -le 180) { $locLat = $la; $locLon = $ln; $locSet = $true; if ($nm) { $locName = [string]$nm } else { $locName = 'custom' } }
        else { Write-Log "ambient: location $la,$ln out of range; outdoor temp not fetched, the room-temp floor uses roomTempC alone" }
    }
} catch { Write-Log "ambient: location unreadable ($($_.Exception.Message)); outdoor temp not fetched, the room-temp floor uses roomTempC alone" }
if (-not $locSet -and $ambOn -and -not $sim) { Write-Log 'ambient: no location set: the room-temp floor uses roomTempC alone (pick a city in the app, Settings > Location, to let the outdoor temp move it)' }
# only city-level coordinates (2 decimals, about 1 km) leave the machine; nothing else is sent
$locLatQ = [math]::Round($locLat, 2); $locLonQ = [math]::Round($locLon, 2)
$ambUrl = 'https://api.open-meteo.com/v1/forecast?latitude={0}&longitude={1}&current=temperature_2m,relative_humidity_2m' -f $locLatQ.ToString($invC), $locLonQ.ToString($invC)
$ambCachePath = Join-Path $cfgDir 'ambient.json'
$script:amb = $null; $script:ambPs = $null; $script:ambHandle = $null; $script:ambStarted = $null
$script:ambNextAt = [datetime]::MinValue; $script:ambFailed = $false
$ambFetch = {
    param([string]$u, [int]$timeoutSec)
    $ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $r = Invoke-RestMethod -Uri $u -TimeoutSec $timeoutSec -UseBasicParsing
    if ($null -eq $r -or $null -eq $r.current -or $null -eq $r.current.temperature_2m) { throw 'no current.temperature_2m in the answer' }
    $h = $null; if ($null -ne $r.current.relative_humidity_2m) { $h = [double]$r.current.relative_humidity_2m }
    [pscustomobject]@{ t = [double]$r.current.temperature_2m; h = $h }
}
function Set-AmbientFail([string]$msg) {
    # logged once until the next success; the next interval retries; a failure is never cached as a reading
    if (-not $script:ambFailed) { Write-Log "ambient fetch failed: $msg (retry every $ambEvery s; fan unchanged by ambient)" }
    $script:ambFailed = $true
}
function Set-Ambient([double]$t, $h) {
    $script:amb = @{ tempC = $t; humidity = $h; at = (Get-Now) }
    $script:ambFailed = $false
    try {
        $o = [ordered]@{ tempC = $t; humidity = $h; at = $script:amb.at.ToString('o'); name = $locName; latitude = $locLatQ; longitude = $locLonQ; source = 'open-meteo outdoor' }
        $tmp = "$ambCachePath.tmp"
        ($o | ConvertTo-Json) | Set-Content -LiteralPath $tmp -Encoding utf8
        Move-Item -LiteralPath $tmp -Destination $ambCachePath -Force
    } catch { Write-Log "ambient cache write failed: $($_.Exception.Message)" }
    # the Open-Meteo OUTDOOR temp (it moves the Room (est.) estimate, x0.6 up to 6 C by default); humidity drives nothing, so it is not logged
    Write-Log ("ambient: outdoor={0:N1} C (Open-Meteo, {1}, {2},{3})" -f $t, $locName, $locLatQ.ToString($invC), $locLonQ.ToString($invC))
}
function Read-AmbientCache {
    try {
        if (-not (Test-Path -LiteralPath $ambCachePath)) { return }
        $c = Get-Content -LiteralPath $ambCachePath -Raw | ConvertFrom-Json
        if ($null -eq $c.tempC -or -not $c.at) { return }
        # a cache of another location is not this room
        if ($null -eq $c.latitude -or $null -eq $c.longitude -or [math]::Abs([double]$c.latitude - $locLatQ) -gt 0.011 -or [math]::Abs([double]$c.longitude - $locLonQ) -gt 0.011) { return }
        $at = if ($c.at -is [datetime]) { $c.at } else { [datetime]::Parse([string]$c.at, $invC, [System.Globalization.DateTimeStyles]::RoundtripKind) }
        $script:amb = @{ tempC = [double]$c.tempC; humidity = $c.humidity; at = $at.ToLocalTime() }
    } catch { Write-Log "ambient cache unreadable: $($_.Exception.Message)" }
}
function Start-AmbientFetch {
    # background runspace: the fan loop never waits on the network
    $ps = [powershell]::Create()
    [void]$ps.AddScript($ambFetch.ToString()).AddArgument($ambUrl).AddArgument($ambTimeoutSec)
    $script:ambStarted = Get-Date
    $script:ambHandle = $ps.BeginInvoke(); $script:ambPs = $ps
}
function Complete-AmbientFetch {
    $ps = $script:ambPs; $h = $script:ambHandle
    if (-not $h.IsCompleted) {
        if (((Get-Date) - $script:ambStarted).TotalSeconds -lt ($ambTimeoutSec + 5)) { return }
        $script:ambPs = $null
        try { [void]$ps.BeginStop($null, $null) } catch {}
        Set-AmbientFail 'timed out'; return
    }
    $script:ambPs = $null
    try {
        $out = $ps.EndInvoke($h)
        if (-not $out -or $out.Count -eq 0) { throw $(if ($ps.Streams.Error.Count -gt 0) { $ps.Streams.Error[0].ToString() } else { 'no answer' }) }
        Set-Ambient ([double]$out[0].t) $out[0].h
    } catch { Set-AmbientFail $_.Exception.Message } finally { try { $ps.Dispose() } catch {} }
}
function Update-Ambient {
    if (-not $ambOn) { return }
    if ($sim) {
        if ($SimAmbientC -ne '') { $script:amb = @{ tempC = [double]::Parse($SimAmbientC, $invC); humidity = $null; at = (Get-Now) } }
        return
    }
    if (-not $locSet) { return }   # no location: nothing is fetched; the floor uses roomTempC alone
    if ($script:ambPs) { Complete-AmbientFetch; return }
    $now = Get-Date
    if ($now -lt $script:ambNextAt) { return }
    $script:ambNextAt = $now.AddSeconds($ambEvery)
    try { Start-AmbientFetch } catch { Set-AmbientFail $_.Exception.Message }
}
function Get-AmbientFloor([datetime]$now) {
    # returns @{ floor = effective minRpm; note = why }
    if (-not $ambOn) { return @{ floor = $minRpm; note = 'off' } }
    $a = $script:amb
    $out = $null; $outNote = 'outdoor unknown'
    if ($a -and $null -ne $a.tempC) {
        $age = ($now - $a.at).TotalSeconds
        if ($age -gt $ambStaleSec) { $outNote = 'outdoor stale {0} min' -f [int]($age / 60) }
        else { $out = [double]$a.tempC; $outNote = 'outdoor ' + $out.ToString('0.0', $invC) + 'C' }
    }
    $nudge = 0.0
    if ($null -ne $out) { $nudge = [math]::Max(-$outNudgeMaxC, [math]::Min($outNudgeMaxC, ($out - $indoorSetC) * $outNudge)) }
    $room = [math]::Round($indoorSetC + $nudge, 1)
    $src = 'indoor {0}C (room {1}C, {2} moves it {3}C)' -f $room.ToString('0.0', $invC), $indoorSetC.ToString('0.0', $invC), $outNote, $nudge.ToString('+0.0;-0.0;0.0', $invC)
    if ($room -le $ambBase) { return @{ floor = $minRpm; note = ('{0} <= {1}C +0' -f $src, $ambBase) } }
    $add = [int]([math]::Round($ambPerC * ($room - $ambBase) / 100.0, [MidpointRounding]::AwayFromZero) * 100)
    $f = [int][math]::Min($maxRpm, $minRpm + $add)
    return @{ floor = $f; note = ('{0} +{1}' -f $src, ($f - $minRpm)) }
}
if ($ambOn -and ($locSet -or $sim)) { Read-AmbientCache }

if ($AmbientOnce) {
    if (-not $ambOn -or -not $locSet) { Write-Log 'ambient: off (ambientEnabled false or no location set); nothing fetched'; exit 0 }
    try { $o = & $ambFetch $ambUrl $ambTimeoutSec; Set-Ambient ([double]$o.t) $o.h; exit 0 }
    catch { Write-Log "ambient fetch failed: $($_.Exception.Message)"; exit 1 }
}

# ---- loop ----
$samples = New-Object System.Collections.Generic.List[double]
$current = 0; $loop = 0; $failStreak = 0; $warnedCpu = $false
$curveT = 0; $prevRaw = $null; $boostUntil = [datetime]::MinValue; $lastChangeAt = [datetime]::MinValue; $lastSig = ''
$prevRaw2 = $null; $boostFrom = [datetime]::MinValue; $prevBoost = 0; $boostDrop = 0
$loopRpm = 0
# hysteresisHoldSec (0..600, default 60): the hysteresis band holds the last curve step at most this long, then the
# curve value at the temp is followed, so a steady temp below always reaches the curve (README: ramp-down bound)
$hystHoldSec = [math]::Max(0.0, [math]::Min(600.0, [double](Get-CfgNum 'hysteresisHoldSec' 60)))
$script:hystSince = $null
# the plain "why" the app shows under the chart; every number comes from this poll's own values, never a second source:
# $fan = the rpm the fan runs at after this poll, $curve = the curve value at the temp, $held = the curve step the
# hysteresis band holds ($curve when none) for $holdLeft s more, $holdFloor / $settle = the lowest rpm the fan may reach
# while the band holds / once it ends (room floor and target mode included), $nextDrop = s until the slow ramp-down may
# drop next. Only the reasons that act now are named. The time is the fan's own path from $fan to $settle: no drop below
# $holdFloor until the hold ends, then one $step per $every s, rounded up to a poll ($poll s); none while a boost runs.
# the s from $fan down to $settle: no drop below $holdFloor for $hl s, one $step per $every s from $nextDrop (no ramp-down:
# straight to $holdFloor, then to $settle when the hold ends). Get-WhyPlain names the hold or the ramp-down only when it
# makes this time longer (the hold vs $hl = 0, the ramp-down vs a direct drop), so a reason that changes nothing is not named
function Get-WhyEta([int]$fan, [int]$settle, [int]$holdFloor, [double]$hl, [bool]$rampOn, [int]$step, [double]$every, [double]$nextDrop) {
    if ($fan -le $settle) { return 0.0 }
    if (-not $rampOn -or $step -le 0) { if ($hl -gt 0 -and $holdFloor -gt $settle) { return $hl }; return 0.0 }
    $t = 0.0; $lvl = $fan; $next = [math]::Max(0.0, $nextDrop); $n = 0
    while ($lvl -gt $settle -and $n -lt 1000) {
        $n++
        $low = if ($next -lt $hl) { $holdFloor } else { $settle }
        if ($low -ge $lvl) { $next = [math]::Max($next, $hl); continue }
        $lvl = [math]::Max($low, $lvl - $step); $t = $next; $next += $every
    }
    return $t
}
function Get-WhyPlain([int]$fan, [int]$curve, [int]$held, [double]$holdLeft, [string]$holdC, [int]$boost, [string[]]$extra,
    [int]$holdFloor, [int]$settle, [bool]$rampOn, [int]$step, [double]$every, [double]$nextDrop, [double]$poll) {
    if ($fan -eq $curve) { return $null }
    if ($step -le 0) { $rampOn = $false }
    if ($poll -le 0) { $poll = 1 }
    $plain = @()
    if ($boost -gt 0) { $plain += ('boost: temp rising fast, +{0} rpm' -f $boost) }
    $hl = if ($held -gt $curve -and $holdLeft -gt 0) { $holdLeft } else { 0.0 }
    $down = ($boost -eq 0 -and $fan -gt $settle)
    $t = Get-WhyEta $fan $settle $holdFloor $hl $rampOn $step $every $nextDrop
    if ($down -and $hl -gt 0 -and $t -gt (Get-WhyEta $fan $settle $holdFloor 0.0 $rampOn $step $every $nextDrop)) {
        $plain += ('hysteresis: the curve step stays at {0} rpm (the curve at this temp is {1}) for up to {2} s more (temp within {3} C of the last step)' -f $held, $curve, [int][math]::Ceiling($hl), $holdC) }
    foreach ($e in @($extra)) { if ($e) { $plain += $e } }
    # the room floor or target mode also when the fan already sits on it ($fan = $settle): a hold of the same step changes
    # nothing then, so the floor is named, never the hold (fan 3000, floor 3000, held 3000, curve 2800)
    if ($boost -eq 0 -and $settle -gt $curve -and $fan -ge $settle) {
        $plain += ('the room floor or target mode keeps it at {0} rpm, {1} over the curve' -f $settle, ($settle - $curve)) }
    if ($down -and $rampOn -and $t -gt (Get-WhyEta $fan $settle $holdFloor $hl $false $step $every $nextDrop)) {
        $plain += ('slow ramp-down: easing down from {0} rpm, -{1} rpm every {2} s' -f $fan, $step, $every) }
    if ($down) {
        $eta = [int]([math]::Ceiling($t / $poll) * $poll)
        $to = if ($settle -eq $curve) { 'the curve value' } else { 'the curve value plus the room floor or target mode' }
        $plain += ('{0} -> {1} rpm ({2}) in about {3} s' -f $fan, $settle, $to, $eta)
    }
    if ($plain.Count -eq 0) { $plain += ('fan {0} rpm, curve {1} rpm' -f $fan, $curve) }
    return ($plain -join '; ')
}
$simList = @(); $simIdx = 0
# a sim token is a cpu temp ("74") or a cpu:gpu pair ("74:68"); "-" is a poll with no temp (sensor loss)
if ($sim) {
    $simList = @($SimTemps -split '[,; ]+' | Where-Object { $_ } | ForEach-Object {
        $p = $_ -split ':'
        @{ c = $(if ($p[0] -eq '-') { $null } else { [double]::Parse($p[0], $invC) }); g = $(if ($p.Count -gt 1 -and $p[1] -ne '' -and $p[1] -ne '-') { [double]::Parse($p[1], $invC) } else { $null }) }
    })
}
$simStep = if ($SimStepSec -gt 0) { $SimStepSec } else { [math]::Max(1, [int]$cfg.intervalSec) }
Write-Log ("start pid={0} admin={1} cpu={2} dryRun={3} cpuSource={4} hwinfo={5}" -f $PID,
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator),
    [bool]$cpuHw, [bool]$DryRun, $cpuSourcePref, $hwinfoOn)
Write-Log ("fan backend: {0} ({1})" -f $script:fan.name, $script:fan.why)
Write-Log ("reactive: rpm {0}-{1} fallback {2}; boost={3} (rise >= {4} C, +{5} rpm, {6} s); rampDown={7} ({8} rpm / {9} s); ambient={10} (base {11} C, +{12} rpm/C, every {13} s, {14} {15},{16}); boost gate: avg >= {18} C, rise held 2 polls, a boost under {19} s drops at once{17}" -f
    $minRpm, $maxRpm, $fallbackRpm, $(if ($boostOn) { 'on' } else { 'off' }), $riseC, $boostRpm, $boostHoldSec,
    $(if ($rampOn) { 'on' } else { 'off' }), $rampStep, $rampEvery, $(if ($ambOn) { 'on' } else { 'off' }), $ambBase, $ambPerC, $ambEvery,
    $locName, $locLatQ.ToString($invC), $locLonQ.ToString($invC), $(if ($sim) { ' sim' } else { '' }), $boostMinC, $boostShortSec)

# target mode (config mode "target"; default "curve"): a closed loop on the temp targets. Each poll the error is
# max(cpu - cpuTargetC, gpu - gpuTargetC); above target the loop rpm steps up by targetGainRpmPerC per C (at least 100,
# at most targetMaxStepRpm); below target - targetMarginC it steps down by targetDownStepRpm; inside the margin it holds.
# The curve stays the floor, maxRpm the ceiling; the ramp-down pacing, boost and room floor still apply on top.
$tmode = (([string]$cfg.mode).Trim().ToLower() -eq 'target')
$cpuTargetC = Get-CfgNum 'cpuTargetC' 75
$gpuTargetC = Get-CfgNum 'gpuTargetC' 70
$tgtMargin = [math]::Max(0, (Get-CfgNum 'targetMarginC' 3))
$tgtGain = [math]::Max(0, (Get-CfgNum 'targetGainRpmPerC' 100))
$tgtMaxStep = [int][math]::Max(100, (Get-CfgNum 'targetMaxStepRpm' 400))
$tgtDownStep = [int][math]::Max(100, (Get-CfgNum 'targetDownStepRpm' 100))
# rate limit of the down steps (hysteresis is the margin band; anti-windup: the loop rpm is clamped to curve..maxRpm
# every poll and never steps up while the temp is falling, so no error piles up while the fan sits at a bound)
$tgtDownEvery = [math]::Max(3.0, [math]::Min(120.0, [double](Get-CfgNum 'targetDownEverySec' 15)))
$script:tgtPrevErr = $null; $script:tgtDownAt = [datetime]::MinValue
Write-Log ("mode: {0}{1}; ambient floor uses the indoor estimate (room {2} C, the outdoor temp moves it x{3} of the gap, up to {4} C)" -f $(if ($tmode) { 'target' } else { 'curve' }),
    $(if ($tmode) { " (cpu {0} C, gpu {1} C, margin {2} C, +{3} rpm/C up to +{4} while above and rising, -{5} rpm every {6} s below by the margin; the curve is the floor)" -f $cpuTargetC, $gpuTargetC, $tgtMargin, $tgtGain, $tgtMaxStep, $tgtDownStep, $tgtDownEvery } else { '' }),
    $indoorSetC, $outNudge, $outNudgeMaxC)

# -Calibrate: the fan from maxRpm down to minRpm of the backend in 5 levels, each held calibrateHoldSec (default 60 s),
# the steady max(cpu, gpu) temp logged per level. A temp at or above calibrateMaxC (default 90) aborts at once; the fan
# goes back to auto (onExit) on abort, on finish and on any error. Sensor loss: calibrateNullMax (default 3) reads in a
# row with no CPU and no GPU temp abort the same way (exit 3). Under -SimTemps one simulated temp per level ("-" = none).
if ($Calibrate) {
    $capC = Get-CfgNum 'calibrateMaxC' 90
    $nullMax = [math]::Max(1, [int](Get-CfgNum 'calibrateNullMax' 3)); $nullRun = 0
    $holdSec = [math]::Max(5, (Get-CfgNum 'calibrateHoldSec' 60))
    $levels = @(); for ($i = 0; $i -le 4; $i++) { $levels += Get-ValidRpm ($script:fanMax - ($script:fanMax - $script:fanMin) * $i / 4.0) }
    Write-Log ("calibrate: backend {0}, levels {1} rpm, hold {2} s, safety cap {3} C" -f $script:fan.name, ($levels -join ','), $holdSec, $capC)
    if ($script:fan.name -eq 'none') { Write-Log 'calibrate: monitor-only (no writable fan), nothing to calibrate'; exit 2 }
    $res = @(); $abort = $null; $calIdx = 0
    try {
        foreach ($lv in $levels) {
            Set-FanRpm $lv $true
            $end = (Get-Now).AddSeconds($holdSec); $last = $null
            do {
                $tt = $null; $read = $true
                if ($sim) {
                    if ($calIdx -lt $simList.Count) { $s0 = $simList[$calIdx]; $tt = (@($s0.c, $s0.g) | Where-Object { $null -ne $_ } | Measure-Object -Maximum).Maximum; $calIdx++ }
                    else { $read = $false }
                    $script:simNow = $script:simNow.AddSeconds($holdSec)
                } else {
                    Start-Sleep -Seconds ([math]::Max(1, [int]$cfg.intervalSec))
                    $c1 = Get-CpuTemp; $g1 = if ($null -ne $script:gpuFromLog) { $script:gpuFromLog } else { Get-GpuTemp }
                    $tt = (@($c1, $g1) | Where-Object { $null -ne $_ } | Measure-Object -Maximum).Maximum
                }
                if ($read -and $null -eq $tt) {
                    $nullRun++
                    Write-Log ("calibrate: no temp at {0} rpm ({1} of {2} in a row)" -f $lv, $nullRun, $nullMax)
                    if ($nullRun -ge $nullMax) { $abort = "sensor loss: no temp in $nullRun reads in a row at $lv rpm"; break }
                } elseif ($null -ne $tt) { $nullRun = 0 }
                if ($null -ne $tt -and [double]$tt -ge $capC) { $abort = "temp $tt C at $lv rpm reached the safety cap $capC C"; break }
                if ($null -ne $tt) { $last = [double]$tt }
            } while (-not $sim -and (Get-Now) -lt $end)
            if ($abort -or ($sim -and $calIdx -ge $simList.Count -and $null -eq $last)) { break }
            if ($null -ne $last) { $res += , @($lv, $last); Write-Log ("calibrate: {0} rpm -> steady {1:N1} C" -f $lv, $last) }
        }
    } catch { $abort = "error: $($_.Exception.Message)" }
    finally {
        if ($abort) { Write-Log "calibrate: ABORT, $abort" }
        if ($DryRun) { Write-Log ("calibrate: dry-run: would restore auto (fan backend {0})" -f $script:fan.name) }
        else { try { Restore-FanOnExit; Write-Log 'calibrate: restored auto' } catch { Write-Log "calibrate: fan restore failed: $($_.Exception.Message)" } }
        if ($lhm) { try { $lhm.Close() } catch {} }
        if ($mutex) { try { $mutex.ReleaseMutex() } catch {} }
    }
    if ($abort) { exit 3 }
    Write-Log ("calibrate: done, {0} level(s): {1}" -f $res.Count, (($res | ForEach-Object { '{0} rpm = {1:N1} C' -f $_[0], $_[1] }) -join '; '))
    exit 0
}

try {
    while ($true) {
        if ($sim) {
            if ($simIdx -ge $simList.Count) { break }
            if ($simIdx -gt 0) { $script:simNow = $script:simNow.AddSeconds($simStep) }
        } else {
            try { Invoke-ThrottleStopPrune } catch { Write-Log "throttlestop prune failed: $($_.Exception.Message)" }   # start, then once per day
        }
        try {
            if ($sim) { $cpu = $simList[$simIdx].c; $gpu = $simList[$simIdx].g; $simIdx++ }
            else {
                if ($hwinfoOn -and $loop % 20 -eq 0 -and -not $Once -and -not $DryRun) { try { Start-HwInfo } catch { Write-Log "HWiNFO start failed: $($_.Exception.Message)" } }
                $cpu = Get-CpuTemp
                Write-CpuSource
                Write-CpuSensor
                $gpu = if ($null -ne $script:gpuFromLog) { $script:gpuFromLog } else { Get-GpuTemp }
                if ($null -eq $cpu -and -not $warnedCpu -and $loop -ge 10) { Write-Log ('CPU temp unreadable (ThrottleStop log, HWiNFO and LHM all failed or off){0}; using GPU only' -f $(if (-not $script:pawnIo) { '; the PawnIO driver is missing' } else { '' })); $warnedCpu = $true }
                if ($null -ne $cpu -and $warnedCpu) { Write-Log "CPU temp back: $cpu"; $warnedCpu = $false }
                Invoke-CpuWatch $cpu $script:cpuLoad
            }
            $temps = @($cpu, $gpu) | Where-Object { $null -ne $_ }
            if ($temps.Count -eq 0) { throw 'no temperature readable' }
            $tmax = ($temps | Measure-Object -Maximum).Maximum
            $samples.Add($tmax); while ($samples.Count -gt [int]$cfg.avgSamples) { $samples.RemoveAt(0) }
            $tavg = ($samples | Measure-Object -Average).Average
            $now = Get-Now
            try { Update-Ambient } catch { Write-Log "ambient error: $($_.Exception.Message)" }

            # 1 curve target, hysteresis on the way down (own state: boost, floor and ramp never move the band)
            $up = Get-CurveRpm $tavg
            $down = Get-CurveRpm ($tavg + [double]$cfg.hysteresisC)
            if ($curveT -eq 0 -or $up -ge $curveT) { $curveT = $up; $script:hystSince = $null }
            else {
                # below the last step: the band holds it at most hysteresisHoldSec, then the curve value is followed
                if ($null -eq $script:hystSince) { $script:hystSince = $now }
                if (($now - $script:hystSince).TotalSeconds -ge $hystHoldSec) { $curveT = $up }
                elseif ($down -lt $curveT) { $curveT = $down }
            }
            # 2 ambient floor = effective minRpm
            $af = Get-AmbientFloor $now
            # 3 rise boost on the raw max temp (not the average)
            $rise = if ($null -ne $prevRaw) { [double]$tmax - [double]$prevRaw } else { 0.0 }
            # v1.0.1: the rise holds for 2 consecutive polls (the previous poll and this one both >= riseC above the temp
            # 2 polls back, so +3 then -3 jitter never boosts) and the CPU is warm (avg >= boostMinC)
            $held = ($null -ne $prevRaw2 -and ([double]$prevRaw - [double]$prevRaw2) -ge $riseC -and ([double]$tmax - [double]$prevRaw2) -ge $riseC)
            $prevRaw2 = $prevRaw; $prevRaw = $tmax
            if ($boostOn -and $held -and $tavg -ge $boostMinC) {
                if ($now -ge $boostUntil) { $boostFrom = $now }
                $boostUntil = $now.AddSeconds($boostHoldSec)
            }
            $boost = if ($boostOn -and $now -lt $boostUntil) { $boostRpm } else { 0 }
            # a boost that lasted under boostShortSec drops its +rpm at once when it ends (no ramp-down sawtooth after it)
            if ($boost -eq 0 -and $prevBoost -gt 0 -and ($boostUntil - $boostFrom).TotalSeconds -lt $boostShortSec) { $boostDrop = $prevBoost }
            $prevBoost = $boost
            # 3b target mode: the loop rpm steps toward holding the temp targets; the curve stays the floor
            $base = $curveT; $tgtNote = ''
            if ($tmode) {
                $errs = @()
                if ($null -ne $cpu) { $errs += ([double]$cpu - $cpuTargetC) }
                if ($null -ne $gpu) { $errs += ([double]$gpu - $gpuTargetC) }
                if ($errs.Count -gt 0) {
                    $err = [double](($errs | Measure-Object -Maximum).Maximum)
                    if ($loopRpm -eq 0) { $loopRpm = $curveT }
                    $step = 0; $act = 'hold'
                    $rising = ($null -eq $script:tgtPrevErr -or $err -ge $script:tgtPrevErr)
                    if ($err -gt 0 -and $rising) {
                        if ($loopRpm -ge $maxRpm) { $act = 'at max' }
                        else { $step = [int][math]::Min($tgtMaxStep, [math]::Max(100, [math]::Ceiling($err * $tgtGain / 100.0) * 100)); $act = 'above and rising' }
                    }
                    elseif ($err -gt 0) { $act = 'above, falling: hold' }
                    elseif ($err -lt -$tgtMargin) {
                        if ($loopRpm -le $curveT) { $act = 'at curve' }
                        elseif (($now - $script:tgtDownAt).TotalSeconds -ge $tgtDownEvery) { $step = -$tgtDownStep; $script:tgtDownAt = $now; $act = 'below by the margin' }
                        else { $act = 'below: wait' }
                    }
                    else { $act = 'inside the margin: hold' }
                    $script:tgtPrevErr = $err
                    $loopRpm = [int][math]::Max($curveT, [math]::Min($maxRpm, $loopRpm + $step))
                    $base = $loopRpm
                    $tgtNote = ' mode=target cpuTarget={0} gpuTarget={1} err={2} step={3} ({5}) loop={4}' -f $cpuTargetC, $gpuTargetC, $err.ToString('+0.0;-0.0;0.0', $invC), $step.ToString('+0;-0;0', $invC), $loopRpm, $act
                } else { $tgtNote = ' mode=target (no temp read: curve only)' }
            }
            $want = [int][math]::Min($maxRpm, [math]::Max($base, $af.floor) + $boost)
            # 4 ramp: up immediate, down at most rampStep per rampEvery since the last change
            $ramp = 'none'
            if ($current -eq 0 -or $want -ge $current) { $target = $want; if ($current -ne 0 -and $want -gt $current) { $ramp = 'up' } }
            elseif (-not $rampOn) { $target = $want; $ramp = 'down direct' }
            elseif ($boostDrop -gt 0) { $target = [int][math]::Max($want, $current - $boostDrop); $ramp = 'down -{0} (short boost)' -f ($current - $target) }
            elseif (($now - $lastChangeAt).TotalSeconds -ge $rampEvery) { $target = [int][math]::Max($want, $current - $rampStep); $ramp = 'down -{0}' -f ($current - $target) }
            else { $target = $current; $ramp = 'hold {0:N0}s' -f ($rampEvery - ($now - $lastChangeAt).TotalSeconds) }
            $boostDrop = 0
            $why = 'curve={0} boost=+{1} (rise {2:N1}C{3}) ambient={4} floor={5} ramp={6} final={7}' -f $curveT, $boost, $rise,
                $(if ($boost -gt 0) { ' until ' + $boostUntil.ToString('HH:mm:ss') } else { '' }), $af.note, $af.floor, $ramp, $target
            $sig = '{0}|{1}|{2}|{3}|{4}' -f $curveT, $boost, $af.floor, $want, $target

            $why += $tgtNote
            # the plain "why" when the fan differs from the curve value at this temp (the app shows it under the chart).
            # Ramp-down bound: once temps are steady below, the fan reaches the curve value at the temp ($up) within
            # hysteresisHoldSec + (ceil((rpm - curve) / rampDownStep) + 1) * rampDownEverySec + intervalSec (README).
            if ($target -ne $up) {
                $extra = @()
                if ($tmode -and $base -gt $curveT) { $extra += ('target mode: +{0} rpm over the curve to hold CPU {1} C / GPU {2} C ({3})' -f ($base - $curveT), $cpuTargetC, $gpuTargetC, $act) }
                # named when the floor lifts the fan over the curve value, also when it equals the held step ($base)
                if ($af.floor -gt $minRpm -and $af.floor -ge $base -and $af.floor -gt $up) { $extra += ('+{0} rpm: room is warm' -f ($af.floor - $minRpm)) }
                $holdLeft = if ($curveT -gt $up -and $null -ne $script:hystSince) { [math]::Max(0.0, $hystHoldSec - ($now - $script:hystSince).TotalSeconds) } else { 0.0 }
                $holdFloor = [int][math]::Min($maxRpm, [math]::Max($base, $af.floor))
                $settle = [int][math]::Min($maxRpm, [math]::Max($up + [math]::Max(0, $base - $curveT), $af.floor))
                # this poll's change resets the ramp-down clock (lastChangeAt = now below)
                $nextDrop = if ($target -ne $current) { [double]$rampEvery } else { [math]::Max(0.0, $rampEvery - ($now - $lastChangeAt).TotalSeconds) }
                $plainWhy = Get-WhyPlain -fan $target -curve $up -held $curveT -holdLeft $holdLeft -holdC ([string]$cfg.hysteresisC) -boost $boost -extra $extra `
                    -holdFloor $holdFloor -settle $settle -rampOn ([bool]$rampOn) -step $rampStep -every $rampEvery -nextDrop $nextDrop -poll (Get-CfgNum 'intervalSec' 3)
                if ($plainWhy) { $why += ' why="' + $plainWhy + '"' }
                # the same poll's numbers for the app's caption (it recomputes from the chart's actual and curve rpm), invariant
                $why += (' whyv="held={0} left={1} hfloor={2} settle={3} up={4} step={5} every={6} next={7} poll={8} ramp={9} boost={10} hc={11}"' -f $curveT,
                    ([math]::Round($holdLeft, 1)).ToString($invC), $holdFloor, $settle, $up, $rampStep, ([double]$rampEvery).ToString($invC),
                    ([math]::Round($nextDrop, 1)).ToString($invC), ([double](Get-CfgNum 'intervalSec' 3)).ToString($invC),
                    $(if ($rampOn) { 'on' } else { 'off' }), $boost, ([string]$cfg.hysteresisC).Trim())
            }
            $verify = ($loop % [int]$cfg.verifyEveryLoops -eq 0)
            $reassert = $false
            if ($script:fan.name -eq 'none') {
                $why += ' monitor-only'
                # auto: look again for a writable fan now and then (a driver or razer-cli may come up after logon)
                if ($backendPref -eq 'auto' -and $loop % 100 -eq 99) {
                    Select-FanBackend
                    if ($script:fan.name -ne 'none') { Write-Log ("fan backend: {0} ({1})" -f $script:fan.name, $script:fan.why) }
                }
            }
            if ($verify -and -not $DryRun) {
                if (-not (Test-FanState $current)) { $reassert = $true }
            }
            # the fan rpm read back (lhm and monitor-only: LibreHardwareMonitor fan sensors), "-" when none reads
            $fanTok = ''
            if ($script:fan.name -in @('none', 'lhm')) { $fr = Read-FanRpm; $fanTok = ' fan=' + $(if ($null -ne $fr) { "$fr" } else { '-' }) }
            if ($script:fan.name -eq 'none') {
                # monitor-only: nothing is written, so the line names the curve target, never "-> N rpm"
                if ($target -ne $current -or $Once -or $sig -ne $lastSig) {
                    Write-Log ("cpu={0} gpu={1} avg={2:N1} target={3} monitor-only{4} | {5}" -f $cpu, $gpu, $tavg, $target, $fanTok, $why)
                }
                if ($target -ne $current) { $lastChangeAt = $now }
                $current = $target
            } elseif ($target -ne $current -or $reassert) {
                Set-FanRpm $target $reassert
                Write-Log ("cpu={0} gpu={1} avg={2:N1} -> {3} rpm{4}{5} | {6}" -f $cpu, $gpu, $tavg, $target, $fanTok, $(if ($reassert -and $target -eq $current) { ' (re-assert)' } else { '' }), $why)
                if ($target -ne $current) { $lastChangeAt = $now }
                $current = $target
            } elseif ($Once -or $sim -or $sig -ne $lastSig) {
                Write-Log ("cpu={0} gpu={1} avg={2:N1} target={3} unchanged{4} | {5}" -f $cpu, $gpu, $tavg, $target, $fanTok, $why)
            }
            $lastSig = $sig
            $failStreak = 0
        } catch {
            $failStreak++
            Write-Log "error: $($_.Exception.Message)"
            if ($failStreak -ge 3 -and -not $DryRun -and $script:fan.name -ne 'none') {
                try { Set-FanRpm $fallbackRpm $true; $current = $fallbackRpm; $lastChangeAt = Get-Now; Write-Log "fallback $fallbackRpm rpm" } catch {}
            }
        }
        $loop++
        if ($Once) { break }
        if (-not $sim) { Start-Sleep -Seconds ([int]$cfg.intervalSec) }
    }
} finally {
    if (-not $Once -and -not $DryRun) {
        try { Restore-FanOnExit } catch { Write-Log "exit: fan restore failed: $($_.Exception.Message)" }
    }
    if ($lhm) { try { $lhm.Close() } catch {} }
    if ($mutex) { try { $mutex.ReleaseMutex() } catch {} }
}
