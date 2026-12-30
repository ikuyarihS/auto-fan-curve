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
param([switch]$Once, [switch]$DryRun, [string]$Config = '', [switch]$AmbientOnce, [string]$SimTemps = '', [int]$SimStepSec = 0, [string]$SimAmbientC = '', [switch]$Generate, [switch]$Calibrate, [switch]$RestoreAuto, [switch]$Help, [string]$SimHeaders = '', [switch]$ListProfiles, [string]$SimLoad = '')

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
  -SimHeaders <json>     test mode: mocked board fan headers and temps per poll (per-header control, no hardware);
                         with -Config the status and profile files are written next to that copy
  -ListProfiles          print the profiles (built-ins merged with fan-curve.json "profiles"), the auto rules, the hard
                         ceiling and the learning switch as JSON, then exit 0 (reads no sensor, writes nothing)
  -SimLoad <json>        test mode: per poll "load" (processes, gpuLoad) for auto switching and "control" edits of
                         fan-curve.json's sibling fan-control.json (a -SimHeaders fixture may carry the same keys)
  -Help                  this list
Config keys: app/README.md, section "Driving it from Claude Code / scripts".
Per-header control (desktop boards): fan-curve.json "headers" (hot reload), hardware.json (detected), fan-status.json (live);
  HOW-TO-TUNE.md, section "Per-header control".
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
# -SimHeaders with no -SimTemps: the fixture's cpu and gpu per poll are the simulated temps
if ($SimHeaders -and $SimTemps -eq '') {
    $sh0 = Get-Content -LiteralPath $SimHeaders -Raw | ConvertFrom-Json
    $SimTemps = (@($sh0.temps) | ForEach-Object { '{0}:{1}' -f $(if ($null -ne $_.cpu) { ([double]$_.cpu).ToString([System.Globalization.CultureInfo]::InvariantCulture) } else { '-' }), $(if ($null -ne $_.gpu) { ([double]$_.gpu).ToString([System.Globalization.CultureInfo]::InvariantCulture) } else { '-' }) }) -join ','
    if ($SimTemps -eq '') { $SimTemps = '-' }
}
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

# v1.2.0: the line is appended through a shared handle (a reader that opened the log without write sharing no longer
# drops it silently); 3 tries 50 ms apart, then the line is counted as dropped and the next line that gets through first
# says how many were lost and since when (1.1.1 lost 20 minutes of lines with no trace: Add-Content's failure was swallowed)
$script:logDropped = 0; $script:logDropAt = ''; $script:logDropWhy = ''
function Write-Log([string]$msg) {
    $line = '{0} {1}' -f ((Get-Now).ToString('yyyy-MM-dd HH:mm:ss')), $msg
    Write-Output $line
    if ($ListProfiles) { return }
    for ($try = 0; $try -lt 3; $try++) {
        try {
            if ((Test-Path -LiteralPath $logPath) -and (Get-Item -LiteralPath $logPath).Length -gt 1MB) { Move-Item -LiteralPath $logPath -Destination "$logPath.1" -Force }
            $txt = $line + "`r`n"
            if ($script:logDropped -gt 0) { $txt = ('{0} log: {1} line(s) could not be written since {2} ({3})' -f ((Get-Now).ToString('yyyy-MM-dd HH:mm:ss')), $script:logDropped, $script:logDropAt, $script:logDropWhy) + "`r`n" + $txt }
            $fs = New-Object System.IO.FileStream($logPath, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete))
            try { $b = (New-Object System.Text.UTF8Encoding($false)).GetBytes($txt); $fs.Write($b, 0, $b.Length) } finally { $fs.Dispose() }
            $script:logDropped = 0
            return
        } catch { $err = $_.Exception.Message; Start-Sleep -Milliseconds 50 }
    }
    if ($script:logDropped -eq 0) { $script:logDropAt = (Get-Now).ToString('HH:mm:ss'); $script:logDropWhy = $err }
    $script:logDropped++
}

# Single instance (skip for -Once so a test can run beside the service).
$mutex = $null
if (-not $Once -and -not $sim -and -not $AmbientOnce -and -not $ListProfiles) {
    $created = $false
    # env FANCURVE_TEST_MUTEX=<name>: tests use their own lock, never the live task's
    $mutexName = if ($env:FANCURVE_TEST_MUTEX) { 'Global\FanCurveTest-' + $env:FANCURVE_TEST_MUTEX } else { 'Global\RazerFanCurve' }
    $mutex = New-Object System.Threading.Mutex($true, $mutexName, [ref]$created)
    # the loop (a second task start) exits 0; a one-shot -Calibrate or -RestoreAuto did not do its job: exit 4
    if (-not $created) { Write-Log 'another instance runs; exit'; $mutex = $null; if ($Calibrate -or $RestoreAuto) { exit 4 }; exit 0 }
}

# ---- razer-cli (razer backend) ----
# razer-cli: config razerCli, else razer-cli.exe next to this script (or in razer-ctl\), else on PATH
# v1.2.5: a program this script starts runs in its own Windows job object, which ends it with everything it started when
# the script lets go of the job or ends itself, also by a forced end (Stop-ScheduledTask). The calls are built without
# Add-Type, which would start a compiler. The job is made before the program starts and joined right after, so a program
# that starts another at once has no time to do it outside. $null (no job: another PowerShell) = the program is ended by id
$script:jobApi = $null
function New-KillJob {
    try {
        if (-not $script:jobApi) {
            $mb = [AppDomain]::CurrentDomain.DefineDynamicAssembly((New-Object System.Reflection.AssemblyName 'FanCurveJob'), [System.Reflection.Emit.AssemblyBuilderAccess]::Run).DefineDynamicModule('m')
            $tb = $mb.DefineType('FanCurveJobApi', 'Public, Class'); $at = [System.Reflection.MethodAttributes]'Public, Static, PinvokeImpl'
            foreach ($d in @(@('CreateJobObjectW', [IntPtr], @([IntPtr], [IntPtr])), @('SetInformationJobObject', [bool], @([IntPtr], [int], [byte[]], [int])), @('AssignProcessToJobObject', [bool], @([IntPtr], [IntPtr])), @('CloseHandle', [bool], @([IntPtr])))) {
                $tb.DefinePInvokeMethod($d[0], 'kernel32.dll', $at, [System.Reflection.CallingConventions]::Standard, $d[1], [Type[]]$d[2], [System.Runtime.InteropServices.CallingConvention]::Winapi, [System.Runtime.InteropServices.CharSet]::Unicode).SetImplementationFlags('PreserveSig')
            }
            $script:jobApi = $tb.CreateType()
            [void]$script:jobApi::AssignProcessToJobObject([IntPtr]::Zero, [IntPtr]::Zero)   # looked up now, not after a start
        }
        $j = $script:jobApi::CreateJobObjectW([IntPtr]::Zero, [IntPtr]::Zero)
        if ($j -eq [IntPtr]::Zero) { return $null }
        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION with LimitFlags (offset 16) = kill on close
        $b = New-Object byte[] $(if ([IntPtr]::Size -eq 8) { 144 } else { 112 }); $b[17] = 0x20
        if ($script:jobApi::SetInformationJobObject($j, 9, $b, $b.Length)) { return $j }
        [void]$script:jobApi::CloseHandle($j)
    } catch {}
    return $null
}
function Close-KillJob($job, $proc) {
    if ($null -ne $job) { [void]$script:jobApi::CloseHandle($job) }
    if ($proc) { try { if (-not $proc.WaitForExit($(if ($null -ne $job) { 2000 } else { 0 }))) { $proc.Kill() } } catch {} }
}
# runs a program and waits at most $ms: @{ code; out; err }, or $null when it did not answer and was ended
function Invoke-Program([string]$file, [string]$line, [int]$ms) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo($file, $line)
    if ($file -like '*.ps1') { $psi.FileName = 'powershell.exe'; $psi.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "{0}" {1}' -f $file, $line }
    $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $job = New-KillJob
    try { $p = [System.Diagnostics.Process]::Start($psi) } catch { Close-KillJob $job $null; throw }
    try {
        if ($null -ne $job) { [void]$script:jobApi::AssignProcessToJobObject($job, $p.Handle) }
        $so = $p.StandardOutput.ReadToEndAsync(); $se = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit($ms)) { return $null }
        $code = $p.ExitCode
        [void][System.Threading.Tasks.Task]::WaitAll([System.Threading.Tasks.Task[]]@($so, $se), 2000)
        return @{ code = $code; out = $(if ($so.IsCompleted) { $so.Result } else { '' }); err = $(if ($se.IsCompleted) { $se.Result } else { '' }) }
    } finally { Close-KillJob $job $p; $p.StandardOutput.Dispose(); $p.StandardError.Dispose(); $p.Dispose() }
}
# the pause (s) before a program that did not answer $n times in a row is started again: 5, 10, 20, 40, at most 60
function Get-HungWait([int]$n) { return [math]::Min(60, 5 * [math]::Pow(2, [math]::Min(10, $n - 1))) }
$script:razerCliPath = $null
function Resolve-RazerCli {
    foreach ($p in @([string]$cfg.razerCli, (Join-Path $here 'razer-cli.exe'), (Join-Path $here 'razer-ctl\razer-cli.exe'))) {
        if ($p -and (Test-Path -LiteralPath $p)) { return $p }
    }
    $g = Get-Command 'razer-cli.exe' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($g) { return $g.Source }
    return $null
}
# v1.2.5: a razer-cli that does not answer in razerWaitMs is ended (it used to stop the fan loop for good); the next try
# waits 5, 10, 20, 40, at most 60 s. $Now (the restore on exit) never waits for that. $Safety (a write that makes the fan
# faster: the hard ceiling, the fallback, a rising curve) does not either: inside the pause it is tried at every poll, one
# program at a time, ended after razerSafetyMs; it leaves the pause as it is, so a slow razer-cli still gets its full limit
$script:razerWaitMs = 10000; $script:razerSafetyMs = 3000; $script:razerHung = 0; $script:razerNextAt = [datetime]::MinValue; $script:razerSafetyHung = $false
function Invoke-Razer([string[]]$cliArgs, [switch]$Now, [switch]$Safety) {
    $paused = (Get-Date) -lt $script:razerNextAt; $short = ($paused -and $Safety -and -not $Now)
    if ($paused -and -not $Now -and -not $Safety) { throw ('razer-cli did not answer ({0} time(s) in a row): next try at {1:HH:mm:ss}' -f $script:razerHung, $script:razerNextAt) }
    # a configured USB pid picks that device (manual -p); without one razer-cli detects the device itself (auto)
    # (@() again: a one-item array comes out of the if as a plain string, and 'auto' + the arguments was one word, 'autofan rpm')
    $sel = @(if ($cfg.pid) { @('manual', '-p', [string]$cfg.pid) } else { @('auto') })
    $line = (@($sel + $cliArgs) | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
    $ms = $(if ($short) { [math]::Min([int]$script:razerWaitMs, [int]$script:razerSafetyMs) } else { $script:razerWaitMs })
    $r = Invoke-Program $script:razerCliPath $line $ms
    if ($null -eq $r) {
        if ($Safety) { $script:razerSafetyHung = $true }
        if ($short) { throw ('razer-cli {0} did not answer in {1:0.#} s and was ended; a faster fan does not wait: tried again at the next poll' -f ($cliArgs -join ' '), ($ms / 1000)) }
        $script:razerHung++; $wait = Get-HungWait $script:razerHung; $script:razerNextAt = (Get-Date).AddSeconds($wait)
        throw ('razer-cli {0} did not answer in {1:N0} s and was ended; next try in {2:N0} s' -f ($cliArgs -join ' '), ($script:razerWaitMs / 1000), $wait)
    }
    $script:razerHung = 0; $script:razerNextAt = [datetime]::MinValue
    if ($r.code -ne 0) { throw "razer-cli $($cliArgs -join ' ') exit $($r.code)" }
    return $r.out + $r.err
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
    # v1.1.0: a header the config names a pump, or an earlier run detected as one (hardware.json), is never written
    $kp = @(Get-KnownPumps); if ($kp -contains '*' -or $kp -contains $name -or $kp -contains ('{0}/{1}' -f [string]$hw.Name, $name)) { return $false }
    # and a header the last detection found empty (0 rpm) is never written either (-RestoreAuto, -Calibrate)
    # (-Calibrate only: -RestoreAuto must reach every header a per-header run may have written, and a header empty at
    # one start can be written later in that run once it spins, so the restore set never drops an empty header)
    if ($Calibrate) { $ke = @(Get-KnownEmpty); if ($ke -contains '*' -or $ke -contains $name) { return $false } }
    if ([string]$hw.HardwareType -notin @('Motherboard', 'SuperIO', 'EmbeddedController')) { return $false }
    $allow = @($cfg.lhmControls | Where-Object { $_ } | ForEach-Object { [string]$_ })
    if ($allow.Count -gt 0 -and $name -notin $allow) { return $false }
    return $true
}
# measured fan rpm from LibreHardwareMonitor fan sensors (pumps left out), $null when none reads; only reads, never writes
function Read-FanRpm {
    # v1.1.0: per-header mode reads its own headers (pumps left out, by name, role or rpm signature)
    if ($script:perHeader) {
        $v = @($script:hdrs | Where-Object { -not $_.pump -and $null -ne $_.rpm -and $_.rpm -gt 0 } | ForEach-Object { [double]$_.rpm })
        if ($v.Count -eq 0) { return $null }
        return [int][math]::Round(($v | Measure-Object -Maximum).Maximum)
    }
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
# v1.2.5: fanLow = the lowest rpm the fan may be at now (0 = not known): the rpm of the last write that went through, or of a
# later one that failed (a razer-cli that hung may have set it first). A write over it makes the fan faster: a safety write
$script:fanLow = 0
# $Now (the restore on exit): no wait for the pause of a razer-cli that hung before, whatever the speed
function Set-FanRpm([int]$rpm, [bool]$ensureManual, [switch]$Now) {
    $rpm = Get-ValidRpm $rpm
    $faster = ([bool]$script:ceil -or $rpm -gt $script:fanLow); $script:fanLow = [math]::Min([int]$script:fanLow, $rpm)
    if ($DryRun) { Write-Log "dry-run: would set $rpm rpm"; $script:fanLow = $rpm; return }
    switch ($script:fan.name) {
        'razer' {
            if ($ensureManual) { Invoke-Razer @('fan', 'manual') -Safety:$faster -Now:$Now | Out-Null }
            Invoke-Razer @('fan', 'rpm', "$rpm") -Safety:$faster -Now:$Now | Out-Null
        }
        'lhm' {
            # v1.1.0: in per-header mode each header has its own curve (Invoke-Headers); -Calibrate still steps them together
            if ($script:perHeader -and -not $Calibrate) { $script:fanLow = $rpm; return }
            # each control on its own: one that refuses never keeps the others from theirs
            $p = Get-LhmPct $rpm; $bad = @(); foreach ($c in $script:lhmControls) { try { $c.Control.SetSoftware([single]$p) } catch { $bad += ('{0}: {1}' -f $c.Name, $_.Exception.Message) } }
            if ($bad.Count -gt 0) { throw ('fan write failed: ' + ($bad -join '; ')) }
        }
        default { }   # monitor-only: the fan is never written
    }
    $script:fanLow = $rpm
}
# v1.2.5: write the fan again? Yes when a verify poll reads another state, and when a write that failed may have left it under
# $have. A state that cannot be read never stops a write that keeps or makes the fan faster ($want over $have, the ceiling).
# Read in another state, or not read under the ceiling, the fan may be at any speed (fanLow 0): when that write fails too, it
# is tried again at every poll, not at the next verify poll
function Test-Reassert([bool]$verify, [int]$have, [int]$want) {
    $under = ($have -gt 0 -and $script:fanLow -lt (Get-ValidRpm $have))
    if (-not $verify -or $DryRun -or $script:fan.name -eq 'none') { return [bool]($under -and -not $DryRun) }
    try { if (-not (Test-FanState $have)) { $script:fanLow = 0; return $true }; return [bool]$under }
    catch { if ($script:ceil) { $script:fanLow = 0 }; if ($script:ceil -or $under -or $want -gt $have) { return $true }; throw }
}
function Test-FanState([int]$want) {
    # true when the fan is under our control at $want; false makes the loop re-assert
    switch ($script:fan.name) {
        'razer' { $st = Get-FanState; return [bool]($st.manual -and @($st.rpm | Where-Object { $_ -ne $want }).Count -eq 0) }
        'lhm' {
            if ($script:perHeader -and -not $Calibrate) { return $true }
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
    # v1.1.0 per-header mode: every written header back to the board default (onExit fallback too: one rpm means nothing per header)
    if ($script:perHeader -and -not $Calibrate -and $script:fan.name -eq 'lhm') { Restore-HeadersOnExit 'lhm, per header'; return }
    if ($mode -ne 'fallback' -and $script:fan.hasAuto) {
        if ($script:fan.name -eq 'razer') { Invoke-Razer @('fan', 'auto') -Now | Out-Null }
        else {
            $bad = @(); foreach ($c in $script:lhmControls) { try { $c.Control.SetDefault() } catch { $bad += ('{0}: {1}' -f $c.Name, $_.Exception.Message) } }
            if ($bad.Count -gt 0) { throw ('board default refused: ' + ($bad -join '; ')) }
        }
        Write-Log "exit: fan back to auto ($($script:fan.name))"
        return
    }
    Set-FanRpm $fallbackRpm $false -Now; Write-Log "exit: set $fallbackRpm rpm"
}
# LibreHardwareMonitorLib.dll: config lhmDll, else next to this script (or in lhm\)
function Resolve-LhmDll {
    foreach ($p in @([string]$cfg.lhmDll, (Join-Path $here 'LibreHardwareMonitorLib.dll'), (Join-Path $here 'lhm\LibreHardwareMonitorLib.dll'))) {
        if ($p -and (Test-Path -LiteralPath $p)) { return $p }
    }
    return $null
}

# ---- per-header control (v1.1.0) ----
# Desktop boards (lhm backend): every fan header gets its own curve, temp source and limits from config "headers"
# (an array; HOW-TO-TUNE.md "Per-header control"). A header is matched by "match" (the LHM name, e.g. "CPU Optional Fan",
# or "<chip>/<name>"), and has role (radiator | case | pump | empty | ignore), enabled, source ("cpu", "gpu", "board",
# any key of the temps list in fan-status.json, or an array of keys = the max of them), curve [[temp C, percent], ...],
# minPct, maxPct, hysteresisC, emaAlpha (smoothing: weight of the new reading, 0.05..1) and stepDownPct (most percent
# per poll on the way down). The script never writes a pump: a header is a pump by name (pump|aio|liquid|coolant|
# cooler|water), by explicit role "pump", by an earlier detection (hardware.json), or by its rpm signature (at or above
# pumpRpmMin, default 2500, while every other spinning header is at or below fanRpmMax, default 1800, read while the
# script does not drive it); once a pump, read-only for the rest of the run and, written to hardware.json at once,
# from every later start on, whatever the config says (only deleting its hardware.json entry releases it). A header that
# never spun (0 rpm) is empty and never written; a header is first written only after its rpm was seen below
# pumpRpmMin. Exit (and an error streak) puts every written header back to the board default (SetDefault).
# On start the script writes hardware.json (the detected headers, roles and temps) next to the config, adds a
# generated "headers" array to fan-curve.json when it has none, and every poll writes fan-status.json (per header:
# name, role, rpm, percent set, source temp, mode). Edits of "headers" in fan-curve.json are read again within one poll
# (hot reload, no restart), all or nothing (Get-HeaderErrors); pumpRpmMin / fanRpmMax only tighten within a run.
$script:hdrPumpRpmMin = 2500.0; $script:hdrFanRpmMax = 1800.0
function Get-HdrNum($o, [string]$name, [double]$def, [double]$lo, [double]$hi) {
    $v = $def
    if ($null -ne $o -and $null -ne $o.$name) { try { $v = [double]$o.$name } catch { $v = $def } }
    if ([double]::IsNaN($v)) { $v = $def }
    return [double][math]::Max($lo, [math]::Min($hi, $v))
}
# -Tighten (hot reload): pump protection only ever tightens within a run: pumpRpmMin may only go down and fanRpmMax
# only up (more headers read as a pump, fewer cleared by the pump guard); a looser value waits for the next start
function Set-HdrLimits($c, [switch]$Tighten, [switch]$Quiet) {
    $pm = Get-HdrNum $c 'pumpRpmMin' 2500 500 10000
    $fm = Get-HdrNum $c 'fanRpmMax' 1800 300 10000
    if ($Tighten) {
        if ($pm -gt $script:hdrPumpRpmMin) { if (-not $Quiet) { Write-Log ('config: pumpRpmMin {0} is looser than {1}: kept at {1} until the next start (protection only tightens in a run)' -f $pm, $script:hdrPumpRpmMin) }; $pm = $script:hdrPumpRpmMin }
        if ($fm -lt $script:hdrFanRpmMax) { if (-not $Quiet) { Write-Log ('config: fanRpmMax {0} is looser than {1}: kept at {1} until the next start (protection only tightens in a run)' -f $fm, $script:hdrFanRpmMax) }; $fm = $script:hdrFanRpmMax }
    }
    $script:hdrPumpRpmMin = $pm; $script:hdrFanRpmMax = $fm
}
Set-HdrLimits $cfg
# the starting curve per role (percent by temp); the radiator follows the CPU, the case fans the hotter of GPU and board
function Get-HdrDefault([string]$role) {
    switch ($role) {
        # v1.1.1: the top of the radiator curve from measured data on this PC (HOW-TO-TUNE.md, measured example): at a
        # fixed 8-thread load (about 80 W package, steady state) 100% held the CPU at 82.8 C, 70% at 83.7 C, 50% at 84.8 C,
        # 35% at 86.3 C; above about 70% buys under 1 C, so the curve reaches 70% at 85 C and 100% only at 90 C
        'radiator' { return [ordered]@{ source = @('cpu'); curve = @(@(40, 35), @(70, 40), @(78, 55), @(85, 70), @(90, 100)); minPct = 35; maxPct = 100; hysteresisC = 3; emaAlpha = 0.3; stepDownPct = 2 } }
        default { return [ordered]@{ source = @('gpu', 'board'); curve = @(@(35, 35), @(55, 40), @(65, 70), @(75, 100)); minPct = 35; maxPct = 100; hysteresisC = 3; emaAlpha = 0.3; stepDownPct = 2 } }
    }
}
# role from the name, the rpm now and the other headers' rpm (pure: no sensor, no config); returns @{ role; why }
function Get-HeaderRole([string]$name, $rpm, [double[]]$others) {
    if ($name -match $lhmPumpRx) { return @{ role = 'pump'; why = 'name' } }
    $r = if ($null -ne $rpm) { [double]$rpm } else { 0.0 }
    if (Test-PumpSignature $r $others) { return @{ role = 'pump'; why = ('rpm signature ({0:N0} rpm, other fans {1:N0} rpm or less)' -f $r, $script:hdrFanRpmMax) } }
    if ($r -le 0) { return @{ role = 'empty'; why = '0 rpm' } }
    if ($name -match '(?i)cpu') { return @{ role = 'radiator'; why = 'CPU header' } }
    return @{ role = 'case'; why = 'system header' }
}
function Test-PumpSignature([double]$rpm, [double[]]$others) {
    if ($rpm -lt $script:hdrPumpRpmMin) { return $false }
    $spin = @($others | Where-Object { $_ -gt 0 })
    if ($spin.Count -eq 0) { return $true }   # a lone fast header: treated as a pump (safe side)
    return ((($spin | Measure-Object -Maximum).Maximum) -le $script:hdrFanRpmMax)
}
# percent on a [[temp, pct], ...] curve at $t (linear between points, flat past the ends)
function Get-PctOnCurve($pts, [double]$t) {
    $p = @($pts)
    if ($p.Count -eq 0) { return 100.0 }
    if ($t -le [double]$p[0][0]) { return [double]$p[0][1] }
    if ($t -ge [double]$p[-1][0]) { return [double]$p[-1][1] }
    for ($i = 0; $i -lt $p.Count - 1; $i++) {
        $a0 = [double]$p[$i][0]; $a1 = [double]$p[$i][1]; $b0 = [double]$p[$i + 1][0]; $b1 = [double]$p[$i + 1][1]
        if ($t -ge $a0 -and $t -le $b0) { if ($b0 -le $a0) { return $b1 }; return $a1 + ($b1 - $a1) * ($t - $a0) / ($b0 - $a0) }
    }
    return [double]$p[-1][1]
}
# one poll of one header: EMA of the source temp, the curve, hysteresis on the way down (the curve read hysteresisC
# higher), at most stepDownPct down per poll, up at once, then minPct..maxPct; $st keeps ema and pct between polls
function Step-HeaderPct($st, $raw, $hc) {
    if ($null -eq $raw) { $st.pct = [int]$hc.maxPct; return $st.pct }   # no source temp: full speed (safe side)
    if ($null -eq $st.ema) { $st.ema = [double]$raw } else { $st.ema = $st.ema + $hc.emaAlpha * ([double]$raw - $st.ema) }
    $up = Get-PctOnCurve $hc.curve $st.ema
    $down = Get-PctOnCurve $hc.curve ($st.ema + $hc.hysteresisC)
    # $st.why = the branch taken (Get-HeaderHeld reads it): up = the curve at the smoothed temp, hold = the hysteresis
    # band keeps the last percent, down = the curve read hysteresisC higher, easing = capped at stepDownPct per poll
    if ($null -eq $st.pct -or $up -ge $st.pct) { $new = $up; $st.why = 'up' }
    elseif ($down -lt $st.pct) { if ($st.pct - $hc.stepDownPct -gt $down) { $new = $st.pct - $hc.stepDownPct; $st.why = 'easing' } else { $new = $down; $st.why = 'down' } }
    else { $new = $st.pct; $st.why = 'hold' }
    $st.pct = [int][math]::Round([math]::Max($hc.minPct, [math]::Min($hc.maxPct, $new)), [MidpointRounding]::AwayFromZero)
    return $st.pct
}
# v1.1.1: why the percent set is not the curve's at the source temp now, for fan-status.json (curvePct, held, heldWhy;
# the app's per-header chart puts curvePct on its "now" line and shows heldWhy under the chart, word for word).
# curvePct = the curve at the source temp, held in minPct..maxPct and rounded as the percent set is; held = '' (on the
# curve), 'smoothing' (the curve reads the smoothed temp, emaAlpha, which lags the source temp), 'hysteresis' (on the
# way down the curve is read hysteresisC higher, so the step holds), 'easing' (at most stepDownPct down per poll),
# 'stalled' (a stopped fan runs at max), 'no-temp' (no source temp: max). Below the curve only smoothing can hold it
# (the smoothed temp is behind a rising source temp). Pure: every number from this poll's own values ($st after
# Step-HeaderPct, $raw the source temp, $hc the header's settings, $pct the percent set; $null = none set)
function Get-HeaderHeld($st, $raw, $hc, $pct) {
    if ($null -eq $pct) { return @{ curvePct = $null; held = ''; heldWhy = '' } }
    $pct = [int]$pct
    if ($null -eq $raw) { return @{ curvePct = $null; held = 'no-temp'; heldWhy = ('no source temp: run at max {0}%' -f $pct) } }
    $deg = [string][char]0x00B0 + 'C'
    $ic = [System.Globalization.CultureInfo]::InvariantCulture
    $onCurve = { param($t) [int][math]::Round([math]::Max($hc.minPct, [math]::Min($hc.maxPct, (Get-PctOnCurve $hc.curve ([double]$t)))), [MidpointRounding]::AwayFromZero) }
    $c = & $onCurve $raw
    $o = @{ curvePct = $c; held = ''; heldWhy = '' }
    if ($pct -eq $c) { return $o }
    $atEma = $(if ($null -ne $st.ema) { & $onCurve $st.ema } else { $c })
    $emaText = $(if ($null -ne $st.ema) { ([double]$st.ema).ToString('0.0', $ic) } else { '-' })
    if ([string]$st.why -eq 'ceiling') { $o.held = 'ceiling'; $o.heldWhy = ('hard ceiling ({0}): run at {1}%, curve says {2}%' -f $script:ceilWhy, $pct, $c); return $o }
    if ([string]$st.why -eq 'pinned') { $o.held = 'pinned'; $o.heldWhy = ('pinned at {0}% in the app, curve says {1}%' -f $pct, $c); return $o }
    if ([string]$st.why -eq 'stalled') { $o.held = 'stalled'; $o.heldWhy = ('stalled at 0 rpm: run at max {0}%, curve says {1}%' -f $pct, $c) }
    elseif ($pct -lt $c -or $pct -eq $atEma -or [string]$st.why -notin @('easing', 'hold', 'down')) {
        $o.held = 'smoothing'
        $o.heldWhy = ('{0} {1}%: follows the smoothed temp {2} {3}, curve says {4}% at {5} {3}' -f $(if ($pct -lt $c) { 'catching up at' } else { 'easing down at' }), $pct, $emaText, $deg, $c, ([double]$raw).ToString('0.0', $ic))
    }
    elseif ([string]$st.why -eq 'easing') { $o.held = 'easing'; $o.heldWhy = ('easing down at {0}%: {1}% a poll at most, curve says {2}%' -f $pct, ([double]$hc.stepDownPct).ToString('0.#', $ic), $c) }
    else { $o.held = 'hysteresis'; $o.heldWhy = ('held at {0}%: hysteresis, curve says {1}% (on the way down the curve is read {2} {3} higher)' -f $pct, $c, ([double]$hc.hysteresisC).ToString('0.#', $ic), $deg) }
    return $o
}
# the config entry of a header, normalized (defaults by role, limits held), or $null when none matches
function Get-HeaderCfg($h, $list) {
    foreach ($e in @($list)) {
        if (-not $e) { continue }
        $m = [string]$e.match
        if (-not $m) { $m = [string]$e.name }
        if ($m -and ($m -ieq $h.name -or $m -ieq $h.id)) { return $e }
    }
    return $null
}
# every config entry that matches a header (by name or id, as Get-HeaderCfg; a file may name one header twice)
function Get-HeaderCfgAll($h, $list) {
    return @(foreach ($e in @($list)) {
        if ($e -isnot [System.Management.Automation.PSCustomObject] -and $e -isnot [System.Collections.IDictionary]) { continue }
        $m = [string]$e.match
        if (-not $m) { $m = [string]$e.name }
        if ($m -and ($m -ieq $h.name -or $m -ieq $h.id)) { $e }
    })
}
function ConvertTo-HeaderSettings($e, [string]$role) {
    $d = Get-HdrDefault $role
    $o = @{ role = $role; enabled = $true; source = $d.source; curve = $d.curve; minPct = 0.0; maxPct = 100.0; hysteresisC = 3.0; emaAlpha = 0.3; stepDownPct = 2.0; fromCfg = $false }
    if ($e) {
        $o.fromCfg = $true
        if ($e.role) { $r = ([string]$e.role).Trim().ToLower(); if ($r -in @('radiator', 'case', 'pump', 'empty', 'ignore')) { $o.role = $r } }
        if ($null -ne $e.enabled) { $o.enabled = ($e.enabled -eq $true) }
        if ($e.source) { $o.source = @($e.source | ForEach-Object { ([string]$_).Trim().ToLower() } | Where-Object { $_ }) }
        $pts = @($e.curve | Where-Object { $null -ne $_ -and @($_).Count -ge 2 } | ForEach-Object { , @([double]$_[0], [double][math]::Max(0, [math]::Min(100, [double]$_[1]))) } | Sort-Object { $_[0] })
        # a temp listed twice keeps one point, the higher percent (deterministic; the validator refuses such a file)
        $dd = [ordered]@{}
        foreach ($q in $pts) { $k = [string]$q[0]; if (-not $dd.Contains($k) -or $q[1] -gt $dd[$k][1]) { $dd[$k] = $q } }
        # plain [temp, percent] arrays made by method calls, not pipeline output: a point that came down the pipeline
        # carries a PowerShell wrapper that ConvertTo-Json 5.1 writes as {"value": [...], "Count": 2} (fan-status.json)
        $vals = @($dd.Values); $pts = [Array]::CreateInstance([object], $vals.Count)
        for ($qi = 0; $qi -lt $vals.Count; $qi++) { $qa = [Array]::CreateInstance([double], 2); $qa[0] = [double]$vals[$qi][0]; $qa[1] = [double]$vals[$qi][1]; $pts[$qi] = $qa }
        if ($pts.Count -ge 1) { $o.curve = $pts }
    }
    $o.minPct = Get-HdrNum $e 'minPct' $d.minPct 0 100
    $o.maxPct = [math]::Max($o.minPct, (Get-HdrNum $e 'maxPct' 100 0 100))
    $o.hysteresisC = Get-HdrNum $e 'hysteresisC' $d.hysteresisC 0 20
    $o.emaAlpha = Get-HdrNum $e 'emaAlpha' $d.emaAlpha 0.05 1
    $o.stepDownPct = Get-HdrNum $e 'stepDownPct' $d.stepDownPct 0.5 100
    if (-not $o.source -or @($o.source).Count -eq 0) { $o.source = @('cpu', 'gpu') }
    # v1.1.1 pumpFixedPct (opt in, pumps only): a whole percent 60..100 the pump header is held at; anything else (absent,
    # not a whole number, under 60, over 100) = $null = the pump is never written, as before
    $o.pumpFixedPct = $null
    if ($e -and $null -ne $e.pumpFixedPct) {
        $fv = $e.pumpFixedPct
        if (($fv -is [int] -or $fv -is [long] -or $fv -is [double] -or $fv -is [decimal]) -and [double]$fv -eq [math]::Floor([double]$fv) -and [double]$fv -ge 60 -and [double]$fv -le 100) { $o.pumpFixedPct = [int]$fv }
    }
    return $o
}
# the rules of the app's validator (HeaderConfig.Errors in app/FanHeaders.cs, same limits): every reason a "headers"
# array is not valid, empty = valid; a hot reload applies a file only when this is empty (all or nothing)
function Get-HeaderErrors($list) {
    $e = @()
    if ($null -eq $list) { return $e }
    $roles = @('radiator', 'case', 'pump', 'empty', 'ignore')
    $isNum = { param($v) $v -is [int] -or $v -is [long] -or $v -is [double] -or $v -is [decimal] }
    foreach ($h in @($list)) {
        if ($null -eq $h) { continue }   # a null element is no entry (skipped, as the app's validator skips it)
        if ($h -isnot [System.Management.Automation.PSCustomObject] -and $h -isnot [System.Collections.IDictionary]) { $e += 'a header is not a JSON object'; continue }
        $n = [string]$h.match; if (-not $n) { $n = [string]$h.name }
        if (-not $n) { $e += 'a header needs "match" (its name, e.g. CPU Optional Fan)' }
        $who = $(if ($n) { $n + ': ' } else { '' })
        # the types, as the app checks them (HeaderConfig.Errors): match and role strings, enabled true/false, source a
        # string or a list of strings
        foreach ($k in 'match', 'name', 'role') { if ($null -ne $h.$k -and $h.$k -isnot [string]) { $e += ('{0}{1} must be a string' -f $who, $k) } }
        if ($null -ne $h.enabled -and $h.enabled -isnot [bool]) { $e += ($who + 'enabled must be true or false') }
        if ($null -ne $h.source -and $h.source -isnot [string] -and -not ($h.source -is [array] -and @($h.source | Where-Object { $_ -isnot [string] }).Count -eq 0)) { $e += ($who + 'source must be a temp key or a list of temp keys') }
        $role = $(if ($h.role -is [string]) { $h.role.Trim().ToLower() } else { '' })
        if ($role -and $role -notin $roles) { $e += ('{0}role {1} is not one of {2}' -f $who, $role, ($roles -join ', ')) }
        # v1.1.1 pumpFixedPct: a whole percent 60..100 (a pump is never run under 60%), on a pump only
        if ($null -ne $h.pumpFixedPct) {
            $fv = $h.pumpFixedPct
            if (-not (& $isNum $fv) -or [double]$fv -ne [math]::Floor([double]$fv)) { $e += ($who + 'pumpFixedPct must be a whole percent from 60 to 100') }
            elseif ([double]$fv -lt 60 -or [double]$fv -gt 100) { $e += ('{0}pumpFixedPct {1}% is outside 60 to 100% (a pump is never run under 60%)' -f $who, $fv) }
            if ($role -ne 'pump') { $e += ($who + 'pumpFixedPct is for a pump only (role pump)') }
        }
        if ($role -in @('pump', 'empty', 'ignore')) { continue }
        if ($null -ne $h.curve) {
            $c = @($h.curve); $prev = $null
            if ($h.curve -isnot [array]) { $e += ($who + 'the curve must be a list of [temp, percent] points'); $c = @() }
            if ($c.Count -lt 2) { $e += ($who + 'the curve needs at least 2 points') }
            for ($i = 0; $i -lt $c.Count; $i++) {
                $p = $c[$i]
                if ($p -isnot [array] -or @($p).Count -ne 2 -or -not (& $isNum $p[0]) -or -not (& $isNum $p[1])) { $e += ('{0}point {1} is not [temp, percent] (two numbers)' -f $who, ($i + 1)); $prev = $null; continue }
                $t = [double]$p[0]; $v = [double]$p[1]
                if ($t -lt 0 -or $t -gt 120) { $e += ('{0}point {1}: {2} C is outside 0 to 120 C' -f $who, ($i + 1), $t) }
                if ($v -lt 0 -or $v -gt 100) { $e += ('{0}point {1}: {2}% is outside 0 to 100%' -f $who, ($i + 1), $v) }
                if ($null -ne $prev -and $t -le $prev[0]) { $e += ('{0}point {1}: {2} C must be above point {3} ({4} C)' -f $who, ($i + 1), $t, $i, $prev[0]) }
                if ($null -ne $prev -and $v -lt $prev[1]) { $e += ('{0}point {1}: {2}% is below point {3} ({4}%), the curve must not go down' -f $who, ($i + 1), $v, $i, $prev[1]) }
                $prev = @($t, $v)
            }
        }
        $lim = @(@('minPct', 0, 100, 'min', '%'), @('maxPct', 0, 100, 'max', '%'), @('emaAlpha', 0.05, 1, 'smoothing', ''), @('hysteresisC', 0, 20, 'hysteresis', ' C'), @('stepDownPct', 0.5, 100, 'step down', '%'))
        foreach ($l in $lim) {
            $v = $h.($l[0])
            if ($null -eq $v) { continue }
            if (-not (& $isNum $v)) { $e += ('{0}{1} is not a number' -f $who, $l[0]); continue }
            if ([double]$v -lt $l[1] -or [double]$v -gt $l[2]) { $e += ('{0}{1} {2}{3} is outside {4} to {5}{3}' -f $who, $l[3], $v, $l[4], $l[1], $l[2]) }
        }
        if ((& $isNum $h.minPct) -and (& $isNum $h.maxPct) -and [double]$h.minPct -gt [double]$h.maxPct) { $e += ('{0}min {1}% is above max {2}%' -f $who, $h.minPct, $h.maxPct) }
    }
    return $e
}
# the header's source temp: one key or the max of several keys of the temps map; $null when none reads
function Get-SourceTemp($src, $temps) {
    $best = $null
    foreach ($k in @($src)) {
        $v = $temps[[string]$k]
        if ($null -ne $v -and ($null -eq $best -or [double]$v -gt $best)) { $best = [double]$v }
    }
    return $best
}
# the temps map: cpu, gpu (the values the fan curve reads), board (the board System sensor, else the first board
# temp), and every LHM temperature as cpu.<name>, gpu.<name>, board.<name> (lower case, letters and digits only)
function Get-TempKey([string]$prefix, [string]$name) { return $prefix + '.' + (($name.ToLower()) -replace '[^a-z0-9]', '') }
function Get-TempMap($cpu, $gpu) {
    $m = [ordered]@{}; $names = [ordered]@{}
    if ($null -ne $cpu) { $m['cpu'] = [double]$cpu; $names['cpu'] = 'CPU' }
    if ($null -ne $gpu) { $m['gpu'] = [double]$gpu; $names['gpu'] = 'GPU' }
    if ($script:simHdr) {
        $row = $script:simHdr.temps[[math]::Min($script:simHdrIdx, $script:simHdr.temps.Count - 1)]
        if ($row) { foreach ($p in $row.PSObject.Properties) { if ($p.Name -notin @('cpu', 'gpu') -and $null -ne $p.Value) { $m[$p.Name] = [double]$p.Value; $names[$p.Name] = $p.Name } } }
        return @{ map = $m; names = $names }
    }
    # v1.2.5: a key stays with the sensor it was first read from ($script:tempOf): when that one is not read any more, another
    # sensor of the same name never answers for it, and the key counts as not read
    if ($null -eq $script:tempOf) { $script:tempOf = @{} }
    $groups = @(); $hn = 0
    if ($cpuHw) { $groups += , @('cpu', @($cpuHw)) }
    foreach ($g in @($script:gpuHw)) { $groups += , @('gpu', @($g)) }
    foreach ($b in @($script:hdrBoardHw)) { $groups += , @('board', @($b)) }
    foreach ($gr in $groups) {
        foreach ($x in $gr[1]) {
            $hn++
            try {
                if ($gr[0] -eq 'board') { $x.Update() }
                foreach ($s in @($x.Sensors)) {
                    if ([string]$s.SensorType -ne 'Temperature' -or $null -eq $s.Value) { continue }
                    $v = [double]$s.Value; if ($v -le 0 -or $v -ge 125) { continue }
                    $k = Get-TempKey $gr[0] ([string]$s.Name); $id = '{0}|{1}|{2}' -f $hn, $s.Identifier, $s.Index
                    if (-not $script:tempOf.ContainsKey($k)) { $script:tempOf[$k] = $id } elseif ($script:tempOf[$k] -ne $id) { continue }
                    if (-not $m.Contains($k)) { $m[$k] = $v; $names[$k] = '{0} {1}' -f $(if ($gr[0] -eq 'board') { 'Board' } else { [string]$x.Name }), [string]$s.Name }
                }
            } catch {}
        }
    }
    if (-not $m.Contains('board')) {
        # the System sensor, else the first board temp of the first poll that has one, and that one from then on: when it is not
        # read any more there is no board temp (its last reading goes on counting), never the next sensor's
        if ($m.Contains('board.system')) { $script:hdrBoardKey = 'board.system' } elseif (-not $script:hdrBoardKey) { $script:hdrBoardKey = @($m.get_Keys() | Where-Object { $_ -like 'board.*' }) | Select-Object -First 1 }
        $bk = $script:hdrBoardKey
        if ($bk -and $m.Contains($bk)) { $m['board'] = $m[$bk]; $names['board'] = 'Board (' + $names[$bk] + ')' }
    }
    return @{ map = $m; names = $names }
}
# every board fan header LHM sees: @{ id; name; hw; fan (sensor or $null); ctl (control sensor or $null) }; read only
$script:hdrBoardHw = @(); $script:hdrFanHw = @()
function Get-LhmHeaders {
    $out = @(); $boards = @()
    if (-not $lhm) { return $out }
    foreach ($h in @($lhm.Hardware)) {
        foreach ($x in (@($h) + @($h.SubHardware))) {
            if (-not $x -or [string]$x.HardwareType -notin @('Motherboard', 'SuperIO', 'EmbeddedController')) { continue }
            try { $x.Update() } catch {}
            $fans = @($x.Sensors | Where-Object { [string]$_.SensorType -eq 'Fan' })
            $ctls = @($x.Sensors | Where-Object { [string]$_.SensorType -eq 'Control' })
            if (@($x.Sensors | Where-Object { [string]$_.SensorType -eq 'Temperature' }).Count -gt 0) { $boards += $x }
            $used = @{}
            foreach ($f in $fans) {
                $c = $ctls | Where-Object { [string]$_.Name -eq [string]$f.Name } | Select-Object -First 1
                if (-not $c) { $c = $ctls | Where-Object { $_.Index -eq $f.Index -and -not $used.ContainsKey([string]$_.Name) } | Select-Object -First 1 }
                if ($c) { $used[[string]$c.Name] = $true }
                $out += [pscustomobject]@{ id = ('{0}/{1}' -f [string]$x.Name, [string]$f.Name); name = [string]$f.Name; hw = [string]$x.Name; hwObj = $x; fan = $f; ctl = $c }
            }
            foreach ($c in $ctls) {
                if ($used.ContainsKey([string]$c.Name)) { continue }
                $out += [pscustomobject]@{ id = ('{0}/{1}' -f [string]$x.Name, [string]$c.Name); name = [string]$c.Name; hw = [string]$x.Name; hwObj = $x; fan = $null; ctl = $c }
            }
        }
    }
    $script:hdrBoardHw = $boards
    $script:hdrFanHw = @($out | ForEach-Object { $_.hwObj } | Select-Object -Unique)
    return $out
}
# -SimHeaders <json>: mocked headers for tests: { "headers": [ { "name", "rpm": [per poll], "control": true } ],
# "temps": [ { "cpu", "gpu", "board", ... } per poll ] }; the mock control records SetSoftware / SetDefault in the log
# ("mock: set <name> <pct>%", "mock: default <name>"); no sensor and no hardware is touched
function New-SimHeaders($spec) {
    $out = @()
    foreach ($e in @($spec.headers)) {
        $nm = [string]$e.name
        $fan = [pscustomobject]@{ Value = $null; Rpm = @($e.rpm) }
        $ctl = $null
        if ($e.control -ne $false) {
            $k = [pscustomobject]@{ ControlMode = 'Undefined'; SoftwareValue = 0.0; Name = $nm }
            $k | Add-Member -MemberType ScriptMethod -Name SetSoftware -Value { param($v) $this.ControlMode = 'Software'; $this.SoftwareValue = [double]$v; Write-Log ('mock: set {0} {1}%' -f $this.Name, $v) }
            # fixture "failDefault": [names]: that mocked SetDefault throws (an exit restore that fails part way)
            $k | Add-Member -NotePropertyName FailDefault -NotePropertyValue (@($spec.failDefault) -contains $nm)
            $k | Add-Member -MemberType ScriptMethod -Name SetDefault -Value { if ($this.FailDefault) { throw ('mock: {0} SetDefault refused' -f $this.Name) }; $this.ControlMode = 'Default'; Write-Log ('mock: default {0}' -f $this.Name) }
            $ctl = [pscustomobject]@{ Name = $nm; Control = $k }
        }
        $out += [pscustomobject]@{ id = ('SIM/{0}' -f $nm); name = $nm; hw = 'SIM'; fan = $fan; ctl = $ctl }
    }
    return $out
}
function Read-HeaderRpm($h) {
    if (-not $h.fan) { return $null }
    if ($script:simHdr) {
        $r = @($h.fan.Rpm); if ($r.Count -eq 0) { return 0.0 }
        return [double]$r[[math]::Min($script:simHdrIdx, $r.Count - 1)]
    }
    try { $v = $h.fan.Value; if ($null -eq $v) { return $null }; return [double]$v } catch { return $null }
}
$script:hdrStatePath = Join-Path $cfgDir 'fan-status.json'
$script:hdrProfilePath = Join-Path $cfgDir 'hardware.json'
# header names detected as a pump in an earlier run (hardware.json): a pump stays read-only even when this run starts
# under load (its rpm signature hidden)
function Get-KnownPumps {
    $n = @()
    try {
        if (Test-Path -LiteralPath $script:hdrProfilePath) {
            $p = Get-Content -LiteralPath $script:hdrProfilePath -Raw | ConvertFrom-Json
            $n += @($p.headers | Where-Object { [string]$_.role -eq 'pump' } | ForEach-Object { [string]$_.name })
        }
    } catch {
        # fail closed: an unreadable hardware.json may hold a pump only it protects, so every header is read-only
        # ("*") and the file is not rewritten until it parses again (fix or delete it, then restart the fan task)
        if (-not $script:hdrProfileBad) { Write-Log "hardware.json: unreadable ($($_.Exception.Message)): every header read-only, file left as is" }
        $script:hdrProfileBad = $true; $n += '*'
    }
    $n += @($cfg.headers | Where-Object { $_ -and ([string]$_.role).Trim().ToLower() -eq 'pump' } | ForEach-Object { if ($_.match) { [string]$_.match } else { [string]$_.name } })
    return @($n | Where-Object { $_ })
}
function Get-KnownEmpty {
    try {
        if (Test-Path -LiteralPath $script:hdrProfilePath) {
            $p = Get-Content -LiteralPath $script:hdrProfilePath -Raw | ConvertFrom-Json
            return @($p.headers | Where-Object { [string]$_.role -eq 'empty' } | ForEach-Object { [string]$_.name })
        }
    } catch { $script:hdrProfileBad = $true; return @('*') }
    return @()
}
# the config lock: fan-curve.json.lock held open (no sharing) while a writer reads, changes and replaces the file; the
# app's Save takes the same lock, so neither loses the other's edit
function Enter-ConfigLock {
    $lp = $cfgPath + '.lock'
    for ($i = 0; $i -lt 50; $i++) {
        try { return New-Object System.IO.FileStream($lp, [System.IO.FileMode]::OpenOrCreate, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None, 1, [System.IO.FileOptions]::DeleteOnClose) }
        catch { Start-Sleep -Milliseconds 100 }
    }
    throw "config lock $lp busy for 5 s"
}
function Exit-ConfigLock($fs) { if ($fs) { try { $fs.Dispose() } catch {} } }
# a JSON file replaced whole: written to a temp file next to it, then moved over it (a reader never sees half a file)
function Write-JsonAtomic([string]$path, $obj, [int]$depth = 8) {
    $tmp = '{0}.{1}.tmp' -f $path, $PID
    [System.IO.File]::WriteAllText($tmp, ($obj | ConvertTo-Json -Depth $depth), (New-Object System.Text.UTF8Encoding($false)))
    Move-Item -LiteralPath $tmp -Destination $path -Force
}
$script:hdrs = @(); $script:hdrCfgTime = [datetime]::MinValue; $script:perHeader = $false; $script:hdrFail = 0
$script:simHdr = $null; $script:simHdrIdx = 0; $script:hdrRestoreFail = @()
# a battery (Win32_Battery present) = a laptop; $null when the query fails. FANCURVE_TEST_BATTERY=1 or 0 is the tests' mock
function Test-Battery {
    if ($env:FANCURVE_TEST_BATTERY -in @('0', '1')) { return ($env:FANCURVE_TEST_BATTERY -eq '1') }
    try { return (@(Get-CimInstance -ClassName Win32_Battery -ErrorAction Stop).Count -gt 0) } catch { return $null }
}
# why per-header control stays off on this machine, '' = it may run: Razer keys in the config (razerCli, pid) or a
# battery (a laptop), so a laptop whose razer-cli stops resolving (the backend falls back to lhm or none) never gets
# "headers" in its config or a hardware.json. "perHeader": true in fan-curve.json overrides (e.g. a desktop on a UPS
# that Windows lists as a battery). A failed battery query counts as a laptop (nothing written)
function Get-HeaderSkip {
    if ($cfg.perHeader -is [bool] -and $cfg.perHeader) { return '' }
    # razerCli set = the key with any value but null or "" ([] and {} count): the same rule as the app's FansConfigKeys
    $rc = $cfg.PSObject.Properties['razerCli']
    if ($null -ne $rc -and $null -ne $rc.Value -and -not ($rc.Value -is [string] -and $rc.Value.Length -eq 0)) { return 'razerCli in the config' }
    # pid set = the app's Truthy (FansConfigKeys): a non-empty string, a non-zero number, true, a non-empty list, any
    # object; PowerShell's own truthiness differs on a 1-element list ([0], [""] count as set here)
    $pp = $cfg.PSObject.Properties['pid']
    if ($null -ne $pp) {
        $v = $pp.Value
        $set = if ($null -eq $v) { $false } elseif ($v -is [string]) { $v.Length -gt 0 } elseif ($v -is [bool]) { $v }
               elseif ($v -is [array]) { $v.Count -gt 0 } elseif ($v -is [System.Management.Automation.PSCustomObject]) { $true }
               else { try { [double]$v -ne 0 } catch { $true } }
        if ($set) { return 'a Razer pid in the config' }
    }
    $b = Test-Battery
    if ($null -eq $b) { return 'the battery check failed, taken as a laptop' }
    if ($b) { return 'a battery, Win32_Battery' }
    return ''
}
function Initialize-Headers {
    # razer backend (Razer Blade laptops): razer-cli drives the laptop's fans as one pair from one curve; per-header
    # control is for desktop board headers (LHM SuperIO) and stays off there, the v1.0 single curve runs as before
    if ($script:fan.name -eq 'razer' -or $backendPref -eq 'razer') { Write-Log 'headers: off on the razer backend (laptop fans: one curve, as in v1.0)'; return }
    # any other backend on a laptop or a Razer config: off too, nothing detected, nothing written
    $skip = Get-HeaderSkip
    if ($skip) { Write-Log ('headers: off on a laptop ({0}): one curve, as in v1.0; "perHeader": true in fan-curve.json turns per-header control on' -f $skip); return }
    if ($SimHeaders) {
        $script:simHdr = Get-Content -LiteralPath $SimHeaders -Raw | ConvertFrom-Json
        if (-not $script:simHdr.temps) { $script:simHdr | Add-Member -NotePropertyName temps -NotePropertyValue @() -Force }
        $script:simHdr.temps = @($script:simHdr.temps)
        $raw = New-SimHeaders $script:simHdr
    } elseif ($script:fan.name -in @('lhm', 'none') -and $lhm) { $raw = Get-LhmHeaders } else { $raw = @() }
    if (@($raw).Count -eq 0) { return }
    $known = Get-KnownPumps
    $script:hdrs = @(foreach ($h in $raw) {
        [pscustomobject]@{ id = $h.id; name = $h.name; hw = $h.hw; fan = $h.fan; ctl = $h.ctl; rpm = $null; minRpm = $null; seen = $false; below = $false
            pump = ($known -contains '*' -or $known -contains $h.name -or $known -contains $h.id); pumpWhy = $(if ($known -contains '*') { 'hardware.json unreadable: read-only' } elseif ($known -contains $h.name -or $known -contains $h.id) { 'config or earlier detection' } else { '' })
            role = ''; roleWhy = ''; set = $null; written = $false; lastPct = $null; st = @{ ema = $null; pct = $null }; raw = $null; zeroRun = 0; mode = ''; note = ''; eff = $null; lr = $null; fail = 0; failWhy = '' }
    })
    Update-HeaderRpm
    # first detection: roles, hardware.json, and a generated "headers" array in the config when it has none
    $all = @($script:hdrs | ForEach-Object { if ($null -ne $_.rpm) { [double]$_.rpm } else { 0.0 } })
    for ($i = 0; $i -lt $script:hdrs.Count; $i++) {
        $h = $script:hdrs[$i]
        $others = @(for ($j = 0; $j -lt $all.Count; $j++) { if ($j -ne $i) { $all[$j] } })
        $d = Get-HeaderRole $h.name $h.rpm $others
        if ($h.pump) { $d = @{ role = 'pump'; why = $h.pumpWhy } }
        elseif ($d.role -eq 'pump') { $h.pump = $true; $h.pumpWhy = $d.why }
        $h | Add-Member -NotePropertyName detected -NotePropertyValue $d -Force
    }
    Write-HardwareProfile
    if ($null -eq $cfg.headers) { Add-GeneratedHeaders }
    $script:perHeader = $true
    Read-HeaderConfig
    Write-Log ('headers: {0} detected: {1}' -f $script:hdrs.Count, (($script:hdrs | ForEach-Object { '{0}={1} ({2}, {3} rpm)' -f $_.name, $_.role, $_.roleWhy, $(if ($null -ne $_.rpm) { [int]$_.rpm } else { '-' }) }) -join '; '))
}
function Update-HeaderRpm {
    # the board chip is read again each poll (LHM sensor values change only on Update)
    if (-not $script:simHdr) { foreach ($x in @($script:hdrFanHw)) { try { $x.Update() } catch {} } }
    foreach ($h in $script:hdrs) {
        $h.rpm = Read-HeaderRpm $h
        if ($null -ne $h.rpm -and $h.rpm -gt 0) { $h.seen = $true; if ($null -eq $h.minRpm -or $h.rpm -lt $h.minRpm) { $h.minRpm = [double]$h.rpm } }
        # the pump guard against the limit now (a reload may lower pumpRpmMin: a header cleared only above it is held again)
        $h.below = ($null -ne $h.minRpm -and $h.minRpm -lt $script:hdrPumpRpmMin)
    }
}
function Write-HardwareProfile {
    $p = [ordered]@{
        generated = (Get-Now).ToString('yyyy-MM-ddTHH:mm:ss'); note = 'written by fan-curve.ps1 on start: what it detected; edit fan-curve.json "headers", not this file. One exception: a header with role pump here stays read-only on every start whatever the config says; to release one wrongly taken for a pump, stop the fan task and delete its entry here'
        pumpRpmMin = $script:hdrPumpRpmMin; fanRpmMax = $script:hdrFanRpmMax
        # a header latched as a pump during the run (rpm signature, config) is written as a pump: it stays read-only from
        # the next start on, whatever its rpm then (Get-KnownPumps)
        headers = @($script:hdrs | ForEach-Object { [ordered]@{ id = $_.id; name = $_.name; hw = $_.hw; rpm = $(if ($null -ne $_.rpm) { [math]::Round($_.rpm) } else { $null }); hasControl = [bool]$_.ctl
                role = $(if ($_.pump) { 'pump' } else { $_.detected.role }); why = $(if ($_.pump -and $_.detected.role -ne 'pump') { $_.pumpWhy } else { $_.detected.why }) } })
        temps = @()
    }
    try { $tm = Get-TempMap $null $null; $p.temps = @($tm.map.Keys | ForEach-Object { [ordered]@{ key = $_; name = $tm.names[$_]; value = [math]::Round($tm.map[$_], 1) } }) } catch {}
    if ($sim -and -not $Config) { return }
    if ($script:hdrProfileBad) { return }   # never overwrite a safety record it could not read
    try { Write-JsonAtomic $script:hdrProfilePath $p } catch { Write-Log "hardware.json: write failed: $($_.Exception.Message)" }
}
function Add-GeneratedHeaders {
    $gen = @(foreach ($h in $script:hdrs) {
        $r = $h.detected.role
        $d = Get-HdrDefault $r
        $e = [ordered]@{ match = $h.name; role = $r; enabled = ($r -in @('radiator', 'case')) }
        if ($r -ne 'pump') { $e.source = $d.source; $e.curve = $d.curve; $e.minPct = $d.minPct; $e.maxPct = $d.maxPct; $e.hysteresisC = $d.hysteresisC; $e.emaAlpha = $d.emaAlpha; $e.stepDownPct = $d.stepDownPct }
        $e
    })
    $cfg | Add-Member -NotePropertyName headers -NotePropertyValue $gen -Force
    if (($sim -and -not $Config) -or ($DryRun -and -not $sim) -or -not (Test-Path -LiteralPath $cfgPath)) { Write-Log 'headers: generated in memory (config not written)'; return }
    $lk = $null
    try {
        $lk = Enter-ConfigLock
        $raw = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
        if ($null -eq $raw.headers) {
            Copy-Item -LiteralPath $cfgPath -Destination "$cfgPath.bak" -Force
            $raw | Add-Member -NotePropertyName headers -NotePropertyValue $gen -Force
            Write-JsonAtomic $cfgPath $raw 10
            Write-Log ('headers: none in the config, wrote {0} generated header(s) to {1} (old file kept as fan-curve.json.bak)' -f $gen.Count, $cfgPath)
        }
    } catch { Write-Log "headers: config write failed: $($_.Exception.Message)" } finally { Exit-ConfigLock $lk }
    try { $script:hdrCfgTime = (Get-Item -LiteralPath $cfgPath).LastWriteTimeUtc } catch {}
}
# hot reload: fan-curve.json changed on disk -> its "headers" (and pumpRpmMin / fanRpmMax) read again, all or nothing:
# a file that does not parse, or whose headers break a rule (Get-HeaderErrors: a bad curve point, a duplicate temp, a
# limit out of range), changes nothing (the last good headers keep running) and is read again on every poll until it
# parses and passes (a half-written file, then the fixed one); each new failure is logged once
$script:hdrCfgBad = ''
function Update-HeaderConfig {
    if ($sim -and -not $Config) { return }
    try { $t = (Get-Item -LiteralPath $cfgPath).LastWriteTimeUtc } catch { return }
    if ($t -eq $script:hdrCfgTime) { return }
    $lk = $null; $why = ''; $raw = $null
    try {
        $lk = Enter-ConfigLock
        $raw = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
    } catch { $why = $_.Exception.Message } finally { Exit-ConfigLock $lk }
    if (-not $why) {
        if ($raw -isnot [System.Management.Automation.PSCustomObject]) { $why = 'the config is not a JSON object' }
        else { $errs = @(Get-HeaderErrors $raw.headers); if ($errs.Count -gt 0) { $why = 'headers not valid: ' + ($errs -join '; ') } }
    }
    if ($why) {
        if ($why -ne $script:hdrCfgBad) { Write-Log "config: reload refused, the last good headers keep running (read again each poll until fixed): $why" }
        $script:hdrCfgBad = $why
        # all or nothing holds for curves and limits only: what tightens protection in a refused file still applies now
        if ($raw -is [System.Management.Automation.PSCustomObject]) { Use-TighteningEdits $raw }
        return
    }
    $script:hdrCfgBad = ''; $script:hdrCfgTime = $t; $script:hdrSafeSig = ''
    $cfg | Add-Member -NotePropertyName headers -NotePropertyValue $raw.headers -Force
    foreach ($k in 'pumpRpmMin', 'fanRpmMax') { $cfg | Add-Member -NotePropertyName $k -NotePropertyValue $raw.$k -Force }
    Set-HdrLimits $cfg -Tighten
    Read-HeaderConfig
    Write-Log ('config: headers reloaded: {0}' -f (($script:hdrs | ForEach-Object { '{0}={1}{2}' -f $_.name, $_.role, $(if ($_.set.enabled) { '' } else { ' off' }) }) -join '; '))
}
# a refused reload (a rule broken elsewhere in the file) still applies every edit that only tightens protection, as the
# start path does with the same bytes: a header named pump by any entry that matches it (by name or by id, the same
# predicate as Get-HeaderCfg, every matching entry, not only the first) is latched read-only and remembered in
# hardware.json; a header set empty / ignore or enabled false goes back to the board; a lower pumpRpmMin or higher
# fanRpmMax holds. Laid onto the running headers every poll the refused file stays (idempotent; curves and limits stay
# the last good ones) and kept until a file is accepted; logged once per change
$script:hdrSafeSig = ''
function Use-TighteningEdits($raw) {
    Set-HdrLimits $raw -Tighten -Quiet
    $newPump = $false; $did = @()
    foreach ($h in $script:hdrs) {
        $ms = @(Get-HeaderCfgAll $h $raw.headers)
        if ($ms.Count -eq 0) { continue }
        $roles = @($ms | ForEach-Object { ([string]$_.role).Trim().ToLower() })
        if ($roles -contains 'pump') {
            if (-not $h.pump) { $h.pump = $true; $h.pumpWhy = 'config'; $newPump = $true }
            $h.role = 'pump'; $h.roleWhy = $h.pumpWhy; $did += ('{0}=pump' -f $h.name); continue
        }
        if ($h.pump) { continue }
        $r = @($roles | Where-Object { $_ -in @('empty', 'ignore') } | Select-Object -First 1)[0]
        if ($r) { $h.role = $r; $h.roleWhy = 'config'; $did += ('{0}={1}' -f $h.name, $r) }
        # off: enabled false, or any non-bool enabled ("false", 0, "no"); only true drives a header
        if (@($ms | Where-Object { $null -ne $_.enabled -and -not ($_.enabled -is [bool] -and $_.enabled) }).Count -gt 0) { $h.set.enabled = $false; $did += ('{0} off' -f $h.name) }
    }
    if ($newPump) { Write-HardwareProfile }
    $sig = ($did -join '; ') + ('|{0}|{1}' -f $script:hdrPumpRpmMin, $script:hdrFanRpmMax)
    if ($sig -ne $script:hdrSafeSig) {
        $script:hdrSafeSig = $sig
        if ($did.Count -gt 0) { Write-Log ('config: from the refused file, applied only what tightens protection: {0}' -f ($did -join '; ')) }
    }
}
function Read-HeaderConfig {
    $list = $cfg.headers; $newPump = $false
    # on start there is no last good set: a header entry that breaks a rule runs its role's default curve and limits
    # (its role and enabled still count, so a pump, empty or ignore entry keeps its meaning) until the file is fixed;
    # every valid entry keeps its own curve. A null element is skipped (no entry), as the app's validator does
    $errs = @(Get-HeaderErrors $list)
    if ($errs.Count -gt 0) {
        Write-Log ('config: headers not valid, the entries named run the default curves until fixed: {0}' -f ($errs -join '; '))
        $list = @($list | Where-Object { $_ -is [System.Management.Automation.PSCustomObject] -or $_ -is [System.Collections.IDictionary] } | ForEach-Object {
                if (@(Get-HeaderErrors @(, $_)).Count -eq 0) { $_; return }
                $x = [pscustomobject]@{ match = $(if ($_.match) { [string]$_.match } else { [string]$_.name }) }
                $rr = ([string]$_.role).Trim().ToLower()
                if ($rr -in @('radiator', 'case', 'pump', 'empty', 'ignore')) { $x | Add-Member -NotePropertyName role -NotePropertyValue $rr }
                # a non-bool enabled ("false", 0, "no") is off: only true drives a header
                if ($_.enabled -is [bool]) { $x | Add-Member -NotePropertyName enabled -NotePropertyValue $_.enabled }
                elseif ($null -ne $_.enabled) { $x | Add-Member -NotePropertyName enabled -NotePropertyValue $false }
                $x })
    }
    foreach ($h in $script:hdrs) {
        $e = Get-HeaderCfg $h $list
        $role = $h.detected.role; $why = $h.detected.why
        if ($e -and $e.role) { $r = ([string]$e.role).Trim().ToLower(); if ($r -in @('radiator', 'case', 'pump', 'empty', 'ignore')) { $role = $r; $why = 'config' } }
        # pump by any entry that matches the header (a second entry by id must not be shadowed by the first by name)
        if (@(Get-HeaderCfgAll $h $list | Where-Object { ([string]$_.role).Trim().ToLower() -eq 'pump' }).Count -gt 0) { $role = 'pump'; $why = 'config' }
        if ($role -eq 'pump' -and -not $h.pump) { $h.pump = $true; $h.pumpWhy = 'config'; $newPump = $true }
        # a pump stays a pump, whatever the config says
        if ($h.pump) { $role = 'pump'; $why = $h.pumpWhy }
        $h.role = $role; $h.roleWhy = $why
        $h.set = ConvertTo-HeaderSettings $e $role
    }
    try { $script:hdrCfgTime = (Get-Item -LiteralPath $cfgPath).LastWriteTimeUtc } catch {}
    # a pump named by the config is remembered in hardware.json too: it stays a pump even if the config role is edited away
    if ($newPump) { Write-HardwareProfile }
}
# a header write that is only logged: -DryRun on real controls; a -SimHeaders run writes its mocked controls unless its
# fixture says "dryRun": true (the test hook: the same -DryRun path with mocked controls)
function Test-DryWrite { return [bool]($DryRun -and (-not $script:simHdr -or $script:simHdr.dryRun -eq $true)) }
function Set-HeaderPct($h, [int]$p) {
    if (Test-DryWrite) { Write-Log ('dry-run: would set {0} {1}%' -f $h.name, $p); return }
    $h.ctl.Control.SetSoftware([single]$p)
}
function Restore-Header($h) {
    if (-not $h.written) { return }
    $h.written = $false
    if (Test-DryWrite) { Write-Log ('dry-run: would put {0} back to the board default' -f $h.name); return }
    # v1.1.1 (gate note 7): a failed SetDefault is remembered, so the exit line says partly, never done
    try { $h.ctl.Control.SetDefault() } catch { $script:hdrRestoreFail += $h.name; Write-Log ('headers: {0} restore failed: {1}' -f $h.name, $_.Exception.Message) }
}
function Restore-Headers { foreach ($h in $script:hdrs) { Restore-Header $h } }
# the exit restore of every written header and its one exit line: "back to the board default" only when every SetDefault
# worked, else "partly back ...: N failed: <names>" (Get-ExitRestored reads the line; -RestoreAuto reports a partial as one)
function Restore-HeadersOnExit([string]$via) {
    $script:hdrRestoreFail = @()
    Restore-Headers
    if (@($script:hdrRestoreFail).Count -gt 0) { Write-Log ('exit: fan headers partly back to the board default ({0}): {1} failed: {2}' -f $via, @($script:hdrRestoreFail).Count, (@($script:hdrRestoreFail) -join ', ')) }
    else { Write-Log ('exit: fan headers back to the board default ({0})' -f $via) }
}
# config lhmControls [names]: the only fan controls the script may write (the legacy writer and -RestoreAuto read the same
# list in Test-LhmFanControl); a header outside it is never written per header either, so the write set stays inside
# the -RestoreAuto set. Matched on the control name, as Test-LhmFanControl does; empty list = every header
function Test-HeaderAllowed($h) {
    $allow = @($cfg.lhmControls | Where-Object { $_ } | ForEach-Object { [string]$_ })
    if ($allow.Count -eq 0) { return $true }
    # the control's own name, the one Test-LhmFanControl checks: the same predicate, so -RestoreAuto resets what this writes
    if (-not $h.ctl) { return $false }
    return ($allow -contains [string]$h.ctl.Name)
}
# one poll: rpm, pump latch, temps, percent per header, writes, fan-status.json
function Invoke-Headers($cpu, $gpu, [bool]$verify) {
    if (-not $script:perHeader) { return }
    # -SimHeaders test hook: "edits": [ { "poll": N, "headers": [...] } ] replaces the config's headers before poll N, as an
    # outside editor (the owner, an LLM) would; the hot reload below must pick it up (only with -Config, a test copy)
    if ($script:simHdr -and $Config) {
        foreach ($ed in @($script:simHdr.edits)) {
            if (-not $ed -or [int]$ed.poll -ne $script:simHdrIdx -or $ed.done) { continue }
            $ed | Add-Member -NotePropertyName done -NotePropertyValue $true -Force
            $lk = $null
            # "text": the whole file replaced by these exact bytes (a hand edit, e.g. one that is not plain JSON); else
            # "headers" and any other key of the edit (pumpRpmMin, ...) set on the config as it is on disk
            try {
                $lk = Enter-ConfigLock
                if ($null -ne $ed.text) { [System.IO.File]::WriteAllText($cfgPath, [string]$ed.text, (New-Object System.Text.UTF8Encoding($false))) }
                else {
                    $raw = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
                    foreach ($pp in $ed.PSObject.Properties) { if ($pp.Name -notin @('poll', 'done')) { $raw | Add-Member -NotePropertyName $pp.Name -NotePropertyValue $(if ($pp.Name -eq 'headers') { @($pp.Value) } else { $pp.Value }) -Force } }
                    Write-JsonAtomic $cfgPath $raw 10
                }
            } finally { Exit-ConfigLock $lk }
            Write-Log ('sim: config headers edited before poll {0}' -f $script:simHdrIdx)
        }
    }
    Update-HeaderConfig
    Update-HeaderRpm
    $all = @($script:hdrs | ForEach-Object { if ($null -ne $_.rpm) { [double]$_.rpm } else { 0.0 } })
    for ($i = 0; $i -lt $script:hdrs.Count; $i++) {
        $h = $script:hdrs[$i]
        # the rpm signature is read only while the script does not drive the header (its rpm is then the board's)
        if (-not $h.pump -and -not $h.written -and $h.role -ne 'pump') {
            $others = @(for ($j = 0; $j -lt $all.Count; $j++) { if ($j -ne $i) { $all[$j] } })
            if ($h.name -match $lhmPumpRx -or (Test-PumpSignature $(if ($null -ne $h.rpm) { [double]$h.rpm } else { 0.0 }) $others)) {
                $h.pump = $true; $h.pumpWhy = ('rpm signature ({0:N0} rpm)' -f $h.rpm); $h.role = 'pump'; $h.roleWhy = $h.pumpWhy
                Write-Log ('headers: {0} reads like a pump ({1:N0} rpm, other fans {2:N0} rpm or less): read-only from now on' -f $h.name, $h.rpm, $script:hdrFanRpmMax)
                Write-HardwareProfile
            }
        }
    }
    $tm = Get-TempMap $cpu $gpu
    $canWrite = ($script:fan.name -in @('lhm', 'sim'))
    # v1.2.5: each header on its own: one whose write (or anything else) fails never keeps the others from theirs. It is tried
    # again at every poll; after 3 failures in a row it goes to its board default, never left at a stale low percent
    foreach ($h in $script:hdrs) { $writing = $false; try {
        # v1.2.0: the settings under the active profile and the learned trim (Get-EffSettings); $h.set stays the config's
        $h.eff = Get-EffSettings $h; $s = $h.eff; $h.note = ''
        $h.raw = Get-SourceTemp $s.source $tm.map
        # v1.2.5: a source temp that was read before and is not now goes on counting with its last reading ($cnt), for the
        # curve and for the learner, so losing it never slows the fan; only a slower step of the learner waits (no source
        # temp at all: max, below). $stale: the temp that decides is such a last reading
        $cnt = @{}; $lostSrc = @(); $lostTxt = @()
        if ($null -eq $script:hdrLastC) { $script:hdrLastC = @{} }
        if ($null -eq $script:hdrLostAt) { $script:hdrLostAt = @{} }
        foreach ($k in @($s.source)) {
            $lk = '{0}|{1}' -f $h.name, $k; $v = $tm.map[[string]$k]
            if ($null -ne $v) { $script:hdrLastC[$lk] = [double]$v; $script:hdrLostAt.Remove($lk); $cnt[[string]$k] = [double]$v }
            elseif ($script:hdrLastC.ContainsKey($lk)) {
                if (-not $script:hdrLostAt.ContainsKey($lk)) { $script:hdrLostAt[$lk] = Get-Now }
                # "gpu" with several GPUs: the hottest one that is not read, not the last temp of whichever GPU was the hottest then
                if ([string]$k -eq 'gpu' -and $null -ne $script:gpuLastC) { $script:hdrLastC[$lk] = [double]$script:gpuLastC }
                $cnt[[string]$k] = $script:hdrLastC[$lk]; $lostSrc += (Get-TempWord $k); $lostTxt += (Get-LostText $k $script:hdrLostAt[$lk] $script:hdrLastC[$lk])
            }
        }
        $cRaw = Get-SourceTemp $s.source $cnt; $stale = [bool]($lostSrc.Count -gt 0 -and ($null -eq $h.raw -or $cRaw -gt [double]$h.raw))
        if ($null -ne $h.raw) { $h.raw = $cRaw }
        if ($h.pump) {
            # v1.1.1 pumpFixedPct (opt in): the owner's fixed pump speed, written every poll (no curve, no ramp, no
            # hysteresis) and put back to the board default on exit like every written header (Restore-Headers). Never
            # with hardware.json unreadable (fail closed), never outside lhmControls, never without a control or a
            # writable backend; absent = never written (1.1.0)
            $fx = $s.pumpFixedPct
            # v1.2.0: the hard ceiling runs an opted-in pump at 100% too
            if ($null -ne $fx -and $script:ceil) { $fx = 100 }
            if ($null -ne $fx -and [int]$fx -ge 60 -and -not $script:hdrProfileBad -and $h.ctl -and $canWrite -and (Test-HeaderAllowed $h)) {
                $fx = [int]$fx; $re = $false
                if ($h.written -and $verify -and -not $DryRun) {
                    $k = $h.ctl.Control
                    if ([string]$k.ControlMode -ne 'Software' -or [math]::Abs([double]$k.SoftwareValue - [double]$h.lastPct) -gt 1) { $re = $true }
                }
                if (-not $h.written -or $fx -ne $h.lastPct -or $re -or $h.fail) {
                    $writing = $true; Set-HeaderPct $h $fx
                    if (-not $h.written -or $fx -ne $h.lastPct) { Write-Log ('headers: {0} -> {1}% (pump fixed, pumpFixedPct){2}{3}' -f $h.name, $fx, $(if ($re) { ' (re-assert)' } else { '' }), $(if (Test-DryWrite) { ' (dry-run, not written)' } else { '' })) }
                    $h.written = $true
                }
                $h.lastPct = $fx; $h.st.pct = $fx; $h.fail = 0; $h.failWhy = ''
                # v1.1.1 (gate note 6): -DryRun wrote nothing, so the status says dry-run (the app: "80% (dry run)"), never fixed
                if (Test-DryWrite) { $h.mode = 'dry-run'; $h.note = ('pump: dry-run, would hold fixed {0}% (pumpFixedPct); nothing written' -f $fx) }
                else { $h.mode = 'fixed'; $h.note = ('pump: fixed {0}% (pumpFixedPct)' -f $fx) }
                continue
            }
            $h.mode = 'read-only'; $h.note = 'pump: never written'; Restore-Header $h; continue
        }
        if ($h.role -in @('empty', 'ignore') -or -not $s.enabled) { $h.mode = $(if ($h.role -eq 'empty') { 'empty' } else { 'off' }); Restore-Header $h; continue }
        if (-not (Test-HeaderAllowed $h)) { $h.mode = 'off'; $h.note = 'not in lhmControls: the board keeps it'; Restore-Header $h; continue }
        if (-not $h.seen) { $h.mode = 'empty'; $h.note = 'never spun: not written'; continue }
        if (-not $h.ctl) { $h.mode = 'read-only'; $h.note = 'no fan control on this header'; continue }
        # v1.2.4: under the ceiling the curve goes on from the percent it would set without it (st.ceilPct, kept below),
        # never from the 100% the ceiling forced: released, the fan drops straight back to its curve, no easing from 100%
        if ($null -ne $h.st.ceilPct) { $h.st.pct = $h.st.ceilPct; $h.st.ceilPct = $null }
        # v1.2.5: a trim step of the fast walk down (a raised target) lowers the percent held by the hysteresis band as well
        # (only under the profile it was made in: a profile switch in between drops it)
        if ($h.lr -and [double]$h.lr.ease -lt 0) { if ($null -ne $h.st.pct -and [string]$h.lr.fastProf -eq [string]$script:profName) { $h.st.pct = [int][math]::Max([double]$s.minPct, [math]::Ceiling([double]$h.st.pct + [double]$h.lr.ease)) }; $h.lr.ease = 0.0 }
        # no source temp while the ceiling holds (100% either way): the curve percent stays the last one it had, not its
        # max, so a release after a sensor loss drops straight back to the curve too. v1.2.5: the smoothed temp and the curve
        # go on with the last readings meanwhile, so the fan is not slower on that release than with every reading there
        if ($null -eq $h.raw -and $null -ne $cRaw) {
            $had = $h.st.pct; $pct = Step-HeaderPct $h.st $cRaw $s
            if (-not $script:ceil) { $pct = [int]$s.maxPct } elseif ($null -ne $had) { $pct = [int][math]::Max([int]$had, $pct) }
            $h.st.pct = $pct
        }
        elseif ($script:ceil -and $null -eq $h.raw -and $null -ne $h.st.pct) { $pct = [int]$h.st.pct }
        else { $pct = Step-HeaderPct $h.st $h.raw $s }
        if ($null -eq $h.raw) { $h.note = 'no source temp: max' + $(if ($lostTxt.Count -gt 0) { ' (' + ($lostTxt -join '; ') + ')' }) }
        elseif ($lostTxt.Count -gt 0) { $h.note = ($lostTxt -join '; ') + $script:lostCounts }
        # a written fan that stops (0 rpm two polls in a row) runs at its max: a stall is never left at a low percent
        if ($h.written -and $null -ne $h.rpm -and $h.rpm -le 0) { $h.zeroRun++ } else { $h.zeroRun = 0 }
        if ($h.zeroRun -ge 2) { $pct = [int]$s.maxPct; $h.st.pct = $pct; $h.st.why = 'stalled'; $h.note = 'stalled at 0 rpm: max' }
        # v1.2.0: a pin from the app (fan-control.json "pins") holds this fan at its percent (20..100); the hard ceiling beats
        # it and everything else: 100%. A stalled fan keeps its max either way
        $pin = $script:ctl.pins[[string]$h.name]
        # a pin is held at the higher of 20% and the header's own min (fan-curve.json minPct): a pin never runs a fan under it
        if ($null -ne $pin -and $h.zeroRun -lt 2) {
            $pinLo = [int][math]::Ceiling([math]::Max(20, [double]$h.set.minPct))
            $pct = [int][math]::Min(100, [math]::Max([int]$pin, $pinLo)); $h.st.pct = $pct; $h.st.why = 'pinned'
            $h.note = $(if ($pct -gt [int]$pin) { 'pinned at {0}% in the app, held at the fan''s min {1}%' -f $pin, $pct } else { 'pinned at {0}% in the app' -f $pct })
        }
        $pctC = $pct; $whyC = [string]$h.st.why   # as without the ceiling
        if ($script:ceil) { $h.st.ceilPct = $h.st.pct; $pct = 100; $h.st.pct = 100; $h.st.why = 'ceiling'; $h.note = ('hard ceiling ({0}): 100%' -f $script:ceilWhy) }
        elseif ($script:ceilReleased -and -not $h.note) { $h.note = ('ceiling released: straight back to {0}%' -f $pct) }
        # the learner: not while pinned, at the ceiling, stalled or with no source temp ever read; its load bin is the CPU
        # package W for a fan with a CPU source, else the GPU load. v1.2.5: a lost temp counts with its last reading here too, and
        # a ceiling that only a lost sensor caused ($script:ceilSoft) does not stop it: every step back is made as with it read
        if ($h.lr) { $h.lr.lost = '' }
        if ($null -ne $cRaw -and $whyC -notin @('pinned', 'stalled') -and (-not $script:ceil -or $script:ceilSoft) -and (Test-LearnOn)) {
            if (-not $h.lr) { $h.lr = New-LearnState }
            $err = Get-SourceErr $s.source $cnt
            if ($null -ne $err) {
                $ld = $(if (@($s.source | Where-Object { [string]$_ -like 'cpu*' }).Count -gt 0) { $script:cpuWNow } else { $script:gpuLoadNow })
                $cur = Get-PctOnCurve $s.curve $h.st.ema
                Step-Learn $h.lr ([string]$h.name) $err $pctC $cRaw $ld ($cur -ge $s.maxPct) ($cur -le $s.minPct) (Get-Now) (Get-SourceTemps $s.source $cnt) ($lostSrc -join ', ') $stale $s.maxPct
            }
        }
        if (-not $canWrite) { $h.mode = 'monitor'; $h.note = 'monitor-only: would set {0}%' -f $pct; continue }
        if (-not $h.written -and -not $h.below) { $h.mode = 'default'; $h.note = ('waiting: not yet seen below {0} rpm (pump guard)' -f $script:hdrPumpRpmMin); continue }
        $re = $false
        if ($h.written -and $verify -and -not $DryRun) {
            $k = $h.ctl.Control
            if ([string]$k.ControlMode -ne 'Software' -or [math]::Abs([double]$k.SoftwareValue - [double]$h.lastPct) -gt 1) { $re = $true }
        }
        if (-not $h.written -or $pct -ne $h.lastPct -or $re -or $h.fail) {
            $writing = $true; Set-HeaderPct $h $pct
            if ($h.fail) { Write-Log ('headers: {0}: written again after {1} failure(s)' -f $h.name, $h.fail) }
            if (-not $h.written -or $pct -ne $h.lastPct) { Write-Log ('headers: {0} -> {1}% ({2} {3}){4}{5}' -f $h.name, $pct, ($s.source -join '+'), $(if ($null -ne $h.raw) { $h.raw.ToString('0.0', $invC) + ' C' } else { '-' }), $(if ($re) { ' (re-assert)' } else { '' }), $(if (Test-DryWrite) { ' (dry-run, not written)' } else { '' })) }
            $h.written = $true
        }
        $h.lastPct = $pct; $h.fail = 0; $h.failWhy = ''
        $h.mode = $(if (Test-DryWrite) { 'dry-run' } else { 'software' })
    } catch {
        $m = $_.Exception.Message; $h.fail = [int]$h.fail + 1
        if ([string]$h.failWhy -ne $m) { $h.failWhy = $m; Write-Log ('headers: {0}: error: {1}: tried again at every poll, the other fans go on' -f $h.name, $m) }
        # not the write itself failed: the ceiling still reaches this fan
        if ($script:ceil -and -not $writing -and $h.written) { try { Set-HeaderPct $h 100; $h.lastPct = 100 } catch {} }
        elseif ([int]$h.fail -eq 3 -and $h.written) {
            $nf = @($script:hdrRestoreFail).Count; Restore-Header $h
            if (@($script:hdrRestoreFail).Count -gt $nf) { $h.written = $true } else { Write-Log ('headers: {0}: 3 errors in a row, back to its board default' -f $h.name) }
        }
        if (-not $h.mode) { $h.mode = 'default' }
        $h.note = ('error: {0}: tried again at every poll' -f $m)
    } }
    # v1.2.2: the cooling health check of this poll (never touches a fan)
    Update-Health $cpu
    Write-HeaderStatus $tm
}
# v1.1.1: the CPU package power (W) for fan-status.json cpuPowerW (the app's CPU power tile): LibreHardwareMonitor's
# Power sensor 'CPU Package' (Intel) or 'Package' (AMD); null when there is no LHM CPU or no such sensor. The CPU is
# read again only when Get-CpuTemp has not just done it (a ThrottleStop or HWiNFO CPU source skips the LHM read).
# -SimHeaders: the fixture's top-level cpuPowerW (absent = null)
function Get-CpuPowerW {
    if ($script:simHdr) { if ($null -ne $script:simHdr.cpuPowerW) { return [double]$script:simHdr.cpuPowerW }; return $null }
    if (-not $cpuHw) { return $null }
    try {
        if ($null -eq $script:cpuHwAt -or ((Get-Date) - $script:cpuHwAt).TotalSeconds -gt 2) { $cpuHw.Update(); $script:cpuHwAt = Get-Date }
        foreach ($sn in @('CPU Package', 'Package')) {
            $s = $cpuHw.Sensors | Where-Object { [string]$_.SensorType -eq 'Power' -and $_.Name -eq $sn } | Select-Object -First 1
            if ($s -and $null -ne $s.Value -and $s.Value -ge 0 -and $s.Value -lt 1000) { return [double]$s.Value }
        }
    } catch {}
    return $null
}
# v1.2.2: the CPU clocks for the thermal log, fan-status.json and fan-auto.json (verify boost): cpuMHz = the average
# effective core clock (LibreHardwareMonitor Clock sensor 'Cores (Average Effective)', else the mean of the per-core
# 'Core #n (Effective)' clocks, else 'Cores (Average)', else the mean of the 'Core #n' clocks; 'CPU Core #n', 'P-Core #n'
# and 'E-Core #n' count as 'Core #n'), cpuMaxMHz = the highest 'Core #n' clock in the sample (else the highest effective
# one, else the average). Read from the
# CPU the poll already updated (no extra process, at most one Update per 2 s, like Get-CpuPowerW); a value outside 100 to
# 10000 MHz is no reading; both $null with no LHM CPU (a ThrottleStop or HWiNFO CPU source without LHM, a GPU-only PC).
# -SimHeaders / -SimLoad: the fixture's top-level cpuMHz and cpuMaxMHz (absent = $null)
function Get-CpuClock {
    $sl = $(if ($script:simHdr) { $script:simHdr } elseif ($script:simLd) { $script:simLd } else { $null })
    if ($sl -or $sim) {
        $r = @{ avg = $null; max = $null }
        if ($sl) { if (Test-IsNum $sl.cpuMHz) { $r.avg = [double]$sl.cpuMHz }; if (Test-IsNum $sl.cpuMaxMHz) { $r.max = [double]$sl.cpuMaxMHz } }
        return $r
    }
    $r = @{ avg = $null; max = $null }
    if (-not $cpuHw) { return $r }
    try {
        if ($null -eq $script:cpuHwAt -or ((Get-Date) - $script:cpuHwAt).TotalSeconds -gt 2) { $cpuHw.Update(); $script:cpuHwAt = Get-Date }
        $avgEff = $null; $avgAll = $null; $sum = 0.0; $n = 0; $mx = $null; $eSum = 0.0; $eN = 0; $eMx = $null
        foreach ($s in $cpuHw.Sensors) {
            if ([string]$s.SensorType -ne 'Clock' -or $null -eq $s.Value) { continue }
            $v = [double]$s.Value; if ($v -lt 100 -or $v -gt 10000) { continue }
            $nm = [string]$s.Name
            if ($nm -match '^(?:CPU |P-|E-)?Core #\d+$') { $sum += $v; $n++; if ($null -eq $mx -or $v -gt $mx) { $mx = $v } }
            elseif ($nm -match '^(?:CPU |P-|E-)?Core #\d+ \(Effective\)$') { $eSum += $v; $eN++; if ($null -eq $eMx -or $v -gt $eMx) { $eMx = $v } }
            elseif ($nm -match '^Cores? \(Average Effective\)$') { $avgEff = $v }
            elseif ($nm -match '^Cores? \(Average\)$') { $avgAll = $v }
        }
        $r.avg = $(if ($null -ne $avgEff) { $avgEff } elseif ($eN -gt 0) { $eSum / $eN } elseif ($null -ne $avgAll) { $avgAll } elseif ($n -gt 0) { $sum / $n } else { $null })
        $r.max = $(if ($null -ne $mx) { $mx } elseif ($null -ne $eMx) { $eMx } else { $r.avg })
    } catch {}
    return $r
}
function Write-HeaderStatus($tm) {
    if ($sim -and -not $Config) { return }
    $o = [ordered]@{
        version = 1; at = (Get-Now).ToString('yyyy-MM-ddTHH:mm:ss'); pid = $PID; backend = $script:fan.name; dryRun = [bool]$DryRun
        pumpRpmMin = $script:hdrPumpRpmMin; fanRpmMax = $script:hdrFanRpmMax
        # v1.1.1 adds curvePct, held and heldWhy per header (Get-HeaderHeld); version stays 1, a 1.1.0 reader ignores them
        # v1.2.0: the active profile and the ceiling (fan-auto.json has the why); per header the curve and limits are the
        # ones in force (profile and trim applied) plus trimPct and learnWhy
        profile = $script:profName; ceiling = [bool]$script:ceil
        headers = @($script:hdrs | ForEach-Object {
            $s = $(if ($_.eff) { $_.eff } else { $_.set })
            $pctNow = $(if ($_.mode -in @('software', 'dry-run', 'monitor', 'fixed')) { $_.st.pct } else { $null })
            $hdw = Get-HeaderHeld $_.st $_.raw $s $(if ($_.mode -eq 'fixed' -or $_.pump) { $null } else { $pctNow })
            [ordered]@{ id = $_.id; name = $_.name; hw = $_.hw; role = $_.role; roleWhy = $_.roleWhy; enabled = [bool]$s.enabled
                rpm = $(if ($null -ne $_.rpm) { [math]::Round($_.rpm) } else { $null }); pct = $pctNow
                mode = $_.mode; note = $_.note; source = @($s.source); sourceTemp = $(if ($null -ne $_.raw) { [math]::Round($_.raw, 1) } else { $null })
                smoothTemp = $(if ($null -ne $_.st.ema) { [math]::Round($_.st.ema, 1) } else { $null }); curve = @($s.curve); minPct = $s.minPct; maxPct = $s.maxPct
                curvePct = $hdw.curvePct; held = $hdw.held; heldWhy = $hdw.heldWhy; pumpFixedPct = $s.pumpFixedPct
                trimPct = $(if ($null -ne $s.trim) { [math]::Round([double]$s.trim, 1) } else { $null }); learnWhy = (Get-LearnWhy $_.lr) }
        })
        # v1.1.1: the CPU package power in watts (Get-CpuPowerW; null when no sensor gives it), additive like the fields above
        cpuPowerW = $(try { $pw = Get-CpuPowerW; if ($null -ne $pw) { [math]::Round($pw, 1) } else { $null } } catch { $null })
        # v1.2.2: the CPU clocks of this poll (Get-CpuClock; null = no reading), additive like the fields above
        cpuMHz = $(if ($null -ne $script:cpuMHzNow) { [math]::Round($script:cpuMHzNow) } else { $null })
        cpuMaxMHz = $(if ($null -ne $script:cpuMaxMHzNow) { [math]::Round($script:cpuMaxMHzNow) } else { $null })
        # v1.2.2: the raised cooling health warnings (Update-HealthItems; [] when healthy or health is off), additive; before
        # temps, which stays the last key
        health = @($script:healthItems)
        temps = @($tm.map.Keys | ForEach-Object { [ordered]@{ key = $_; name = $tm.names[$_]; value = [math]::Round($tm.map[$_], 1) } })
    }
    try { Write-JsonAtomic $script:hdrStatePath $o } catch {}
}


# ---- v1.2.0: profiles, the hard ceiling, pins, learning, the thermal log ----
# Profiles: fan-curve.json "profiles" (the built-ins Quiet, Balanced, Cool and Game are merged in; an entry with a built-in's
# name replaces it, any other name adds a profile). A profile = temp targets (cpuTargetC, gpuTargetC, boardTargetC) plus,
# per role, a change of the fan's own curve: radiator and case { shiftC, offsetPct, minPct, maxPct, curve }, pump
# { fixedPct } (only for a pump the owner opted in with pumpFixedPct, and it only raises it: the pump runs at the higher
# of the two), laptop { shiftC, offsetRpm, minRpm, maxRpm, curve }.
# shiftC moves the curve along the temp axis (+5 = the same speed 5 C later, quieter), offsetPct / offsetRpm adds to every
# point, minPct / maxPct (minRpm / maxRpm) replace the fan's limits (minPct 0 = the fan's own min, never 0%), curve
# replaces the fan's curve. learn, learnUpPct and learnDownPct bound what the learner may add or take away (a stored trim
# outside the active profile's bounds is clamped to them when used and when a bound is lowered). The active profile: a
# pin (fan-control.json "pin", written by
# the app, the tray, the hotkey and FanCurveApp --profile), else the first "autoProfile" rule that matches (a listed game
# process runs, or GPU load at or over gpuLoadPct for loadSec; held holdSec after it ends), else fan-curve.json "profile"
# (default Balanced = the fans' own curves). Over everything: the hard ceiling (CPU >= hardCeilingC, default 85 C, GPU >=
# gpuCeilingC, default 87 C, on 2 polls in a row or averaged over avgSamples polls (v1.2.4; one raw spike does not), or
# no CPU temp for 2 polls in a row): every driven fan at 100% and the laptop fan at maxRpm, whatever the profile, a pin
# or the learning says, held until both temps are ceilingReleaseC (5 C) under their limits; then each fan drops straight
# back to the speed it runs without the ceiling (v1.2.4), not a ramp-down from full speed.
$script:ctlPath = Join-Path $cfgDir 'fan-control.json'
$script:learnPath = Join-Path $cfgDir 'fan-learn.json'
$script:autoPath = Join-Path $cfgDir 'fan-auto.json'
$script:tlogPath = Join-Path $cfgDir 'thermal-log.csv'
function Get-BuiltInProfiles {
    return [ordered]@{
        Quiet = [ordered]@{ cpuTargetC = 85; gpuTargetC = 80; boardTargetC = 60; learnUpPct = 10; learnDownPct = 15
            radiator = [ordered]@{ shiftC = 5; offsetPct = -5; maxPct = 75 }; case = [ordered]@{ shiftC = 5; offsetPct = -10; maxPct = 70 }
            laptop = [ordered]@{ shiftC = 5; offsetRpm = -300; maxRpm = 4200 } }
        Balanced = [ordered]@{ cpuTargetC = 75; gpuTargetC = 78; boardTargetC = 55; learnUpPct = 10; learnDownPct = 10 }
        Cool = [ordered]@{ cpuTargetC = 75; gpuTargetC = 70; boardTargetC = 50; learnUpPct = 20; learnDownPct = 5
            radiator = [ordered]@{ shiftC = -5; offsetPct = 10; minPct = 45 }; case = [ordered]@{ shiftC = -5; offsetPct = 10; minPct = 45 }
            pump = [ordered]@{ fixedPct = 100 }; laptop = [ordered]@{ shiftC = -5; offsetRpm = 400 } }
        Game = [ordered]@{ cpuTargetC = 75; gpuTargetC = 75; boardTargetC = 55; learnUpPct = 15; learnDownPct = 5
            radiator = [ordered]@{ shiftC = -3; offsetPct = 5; minPct = 50 }; case = [ordered]@{ shiftC = -3; offsetPct = 5; minPct = 55 }
            pump = [ordered]@{ fixedPct = 100 }; laptop = [ordered]@{ offsetRpm = 200; minRpm = 3500 } }
    }
}
# the built-in auto rule (used while fan-curve.json has no "autoProfile" rules): Game while a listed game runs or the GPU
# is at 85% load or more for 20 s
# v1.2.1: Heroes of the Storm (HeroesOfTheStorm_x64, HeroesOfTheStorm) added; app\Profiles.cs DefaultGameProcesses is the twin
function Get-DefaultAutoRules {
    return @([pscustomobject]@{ profile = 'Game'; gpuLoadPct = 85
            processes = @('PathOfExile*', 'cs2', 'dota2', 'VALORANT-Win64-Shipping', 'FortniteClient-Win64-Shipping', 'r5apex*', 'eldenring', 'Cyberpunk2077', 'bg3*', 'GTA5', 'RDR2', 'witcher3', 'Overwatch', 'Diablo IV', 'helldivers2', 'HeroesOfTheStorm_x64', 'HeroesOfTheStorm') })
}
function Test-IsNum($v) { return ($v -is [int] -or $v -is [long] -or $v -is [double] -or $v -is [decimal]) }
# a number key of a profile part, held inside lo..hi; $def when absent or not a number
function Get-PNum($o, [string]$k, $def, [double]$lo, [double]$hi) {
    if ($null -eq $o) { return $def }
    $v = $o.$k
    if ($null -eq $v -or -not (Test-IsNum $v)) { return $def }
    return [double][math]::Max($lo, [math]::Min($hi, [double]$v))
}
# a profile's own curve: 2 to 16 [temp, value] points, temps 0..120 rising, values inside lo..hi never falling; else $null
function ConvertTo-PCurve($c, [double]$lo, [double]$hi) {
    if ($null -eq $c -or $c -isnot [array]) { return $null }
    $pts = New-Object System.Collections.Generic.List[object]; $prev = $null
    foreach ($p in @($c)) {
        if ($p -isnot [array] -or @($p).Count -ne 2 -or -not (Test-IsNum $p[0]) -or -not (Test-IsNum $p[1])) { return $null }
        $t = [double]$p[0]; $v = [double]$p[1]
        if ($t -lt 0 -or $t -gt 120 -or $v -lt $lo -or $v -gt $hi) { return $null }
        if ($null -ne $prev -and ($t -le $prev[0] -or $v -lt $prev[1])) { return $null }
        $a = [Array]::CreateInstance([double], 2); $a[0] = $t; $a[1] = $v; $pts.Add($a); $prev = @($t, $v)
    }
    if ($pts.Count -lt 2 -or $pts.Count -gt 16) { return $null }
    return , $pts.ToArray()
}
function ConvertTo-PRole($r, [bool]$rpm) {
    if ($rpm) { return @{ shiftC = (Get-PNum $r 'shiftC' 0.0 -20 20); offset = (Get-PNum $r 'offsetRpm' 0.0 -3000 3000); min = (Get-PNum $r 'minRpm' $null 500 10000); max = (Get-PNum $r 'maxRpm' $null 500 10000); curve = $(if ($r) { ConvertTo-PCurve $r.curve 500 10000 } else { $null }) } }
    return @{ shiftC = (Get-PNum $r 'shiftC' 0.0 -20 20); offset = (Get-PNum $r 'offsetPct' 0.0 -50 50); min = (Get-PNum $r 'minPct' $null 0 100); max = (Get-PNum $r 'maxPct' $null 0 100); curve = $(if ($r) { ConvertTo-PCurve $r.curve 0 100 } else { $null }) }
}
function ConvertTo-Profile([string]$name, $p) {
    $fx = $null
    if ($p -and $p.pump -and (Test-IsNum $p.pump.fixedPct)) { $v = [double]$p.pump.fixedPct; if ($v -eq [math]::Floor($v) -and $v -ge 60 -and $v -le 100) { $fx = [int]$v } }
    return @{ name = $name; cpuTargetC = (Get-PNum $p 'cpuTargetC' 75.0 40 95); gpuTargetC = (Get-PNum $p 'gpuTargetC' 78.0 40 95); boardTargetC = (Get-PNum $p 'boardTargetC' 55.0 30 90)
        learn = $(if ($p -and $null -ne $p.learn) { $p.learn -eq $true } else { $true })
        learnUpPct = (Get-PNum $p 'learnUpPct' 10.0 0 50); learnDownPct = (Get-PNum $p 'learnDownPct' 10.0 0 50)
        radiator = (ConvertTo-PRole $(if ($p) { $p.radiator } else { $null }) $false); case = (ConvertTo-PRole $(if ($p) { $p.case } else { $null }) $false)
        laptop = (ConvertTo-PRole $(if ($p) { $p.laptop } else { $null }) $true); pumpFixedPct = $fx }
}
# an auto rule's process name as a -like pattern that never throws: * and ? are wildcards; a name the wildcard parser
# refuses (an unbalanced [, e.g. "MyGame[x64") is matched as plain text instead (escaped); noted in $script:procPatBad and
# logged by Read-ProfileConfig after the rules are built (Write-Log writes to the output stream, so never inside the pipeline)
$script:procPatBad = New-Object System.Collections.Generic.List[string]
function ConvertTo-ProcPattern([string]$p) {
    try { [void]((New-Object System.Management.Automation.WildcardPattern($p, [System.Management.Automation.WildcardOptions]::IgnoreCase)).IsMatch('x')); return $p } catch {
        $script:procPatBad.Add($p)
        return [System.Management.Automation.WildcardPattern]::Escape($p)
    }
}
function Test-ProcMatch([string]$name, [string]$pat) {
    try { return ($name -like $pat) } catch { return ($name -ieq $pat) }
}
function Find-ProfileName([string]$n) {
    if (-not $n) { return $null }
    return @($script:profiles.get_Keys() | Where-Object { $_ -ieq $n.Trim() } | Select-Object -First 1)[0]
}
$script:profiles = [ordered]@{}; $script:profDefault = 'Balanced'; $script:autoCfg = @{ enabled = $false; rules = @() }
$script:ceilC = 85.0; $script:gpuCeilC = 87.0; $script:ceilRelC = 5.0; $script:learnCfg = $true; $script:tlogEvery = 10.0; $script:tlogMaxKB = 4096.0
$script:profCfgTime = [datetime]::MinValue; $script:profCfgBad = ''
# the profile keys of a config object: profiles, profile, autoProfile, hardCeilingC, gpuCeilingC, ceilingReleaseC, learning,
# thermalLogEverySec, thermalLogMaxKB (every number held inside its range; a profile curve that breaks a rule is ignored, logged)
function Read-ProfileConfig($c, [switch]$Quiet) {
    $bi = Get-BuiltInProfiles; $m = [ordered]@{}
    foreach ($k in $bi.Keys) { $m[$k] = $bi[$k] }
    if ($c.profiles -is [System.Management.Automation.PSCustomObject]) {
        foreach ($pp in $c.profiles.PSObject.Properties) {
            $nm = ([string]$pp.Name).Trim()
            if (-not $nm -or $pp.Value -isnot [System.Management.Automation.PSCustomObject]) { continue }
            $hit = @($m.get_Keys() | Where-Object { $_ -ieq $nm } | Select-Object -First 1)[0]
            if ($hit) { $m[$hit] = $pp.Value } else { $m[$nm] = $pp.Value }
            foreach ($r in 'radiator', 'case', 'laptop') {
                $pr = $pp.Value.$r
                if ($pr -and $null -ne $pr.curve -and $null -eq (ConvertTo-PCurve $pr.curve $(if ($r -eq 'laptop') { 500 } else { 0 }) $(if ($r -eq 'laptop') { 10000 } else { 100 }))) {
                    if (-not $Quiet) { Write-Log ('profile {0}: the {1} curve is not valid (2 to 16 [temp, value] points, temps rising, values never falling): ignored, the fan''s own curve runs' -f $nm, $r) }
                }
            }
        }
    }
    $script:profiles = [ordered]@{}
    foreach ($k in $m.get_Keys()) { $script:profiles[$k] = ConvertTo-Profile $k $m[$k] }
    $d = [string]$c.profile
    $hit = Find-ProfileName $d
    $script:profDefault = $(if ($hit) { $hit } else { 'Balanced' })
    if ($d -and -not $hit -and -not $Quiet) { Write-Log ('profile: {0} (fan-curve.json "profile") is not a profile: Balanced is the default' -f $d) }
    $a = $c.autoProfile
    $src = $(if ($a -and $null -ne $a.rules) { @($a.rules) } else { @(Get-DefaultAutoRules) })
    $rules = @(); $script:procPatBad.Clear()
    foreach ($r in $src) {
        if (-not $r) { continue }
        $ph = Find-ProfileName ([string]$r.profile)
        if (-not $ph) { if (-not $Quiet) { Write-Log ('profile: auto rule for {0} skipped (no such profile)' -f [string]$r.profile) }; continue }
        $rules += @{ profile = $ph; processes = @(@($r.processes) | Where-Object { $_ } | ForEach-Object { ([string]$_).Trim() -replace '(?i)\.exe$', '' } | Where-Object { $_ } | ForEach-Object { ConvertTo-ProcPattern $_ })
            gpuLoadPct = (Get-PNum $r 'gpuLoadPct' $null 1 100) }
    }
    if (-not $Quiet) { foreach ($bp in $script:procPatBad) { Write-Log ('profile: auto rule process {0} is not a valid wildcard ([ ] unbalanced): matched as plain text' -f $bp) } }
    $script:autoCfg = @{ enabled = $(if ($a -and $null -ne $a.enabled) { $a.enabled -eq $true } else { $true }); rules = $rules
        holdSec = (Get-PNum $a 'holdSec' 60.0 0 3600); everySec = (Get-PNum $a 'everySec' 5.0 2 60); loadSec = (Get-PNum $a 'loadSec' 20.0 0 600) }
    $script:ceilC = Get-PNum $c 'hardCeilingC' 85.0 60 100
    $script:gpuCeilC = Get-PNum $c 'gpuCeilingC' 87.0 60 100
    $script:ceilRelC = Get-PNum $c 'ceilingReleaseC' 5.0 1 20
    $script:learnCfg = $(if ($null -ne $c.learning) { $c.learning -eq $true } else { $true })
    $script:tlogEvery = Get-PNum $c 'thermalLogEverySec' 10.0 0 3600
    if ($script:tlogEvery -gt 0 -and $script:tlogEvery -lt 3) { $script:tlogEvery = 3.0 }
    $script:tlogMaxKB = Get-PNum $c 'thermalLogMaxKB' 4096.0 1 102400
    # v1.2.2: the cooling health check ("health": { enabled, persistHours, clearHours, baselineHours, baselineMinutes, fanDropPct,
    # pumpDropPct, thermalRiseC, baselineDays }; each number held inside its range, absent = the default)
    $hc = $c.health
    $script:healthCfg = @{ enabled = $(if ($hc -and $null -ne $hc.enabled) { $hc.enabled -eq $true } else { $true })
        persistHours = (Get-PNum $hc 'persistHours' 4.0 0.01 168); clearHours = (Get-PNum $hc 'clearHours' 1.0 0.01 168)
        baselineHours = (Get-PNum $hc 'baselineHours' 24.0 0 720); baselineMinutes = (Get-PNum $hc 'baselineMinutes' 30.0 1 10000)
        fanDropPct = (Get-PNum $hc 'fanDropPct' 10.0 3 80); pumpDropPct = (Get-PNum $hc 'pumpDropPct' 10.0 3 80); thermalRiseC = (Get-PNum $hc 'thermalRiseC' 5.0 1 30)
        baselineDays = (Get-PNum $hc 'baselineDays' 30.0 1 3650) }
}
# the profile keys read so that no value of an unexpected shape (a hand edit) ever stops the script: when Read-ProfileConfig
# throws, the last good profile settings stay (at start: the built-ins, as with no profile keys), logged; -RestoreAuto,
# -Calibrate, -AmbientOnce, the loop and the hard ceiling always run
function Read-ProfileConfigSafe($c, [switch]$Quiet) {
    $names = @('profiles', 'profDefault', 'autoCfg', 'ceilC', 'gpuCeilC', 'ceilRelC', 'learnCfg', 'tlogEvery', 'tlogMaxKB', 'healthCfg')
    $keep = @{}; foreach ($n in $names) { $keep[$n] = (Get-Variable -Scope Script -Name $n -ValueOnly -ErrorAction SilentlyContinue) }
    try { Read-ProfileConfig $c -Quiet:$Quiet }
    catch {
        $msg = $_.Exception.Message
        if ($keep.profiles -and $keep.profiles.get_Count() -gt 0) { foreach ($n in $names) { Set-Variable -Scope Script -Name $n -Value $keep[$n] }; $was = 'the last good profile settings stay' }
        else { Read-ProfileConfig ([pscustomobject]@{}) -Quiet; $was = 'the built-in profiles run' }
        if (-not $Quiet) { Write-Log ('profile: the profile keys of fan-curve.json could not be read ({0}): {1}' -f $msg, $was) }
    }
}
# hot reload of the profile keys: fan-curve.json changed on disk -> read again (a file that does not parse keeps the last good)
function Update-ProfileConfig {
    if ($sim -and -not $Config) { return }
    try { $t = (Get-Item -LiteralPath $cfgPath).LastWriteTimeUtc } catch { return }
    if ($t -eq $script:profCfgTime) { return }
    try { $raw = [System.IO.File]::ReadAllText($cfgPath) | ConvertFrom-Json } catch {
        if ($script:profCfgBad -ne $_.Exception.Message) { $script:profCfgBad = $_.Exception.Message; Write-Log ('profile: fan-curve.json unreadable, the last good profiles stay: {0}' -f $_.Exception.Message) }
        return
    }
    $script:profCfgTime = $t; $script:profCfgBad = ''
    if ($raw -isnot [System.Management.Automation.PSCustomObject]) { return }
    Read-ProfileConfigSafe $raw
    Limit-Trims
    Write-Log ('profile: settings read: profiles {0}; default {1}; auto {2}; ceiling CPU {3} C, GPU {4} C; learning {5}' -f (@($script:profiles.get_Keys()) -join ', '), $script:profDefault,
        $(if ($script:autoCfg.enabled) { 'on (' + (@($script:autoCfg.rules | ForEach-Object { $_.profile }) -join ', ') + ')' } else { 'off' }), $script:ceilC, $script:gpuCeilC, $(if ($script:learnCfg) { 'on' } else { 'off' }))
}

# fan-control.json (the app, the tray, the hotkey and FanCurveApp --profile write it; read again within one poll):
# { "pin": "<profile>" or null, "learning": true/false, "pins": { "<fan header>": percent 20..100 }, "pinRpm": rpm or null
# (laptop), "resetLearnAt": "<any new text clears what was learned>" }
$script:ctl = @{ pin = $null; learning = $true; pins = @{}; pinRpm = $null; resetLearnAt = '' }; $script:ctlTime = [datetime]::MinValue; $script:ctlBad = ''; $script:pinWarn = ''
function Read-ControlFile {
    if ($sim -and -not $Config) { return }
    if (-not (Test-Path -LiteralPath $script:ctlPath)) {
        if ($script:ctlTime -ne [datetime]::MinValue) { $script:ctlTime = [datetime]::MinValue; $script:ctl = @{ pin = $null; learning = $true; pins = @{}; pinRpm = $null; resetLearnAt = $script:ctl.resetLearnAt }; Write-Log 'control: fan-control.json removed: no pins, learning on' }
        return
    }
    try { $t = (Get-Item -LiteralPath $script:ctlPath).LastWriteTimeUtc } catch { return }
    if ($t -eq $script:ctlTime) { return }
    try { $raw = [System.IO.File]::ReadAllText($script:ctlPath) | ConvertFrom-Json; if ($raw -isnot [System.Management.Automation.PSCustomObject]) { throw 'not a JSON object' } } catch {
        if ($script:ctlBad -ne $_.Exception.Message) { $script:ctlBad = $_.Exception.Message; Write-Log ('control: fan-control.json unreadable, the last settings stay: {0}' -f $_.Exception.Message) }
        return
    }
    $script:ctlTime = $t; $script:ctlBad = ''
    $n = @{ pin = $null; learning = $true; pins = @{}; pinRpm = $null; resetLearnAt = '' }
    if ($raw.pin -is [string] -and $raw.pin.Trim()) { $n.pin = $raw.pin.Trim() }
    if ($null -ne $raw.learning) { $n.learning = ($raw.learning -eq $true) }
    if ($raw.pins -is [System.Management.Automation.PSCustomObject]) {
        foreach ($pp in $raw.pins.PSObject.Properties) { if (Test-IsNum $pp.Value) { $n.pins[[string]$pp.Name] = [int][math]::Round([math]::Max(20, [math]::Min(100, [double]$pp.Value))) } }
    }
    $n.pinRpm = Get-PNum $raw 'pinRpm' $null 500 10000
    if ($raw.resetLearnAt) { $n.resetLearnAt = [string]$raw.resetLearnAt }
    Write-Log ('control: pin {0}; learning {1}; fan pins {2}{3}' -f $(if ($n.pin) { $n.pin } else { 'none' }), $(if ($n.learning) { 'on' } else { 'off' }),
        $(if ($n.pins.get_Count() -gt 0) { (@($n.pins.get_Keys() | Sort-Object | ForEach-Object { '{0}={1}%' -f $_, $n.pins[$_] }) -join ', ') } else { 'none' }), $(if ($null -ne $n.pinRpm) { '; laptop fan pinned at {0} rpm' -f $n.pinRpm } else { '' }))
    $script:ctl = $n
    if ($n.resetLearnAt -and $n.resetLearnAt -ne $script:learn.resetAt) { Reset-Learning $n.resetLearnAt }
}

# what auto switching reads: the running process names (no .exe), the GPU load (%); -SimHeaders / -SimLoad: the fixture's
# "load": [ { "processes": [...], "gpuLoad": N }, ... ] per poll
function Get-GpuLoad {
    if ($script:simLd) { return $null }
    foreach ($g in @($script:gpuHw)) {
        try { $s = $g.Sensors | Where-Object { [string]$_.SensorType -eq 'Load' -and $_.Name -eq 'GPU Core' } | Select-Object -First 1; if ($s -and $null -ne $s.Value) { return [double]$s.Value } } catch {}
    }
    return $null
}
function Get-LoadNow {
    # a test run never reads the real process list (a game running on the test machine must not switch a test's profile)
    if ($sim -or $script:simLd) {
        $rows = @($(if ($script:simLd) { $script:simLd.load } else { $null }) | Where-Object { $null -ne $_ })
        if ($rows.Count -eq 0) { return @{ procs = @(); gpuLoad = $null } }
        $r = $rows[[math]::Min($script:simPoll, $rows.Count - 1)]
        return @{ procs = @(@($r.processes) | Where-Object { $_ } | ForEach-Object { ([string]$_) -replace '(?i)\.exe$', '' }); gpuLoad = $(if (Test-IsNum $r.gpuLoad) { [double]$r.gpuLoad } else { $null }) }
    }
    $names = New-Object System.Collections.Generic.List[string]
    try { foreach ($p in [System.Diagnostics.Process]::GetProcesses()) { try { $names.Add($p.ProcessName) } catch {}; $p.Dispose() } } catch {}
    return @{ procs = $names.ToArray(); gpuLoad = $script:gpuLoadNow }
}
$script:prof = $null; $script:profName = ''; $script:profWhy = ''; $script:autoHit = $null; $script:autoUntil = [datetime]::MinValue; $script:autoAt = [datetime]::MinValue; $script:autoHeld = $false
$script:loadSince = @{}; $script:simPoll = 0; $script:simLd = $null; $script:gpuLoadNow = $null; $script:cpuWNow = $null; $script:cpuMHzNow = $null; $script:cpuMaxMHzNow = $null
function Select-Profile($now) {
    Read-ControlFile
    $name = $null; $why = ''
    if ($script:ctl.pin) {
        $hit = Find-ProfileName $script:ctl.pin
        if ($hit) { $name = $hit; $why = 'pinned (app, tray, hotkey or command line)' }
        elseif ($script:pinWarn -ne $script:ctl.pin) { $script:pinWarn = $script:ctl.pin; Write-Log ('control: pin {0} is not a profile: ignored' -f $script:ctl.pin) }
    }
    if (-not $name -and $script:autoCfg.enabled -and @($script:autoCfg.rules).Count -gt 0) {
        if ($script:simLd -or ($now - $script:autoAt).TotalSeconds -ge $script:autoCfg.everySec) {
            $script:autoAt = $now
            $ld = Get-LoadNow; $hit = $null
            for ($i = 0; $i -lt @($script:autoCfg.rules).Count; $i++) {
                $r = @($script:autoCfg.rules)[$i]
                $pm = $null
                foreach ($pn in $ld.procs) { foreach ($pat in $r.processes) { if (Test-ProcMatch $pn $pat) { $pm = $pn; break } }; if ($pm) { break } }
                if ($pm) { $hit = @{ profile = $r.profile; why = ('auto: {0}.exe is running' -f $pm) }; break }
                if ($null -ne $r.gpuLoadPct -and $null -ne $ld.gpuLoad -and $ld.gpuLoad -ge $r.gpuLoadPct) {
                    if (-not $script:loadSince.ContainsKey($i)) { $script:loadSince[$i] = $now }
                    if (($now - $script:loadSince[$i]).TotalSeconds -ge $script:autoCfg.loadSec) { $hit = @{ profile = $r.profile; why = ('auto: GPU load {0:N0}% (at or over {1:N0}% for {2:N0} s)' -f $ld.gpuLoad, $r.gpuLoadPct, $script:autoCfg.loadSec) }; break }
                } else { $script:loadSince.Remove($i) }
            }
            if ($hit) { $script:autoHit = $hit; $script:autoUntil = $now.AddSeconds($script:autoCfg.holdSec); $script:autoHeld = $false }
            elseif ($script:autoHit -and $now -ge $script:autoUntil) { $script:autoHit = $null }
            elseif ($script:autoHit) { $script:autoHeld = $true }
        }
        if ($script:autoHit) {
            $name = $script:autoHit.profile; $why = $script:autoHit.why
            if ($script:autoHeld) { $why = ('{0}; held until {1} (holdSec {2:N0} s)' -f ($why -replace ' is running$', ' stopped' -replace '^auto: GPU load .*', 'auto: GPU load dropped'), $script:autoUntil.ToString('HH:mm:ss'), $script:autoCfg.holdSec) }
        }
    }
    if (-not $name) { $name = $script:profDefault; $why = $(if ($script:autoCfg.enabled -and @($script:autoCfg.rules).Count -gt 0) { 'default (fan-curve.json "profile"; no auto rule matches)' } else { 'default (fan-curve.json "profile")' }) }
    if ($name -ne $script:profName) { Write-Log ('profile: {0} -> {1} ({2})' -f $(if ($script:profName) { $script:profName } else { 'start' }), $name, $why) }
    $script:profName = $name; $script:prof = $script:profiles[$name]; $script:profWhy = $why
}

# the hard ceiling: over every profile, pin and trim
$script:ceil = $false; $script:ceilWhy = ''; $script:cpuSeen = $false; $script:cpuNullRun = 0; $script:gpuNullRun = 0
# v1.2.4: a temp at or over its limit fires the ceiling only when it holds for 2 polls in a row (6 s at 3 s polls) or its
# average over the last avgSamples polls (at least 2) is at or over the limit: one raw 3 s spike (a laptop CPU 67 -> 91
# -> 68 C) no longer runs every fan at full speed. Kept per limit: the run of polls at or over it and the last readings
$script:ceilCpuOver = 0; $script:ceilGpuOver = 0; $script:ceilCpuHist = New-Object System.Collections.Generic.List[object]; $script:ceilGpuHist = New-Object System.Collections.Generic.List[object]
# ceilReleased: true on the poll the ceiling released; ceilShadow: the laptop (single-curve) rpm the ramp would hold
# without the ceiling, kept while it holds (the main loop)
$script:ceilReleased = $false; $script:ceilShadow = $null
# v1.2.4: the last real CPU and GPU reading of this ceiling episode (from the poll it fired on), $null for a sensor not
# read since: while the ceiling holds, one poll with no reading counts as that last reading for the release (one lost poll
# during a real overheat never releases it); a sensor with no reading for 2 polls in a row (lost: the CPU then fires the
# sensor-loss ceiling) or never read in the episode (a GPU never read) does not block the release
$script:ceilCpuLast = $null; $script:ceilGpuLast = $null
# v1.2.5: ... unless that sensor caused the ceiling: a temp that fired it, or read at or over its limit while it held, holds it
# until a real reading is under the release line, however long it is not read (ceilCpuHot, ceilGpuHot). Every source of the
# ceiling and what ends it: CPU at or over its limit (2 polls, or the average): a CPU reading under the line; GPU the same: a
# GPU reading; no CPU temp for 2 polls: a CPU reading; no temp at all: a reading, and one of each sensor that was over its
# limit; the check itself failing: a check that works, with the rules above. cpuLastC, gpuLastC: the last real readings;
# ceilLoss: the ceiling is held by a temp that is not read (logged once each time, and in the status)
$script:ceilCpuHot = $false; $script:ceilGpuHot = $false; $script:cpuLastC = $null; $script:gpuLastC = $null; $script:cpuLostAt = $null; $script:gpuLostAt = $null; $script:ceilLoss = $false
# ceilSoft: only a lost sensor caused this ceiling, no temp at its limit: with every reading there it would not be on, so the
# learner goes on under it. lapLost, lapLostTxt: the laptop's temps that are not read now and count with their last reading
$script:ceilSoft = $false; $script:lapLost = ''; $script:lapLostTxt = ''; $script:lostCounts = ': the last temp goes on counting'
function Get-TempWord([string]$k) { if ($k -in @('cpu', 'gpu')) { return $k.ToUpper() }; return $k }
function Get-LostText([string]$k, $at, [double]$last) { return ('{0} not read since {1}, last {2} C' -f (Get-TempWord $k), $at.ToString('HH:mm:ss'), $last.ToString('0.0', $invC)) }
# the average of the non-null readings of the last avgSamples polls (at least 2), $null when none; adds this poll's reading
function Add-CeilReading($hist, $v) {
    $n = 4; try { $n = [int]$cfg.avgSamples } catch {}
    $n = [math]::Max(2, $n)
    if ($null -ne $v) { $hist.Add([double]$v) } else { $hist.Add($null) }
    while ($hist.Count -gt $n) { $hist.RemoveAt(0) }
    $vs = @($hist | Where-Object { $null -ne $_ })
    if ($vs.Count -eq 0) { return $null }
    return [double](($vs | Measure-Object -Average).Average)
}
# one limit: the trigger text when this poll's reading and the one before are both at or over it, or the average is
function Get-CeilTrig([string]$what, $v, $avg, [int]$run, [double]$lim) {
    $ls = $lim.ToString('0.#', $invC)
    if ($null -ne $v -and $run -ge 2) { return ('{0} {1} C at or over {2} C for {3} polls in a row' -f $what, ([double]$v).ToString('0.0', $invC), $ls, $run) }
    if ($null -ne $avg -and [double]$avg -ge $lim) { return ('{0} average {1} C at or over {2} C' -f $what, ([double]$avg).ToString('0.0', $invC), $ls) }
    return ''
}
# v1.2.5, several GPUs ($script:gpuNow, Get-GpuTemp): each GPU that caused the ceiling holds it on its own (ceilGpuKeys) until a
# real reading of that GPU is under the line; one that is not read and never was at the limit does not. ceilGpuC: the last
# real reading per GPU, ceilGpuKey: the GPU of the last temp
$script:gpuNow = $null; $script:ceilGpuC = @{}; $script:ceilGpuKeys = @{}; $script:ceilGpuKey = ''
function Update-Ceiling($cpu, $gpu) {
    $gn = $script:gpuNow; $script:gpuNow = $null
    if ($null -eq $script:ceilGpuC) { $script:ceilGpuC = @{} }; if ($null -eq $script:ceilGpuKeys) { $script:ceilGpuKeys = @{} }
    if ($null -ne $cpu) { $script:cpuSeen = $true; $script:cpuNullRun = 0; $script:cpuLastC = [double]$cpu; $script:cpuLostAt = $null } else { $script:cpuNullRun++; if ($null -eq $script:cpuLostAt) { $script:cpuLostAt = Get-Now } }
    if ($null -ne $gpu) { $script:gpuNullRun = 0; $script:gpuLastC = [double]$gpu; $script:gpuLostAt = $null } else { $script:gpuNullRun++; if ($null -eq $script:gpuLostAt) { $script:gpuLostAt = Get-Now }; if ($gn -and $null -ne $gn.c) { $script:gpuLastC = [double]$gn.c } }
    # v1.2.4: a null reading neither counts as over the limit nor resets the run (90, null, 90 fires on the second 90)
    if ($null -ne $cpu) { if ([double]$cpu -ge $script:ceilC) { $script:ceilCpuOver++ } else { $script:ceilCpuOver = 0 } }
    if ($null -ne $gpu) { if ([double]$gpu -ge $script:gpuCeilC) { $script:ceilGpuOver++ } else { $script:ceilGpuOver = 0 } }
    $cAvg = Add-CeilReading $script:ceilCpuHist $cpu
    $gAvg = Add-CeilReading $script:ceilGpuHist $gpu
    $script:ceilReleased = $false
    $trig = Get-CeilTrig 'CPU' $cpu $cAvg $script:ceilCpuOver $script:ceilC
    $gTrig = Get-CeilTrig 'GPU' $gpu $gAvg $script:ceilGpuOver $script:gpuCeilC
    $cLine = $script:ceilC - $script:ceilRelC; $gLine = $script:gpuCeilC - $script:ceilRelC
    $script:ceilCpuHot = ($null -ne $script:cpuLastC -and $script:cpuLastC -ge $cLine -and ($script:ceilCpuHot -or $trig -or ($script:ceil -and $script:cpuLastC -ge $script:ceilC)))
    if ($null -ne $gpu -and [double]$gpu -lt $gLine) { $script:ceilGpuKeys.Clear(); $script:ceilGpuC.Clear() }
    $gr = $(if ($gn) { $gn.t } elseif ($null -ne $gpu) { @{ gpu = [double]$gpu } } else { @{} })
    foreach ($k in $gr.Keys) { $script:ceilGpuC[$k] = [double]$gr[$k]; if ($null -ne $gpu -and [double]$gr[$k] -eq [double]$gpu) { $script:ceilGpuKey = $k } }
    foreach ($k in @($script:ceilGpuC.Keys)) {
        $v = $script:ceilGpuC[$k]
        if ($v -lt $gLine) { $script:ceilGpuKeys.Remove($k) }
        elseif (($gTrig -and $k -eq $script:ceilGpuKey) -or (($gTrig -or $script:ceil) -and $v -ge $script:gpuCeilC)) { $script:ceilGpuKeys[$k] = $true }
    }
    $script:ceilGpuHot = ($script:ceilGpuKeys.Count -gt 0)
    if (-not $trig) { $trig = $gTrig }
    # the sensor-loss triggers as before (no reading has no spike to ride out)
    if (-not $trig -and $script:cpuSeen -and $script:cpuNullRun -ge 2) { $trig = ('sensor loss: no CPU temp for {0} polls' -f $script:cpuNullRun) }
    elseif (-not $trig -and $null -eq $cpu -and $null -eq $gpu) { $trig = 'sensor loss: no temperature' }
    $why = $trig; $loss = ($trig -like 'sensor loss*')
    if (-not $why -and $script:ceil) {
        $cv = $(if ($null -ne $cpu) { $cpu } elseif ($script:cpuNullRun -lt 2) { $script:ceilCpuLast }); $gv = $(if ($null -ne $gpu) { $gpu } elseif ($script:gpuNullRun -lt 2) { $script:ceilGpuLast })
        $cOk = ($(if ($null -eq $cv) { -not $script:ceilCpuHot } else { [double]$cv -lt $cLine }))
        $gOk = ($(if ($null -eq $gv) { -not $script:ceilGpuHot } else { [double]$gv -lt $gLine }))
        if (-not ($cOk -and $gOk)) { $why = $script:ceilWhy }
        if ($null -eq $gpu -and $script:ceilGpuHot -and $script:gpuNullRun -ge 2) {
            $loss = $true; $why = ('no GPU temp since {0}, last read {1} C (limit {2} C): held until it reads under {3} C' -f $script:gpuLostAt.ToString('HH:mm:ss'), $script:gpuLastC.ToString('0.0', $invC), $script:gpuCeilC.ToString('0.#', $invC), $gLine.ToString('0.#', $invC))
        }
    }
    $script:ceilSoft = [bool]($why -and -not $script:ceilCpuHot -and -not $script:ceilGpuHot -and ($trig -like 'sensor loss*' -or (-not $trig -and $script:ceilSoft)))
    if ($script:ceil -and $loss -and -not $script:ceilLoss) { Write-Log ('ceiling: still on, {0}' -f $why) }
    $script:ceilLoss = $loss
    if ($why -and -not $script:ceil) { Write-Log ('ceiling: {0}: every driven fan at full speed (profile, pins and learning set aside)' -f $why) }
    elseif (-not $why -and $script:ceil) { Write-Log ('ceiling: released (temps {0} C under the limits); back to profile {1}, the fans straight back to their curve' -f $script:ceilRelC.ToString('0.#', $invC), $script:profName); $script:ceilReleased = $true }
    $script:ceil = [bool]$why
    if ($why) { $script:ceilWhy = $why }
    # the episode's last real readings: kept from the poll the ceiling fires on, cleared when it is off
    if (-not $script:ceil) { $script:ceilCpuLast = $null; $script:ceilGpuLast = $null }
    else { if ($null -ne $cpu) { $script:ceilCpuLast = [double]$cpu }; if ($null -ne $gpu) { $script:ceilGpuLast = [double]$gpu } }
}

# learned state (fan-learn.json): trims per profile and fan (percent added to the profile's curve), the sensitivity table
# per fan ("<load bin>|<percent bin>" -> [steady temp, samples]) and the settle time per fan (s after a 5% step until the
# temp holds still)
$script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; targets = @{}; resetAt = '' }; $script:learnDirty = $false; $script:learnSavedAt = [datetime]::MinValue
function Read-LearnFile {
    if (-not (Test-Path -LiteralPath $script:learnPath)) { Write-Log 'learn: no fan-learn.json yet: learning starts fresh'; return }
    try {
        $j = [System.IO.File]::ReadAllText($script:learnPath) | ConvertFrom-Json
        if ($null -eq $j -or $j -isnot [psobject]) { throw 'not a JSON object' }
        $l = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; targets = @{}; resetAt = [string]$j.resetAt }
        if ($j.trims) { foreach ($p in $j.trims.PSObject.Properties) { $l.trims[$p.Name] = @{}; foreach ($f in $p.Value.PSObject.Properties) { if (Test-IsNum $f.Value) { $l.trims[$p.Name][$f.Name] = [double][math]::Max(-50, [math]::Min(50, [double]$f.Value)) } } } }
        if ($j.sens) { foreach ($f in $j.sens.PSObject.Properties) { $l.sens[$f.Name] = @{}; foreach ($b in $f.Value.PSObject.Properties) { $v = @($b.Value); if ($v.Count -eq 2 -and (Test-IsNum $v[0]) -and (Test-IsNum $v[1])) { $l.sens[$f.Name][$b.Name] = @([double]$v[0], [int]$v[1]) } } } }
        # v1.2.1: a settle time over 300 s kept by 1.2.0 (1751 s on a spiky CPU) is not a settle time: dropped, measured again
        if ($j.tau) { foreach ($f in $j.tau.PSObject.Properties) { if ((Test-IsNum $f.Value) -and [double]$f.Value -ge 0 -and [double]$f.Value -le 300) { $l.tau[$f.Name] = [double]$f.Value } } }
        # v1.2.5: the targets each fan's trim and floor were learned against (profile -> fan -> cpu / gpu / board C)
        if ($j.targets) { foreach ($p in $j.targets.PSObject.Properties) { $l.targets[$p.Name] = @{}; foreach ($f in $p.Value.PSObject.Properties) { $m = @{}; foreach ($s in @($f.Value.PSObject.Properties)) { if (Test-IsNum $s.Value) { $m[$s.Name] = [double]$s.Value } }; if ($m.get_Count() -gt 0) { $l.targets[$p.Name][$f.Name] = $m } } } }
        # v1.2.2: the floors (the quietest trim that held the target, per profile and fan; 0 or under, a 1.2.1 file has none)
        # v1.2.5: a floor with no target on record (written by 1.2.2 to 1.2.4) is dropped: it may belong to another target
        $noTgt = 0
        if ($j.floors) { foreach ($p in $j.floors.PSObject.Properties) { $l.floors[$p.Name] = @{}; foreach ($f in $p.Value.PSObject.Properties) { if (Test-IsNum $f.Value) { if (-not ($l.targets[$p.Name] -and $l.targets[$p.Name].ContainsKey($f.Name))) { $noTgt++; continue }; $l.floors[$p.Name][$f.Name] = [double][math]::Max(-50, [math]::Min(0, [double]$f.Value)) } } } }
        $script:learn = $l
        Write-Log ('learn: fan-learn.json read: {0} trim(s), {1} fan(s) with a sensitivity table, {2} floor(s)' -f [int](@($l.trims.get_Values() | ForEach-Object { $_.get_Count() }) | Measure-Object -Sum).Sum, $l.sens.get_Count(), [int](@($l.floors.get_Values() | ForEach-Object { $_.get_Count() }) | Measure-Object -Sum).Sum)
        if ($noTgt -gt 0) { Write-Log ('learn: {0} floor(s) from an older version dropped (no target on record for them): learned again' -f $noTgt) }
    } catch {
        Write-Log ('learn: fan-learn.json unreadable ({0}): learning starts fresh; the file is kept as fan-learn.json.bad' -f $_.Exception.Message)
        try { Move-Item -LiteralPath $script:learnPath -Destination ($script:learnPath + '.bad') -Force } catch {}
    }
}
function Save-LearnFile {
    if ($sim -and -not $Config) { return }
    $o = [ordered]@{ version = 1; at = (Get-Now).ToString('yyyy-MM-ddTHH:mm:ss'); resetAt = $script:learn.resetAt
        note = 'written by fan-curve.ps1: what the learner found (trims per profile and fan in percent, steady temp per load and percent bin, settle seconds, floors per profile and fan in percent, the targets in C they were learned against). Reset learning in the app clears it.'
        trims = [ordered]@{}; sens = [ordered]@{}; tau = [ordered]@{}; floors = [ordered]@{}; targets = [ordered]@{} }
    foreach ($p in $script:learn.trims.get_Keys()) { $o.trims[$p] = [ordered]@{}; foreach ($f in $script:learn.trims[$p].get_Keys()) { $o.trims[$p][$f] = [math]::Round($script:learn.trims[$p][$f], 1) } }
    foreach ($f in $script:learn.sens.get_Keys()) { $o.sens[$f] = [ordered]@{}; foreach ($b in $script:learn.sens[$f].get_Keys()) { $v = $script:learn.sens[$f][$b]; $a = [Array]::CreateInstance([object], 2); $a[0] = [math]::Round($v[0], 2); $a[1] = [int]$v[1]; $o.sens[$f][$b] = $a } }
    foreach ($f in $script:learn.tau.get_Keys()) { $o.tau[$f] = [math]::Round($script:learn.tau[$f], 0) }
    if ($script:learn.floors) { foreach ($p in $script:learn.floors.get_Keys()) { if ($script:learn.floors[$p].get_Count() -eq 0) { continue }; $o.floors[$p] = [ordered]@{}; foreach ($f in $script:learn.floors[$p].get_Keys()) { $o.floors[$p][$f] = [math]::Round($script:learn.floors[$p][$f], 1) } } }
    if ($script:learn.targets) { foreach ($p in $script:learn.targets.get_Keys()) { if ($script:learn.targets[$p].get_Count() -eq 0) { continue }; $o.targets[$p] = [ordered]@{}; foreach ($f in $script:learn.targets[$p].get_Keys()) { $o.targets[$p][$f] = [ordered]@{}; foreach ($k in @($script:learn.targets[$p][$f].get_Keys() | Sort-Object)) { $o.targets[$p][$f][$k] = $script:learn.targets[$p][$f][$k] } } } }
    try { Write-JsonAtomic $script:learnPath $o 6; $script:learnDirty = $false; $script:learnSavedAt = Get-Now } catch { Write-Log ('learn: fan-learn.json write failed: {0}' -f $_.Exception.Message) }
}
# Reset learning (the app writes a new fan-control.json resetLearnAt): every trim, table, settle time and floor cleared;
# nothing else changes (the fans, the profile, the pins, the thermal log and the status files go on as before)
function Reset-Learning([string]$at) {
    $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; targets = @{}; resetAt = $at }
    foreach ($h in $script:hdrs) { $h.lr = $null }
    $script:lapLr = $null
    $script:learnDirty = $true
    Write-Log ('learn: reset ({0}): every trim, sensitivity table, settle time and floor cleared' -f $at)
    Save-LearnFile
}
# the active profile's trim for a fan, always inside the profile's +learnUpPct / -learnDownPct (a trim learned under a
# wider bound, or kept in fan-learn.json from before the bound was lowered, is clamped here at use time and the clamped
# value kept; no log here: this returns a value, Limit-Trims logs)
function Get-Trim([string]$fan) {
    $t = $script:learn.trims[$script:profName]
    if (-not ($t -and $t.ContainsKey($fan))) { return 0.0 }
    $v = [double]$t[$fan]; $p = $script:prof
    if (-not $p) { return $v }
    $c = [double][math]::Max(-[double]$p.learnDownPct, [math]::Min([double]$p.learnUpPct, $v))
    if ($c -ne $v) { $t[$fan] = $c; $script:learnDirty = $true }
    return $c
}
# every stored trim inside its own profile's current bounds: after fan-learn.json is read and after the profile keys of
# fan-curve.json are read again (a bound lowered in the app or by hand); each clamp logged and saved
function Limit-Trims {
    if (-not $script:profiles) { return }
    foreach ($pn in @($script:learn.trims.get_Keys())) {
        $p = $script:profiles[[string]$pn]; if (-not $p) { continue }
        $t = $script:learn.trims[$pn]
        foreach ($f in @($t.get_Keys())) {
            $v = [double]$t[$f]; $c = [double][math]::Max(-[double]$p.learnDownPct, [math]::Min([double]$p.learnUpPct, $v))
            if ($c -ne $v) {
                $t[$f] = $c; $script:learnDirty = $true
                Write-Log ('learn: trim {0} ({1}) {2}% -> {3}%: inside the profile limits +{4}% / -{5}%' -f $f, $pn, $v.ToString('+0.#;-0.#;0', $invC), $c.ToString('+0.#;-0.#;0', $invC), ([double]$p.learnUpPct).ToString('0.#', $invC), ([double]$p.learnDownPct).ToString('0.#', $invC))
            }
        }
    }
}
function Set-Trim([string]$fan, [double]$v) {
    if (-not $script:learn.trims.ContainsKey($script:profName)) { $script:learn.trims[$script:profName] = @{} }
    $script:learn.trims[$script:profName][$fan] = $v; $script:learnDirty = $true
}
function Get-LearnOffWhy {
    if (-not $script:learnCfg) { return 'off in fan-curve.json ("learning": false)' }
    if (-not $script:ctl.learning) { return 'off in the app (fan-control.json "learning": false)' }
    if ($script:prof -and -not $script:prof.learn) { return ('off for profile {0} ("learn": false)' -f $script:profName) }
    return ''
}
function Test-LearnOn { return [bool]($script:prof -and -not (Get-LearnOffWhy)) }
function Get-SensKey($load, [double]$pct, [int]$add = 0) {
    $lb = $(if ($null -eq $load) { 'na' } else { [string]([int]([math]::Floor([double]$load / 20.0) * 20)) })
    return ('{0}|{1}' -f $lb, ([int]([math]::Round($pct / 10.0, [MidpointRounding]::AwayFromZero) * 10) + $add))
}
function Add-Sens([string]$fan, $load, [double]$pct, [double]$temp) {
    if (-not $script:learn.sens.ContainsKey($fan)) { $script:learn.sens[$fan] = @{} }
    $k = Get-SensKey $load $pct; $t = $script:learn.sens[$fan]
    if ($t.ContainsKey($k)) { $v = $t[$k]; $t[$k] = @(($v[0] + 0.1 * ($temp - $v[0])), [int][math]::Min(9999, $v[1] + 1)) } else { $t[$k] = @($temp, 1) }
    $script:learnDirty = $true
}
# the C one more 10% of this fan buys at this load (steady temp at this percent bin minus at the next one up), $null until
# both bins have 3 or more steady samples
function Get-SensGain([string]$fan, $load, [double]$pct) {
    $t = $script:learn.sens[$fan]; if (-not $t) { return $null }
    $a = $t[(Get-SensKey $load $pct)]; $b = $t[(Get-SensKey $load $pct 10)]
    if ($null -eq $a -or $null -eq $b -or $a[1] -lt 3 -or $b[1] -lt 3) { return $null }
    # the two were read under different heat: a table that says more fan makes it hotter says nothing
    $g = [double]($a[0] - $b[0]); if ($g -gt 0) { return $g }; return $null
}
# the learner for one fan, each poll. $err = how far the hottest of its source temps is over its target (C), $pct = the
# percent set (0..100 of its range), $temp = the source temp, $load = the load bin source ($null = unknown), $atMax /
# $atMin = the profile curve plus the trim already reaches the fan's max / min. A 60 s steady window (percent within 2,
# temp within 1 C) adds to the sensitivity table and gives the settle time after a step of 5% or more (v1.2.1: a steady
# window found more than 300 s after the step is not a settle time and is not kept). Every settle time (20 to 120 s, 30 s
# until one is known) the mean error decides: over target by more than 1 C -> a trim under 0 steps back toward 0 by
# Get-BackStep (v1.2.2), but only while the 30 s window is not full yet (after that the any-poll guard below owns a trim
# under 0: a decision over a short settle time can be one X3D burst), a trim at or over 0 goes up 1 to 4% (every 30 s at the
# latest while the 30 s mean is 3 C or more over); under target by more than 3 C -> trim down 1%
# (quieter), never under the fan's floor; back under target by more than 1 C with a trim over 0 -> down 1%; else it
# holds. Bounds: +learnUpPct / -learnDownPct of the active profile.
# v1.2.1: the any-poll guard reads the sustained error, not one sample (an X3D Tctl jumps 5 to 10 C for a few seconds on
# every short load burst and falls back just as fast; 1.2.0 wiped each 1% step on such a burst, so no trim was kept).
# v1.2.2: the any-poll guard steps back in proportion instead of a full jump to 0. 1.2.1 put a trim under 0 straight back
# to 0 whenever the 30 s mean went over the target, so under a varying load the trim saw-toothed (-1, -2 ... -6, back to
# 0, down again), while the last 20% of radiator fan buys 0 to 1 C. Now, at any poll, with the trim under 0:
#   - the mean error of the samples of the last 20 s (learnHardSec), and at least the last 3 samples (learnHardMinN:
#     two polls), 3 C or more over the target (learnHardC) -> trim back to 0 at once and the floor at 0. A temp held
#     3 C or more over from one sample on is back to 0 at the first sample from which the sample before it is more than
#     20 s old and that is at least two polls after it: within 20 s at intervalSec 1 to 10 s (3 s polls: 18 s) and after
#     at most two polls (2 x intervalSec) at 10 to 30 s (12 s: 24 s, 15 s: 30 s), so always within max(24 s, 2 polls);
#     sooner the further over;
#   - else the mean error of the last 30 s (learnSustainSec) over the target (more than 0 C) -> step back by
#     Get-BackStep, at most once per 30 s (how far: the C over; how long: each further step back while it stays over
#     takes a bigger part of what is left).
# Each step back (any poll or decision) sets the fan's floor for the active profile (kept in fan-learn.json) to the new
# trim: the quietest trim known to hold the target under the loads seen, so the learner settles there instead of walking
# down into the next overshoot. The floor relaxes 1% after 30 min (learnFloorSec) in which every 30 s mean stayed 2 C or
# more under the target (learnQuietC), and is cleared after 10 min (learnIdleSec) in which every one stayed 6 C or more
# under it (learnIdleC: an idle PC goes quiet again). A burst whose 30 s mean stays under the target changes nothing. The hard
# ceiling stays the guard (every fan at full speed at hardCeilingC for 2 polls, v1.2.4); a profile switch reads the window again
# against the new targets and starts a new overshoot count and quiet clock.
# v1.2.5: a target edited (up or down, also while the task was off or another profile ran: fan-learn.json "targets" says
# what each fan learned against) drops the fan's floor. After a raise the trim walks down fast for learnRetargetSec: while
# the 30 s mean stays more than learnRetargetC under the new target, 2 to 5% (the C under) once per 30 s, a trim over 0 by
# half at least, so the fans are slower within 2 min, not after an hour. The guards above run first at every poll; the
# first step back they make ends the fast walk. Never past the profile's limits, and only while the raised profile runs
# v1.2.5: $lost = the source temps not read now ('' = all read); their last readings are in $err, $temp and $srcT. Then every
# guard, step back and step up runs as with them read, and every slower step waits until all are read again (the clocks that
# relax the floor stand still). $stale = $temp itself is such a last reading: nothing goes into the sensitivity table from
# it. The table is for the status only: its temps were read under different heat, so it never holds a step up
# Well over the CPU or GPU target: see Step-Rush
$script:learnRushC = 5.0
$script:learnRushSec = 20.0
$script:learnRushKeepSec = 90.0
$script:learnRushLongSec = 300.0
$script:learnRushLongPart = 0.25
$script:learnRetargetSec = 300.0
$script:learnRetargetC = 1.0
$script:learnSustainSec = 30.0
$script:learnHardSec = 20.0
$script:learnHardC = 3.0
$script:learnHardMinN = 3
$script:learnFloorSec = 1800.0
$script:learnQuietC = 2.0
$script:learnIdleSec = 600.0
$script:learnIdleC = 6.0
# v1.2.2 (time-based): the lowest and the mean error of the samples taken in the last $sec seconds (default
# learnSustainSec; a sample $sec or less old counts, an older one never does) and at least the newest $minN samples
# (so a long poll still reads more than one sample: 2 for the 30 s mean, 3 = two polls for the 20 s guard); $null until
# the readings reach back $sec seconds and hold $minN samples (after a start, a restart or a gap). The window is set in
# seconds, never in polls, so it means the same at every intervalSec (1 to 30 s)
function Get-SustainedErr($st, $now, [double]$sec = 0, [int]$minN = 2) {
    if ($sec -le 0) { $sec = $script:learnSustainSec }
    $minN = [math]::Max(1, $minN)
    if ($st.win.Count -lt $minN -or ($now - $st.win[0][0]).TotalSeconds -lt $sec) { return $null }
    $from = $st.win.Count - $minN
    for ($i = 0; $i -lt $st.win.Count; $i++) { if (($now - $st.win[$i][0]).TotalSeconds -le $sec + 0.001) { $from = [math]::Min($from, $i); break } }
    $lo = $null; $sum = 0.0; $n = 0
    for ($i = $from; $i -lt $st.win.Count; $i++) {
        $e = $st.win[$i][3]; if ($null -eq $e) { continue }
        if ($null -eq $lo -or [double]$e -lt $lo) { $lo = [double]$e }
        $sum += [double]$e; $n++
    }
    if ($n -eq 0) { return $null }
    return @{ lo = $lo; mean = $sum / $n }
}
# v1.2.2: the step back of a trim under 0 on an overshoot, in proportion to how far and how long it is over: the part
# (C over / learnHardC) x (1 + the step backs already made in this overshoot) of the trim, at most all of it, and at
# least ceil(C over) % (C over read to 0.1 C), never past 0. A trim of -20% held 0.5 C over: +4%, +6%, +5%, +4%, +1%
# (30 s apart) = back to 0 after 2 min; 1.5 C over: +10%, then the rest 30 s later; 3 C or more over: all of it
function Get-BackStep([double]$trim, [double]$over, [int]$n) {
    $o = [math]::Max(0.0, [math]::Round($over, 1))
    $part = [math]::Min(1.0, $o * (1 + [math]::Max(0, $n)) / $script:learnHardC)
    $s = [math]::Max([math]::Max(1.0, [math]::Ceiling($o)), [math]::Ceiling([math]::Round(-$trim * $part, 6)))
    return [double][math]::Max(0.0, [math]::Min(-$trim, $s))
}
# v1.2.2: the fan's floor under the active profile (the quietest trim that held the target), $null = none
function Get-Floor([string]$fan) {
    if (-not $script:learn.floors) { return $null }
    $f = $script:learn.floors[$script:profName]
    if ($f -and $f.ContainsKey($fan)) { return [double]$f[$fan] }
    return $null
}
function Set-Floor([string]$fan, $v) {
    if ($null -eq $script:learn.floors) { $script:learn.floors = @{} }
    if (-not $script:learn.floors.ContainsKey($script:profName)) { $script:learn.floors[$script:profName] = @{} }
    if ($null -eq $v) { [void]$script:learn.floors[$script:profName].Remove($fan) } else { $script:learn.floors[$script:profName][$fan] = [double]$v }
    $script:learnDirty = $true
}
# v1.2.5: this fan's own targets now (cpu / gpu / board, from its source temps) against the ones it learned with; a change
# drops the floor and, when a target went up, starts the fast walk down ($st.fastFrom)
function Update-LearnTargets($st, [string]$key, $srcT, $now) {
    if ($null -eq $srcT) { return }
    if ($null -eq $script:learn.targets) { $script:learn.targets = @{} }
    if (-not $script:learn.targets.ContainsKey($script:profName)) { $script:learn.targets[$script:profName] = @{} }
    $tp = $script:learn.targets[$script:profName]
    if (-not $tp.ContainsKey($key)) { $tp[$key] = @{} }
    $had = $tp[$key]; $said = @(); $up = $false
    foreach ($k in @($srcT.Keys)) {
        $kind = $(if ($k -like 'cpu*') { 'cpu' } elseif ($k -like 'gpu*') { 'gpu' } else { 'board' })
        $t = Get-SourceTarget ([string]$k)
        if ($had.ContainsKey($kind) -and [double]$had[$kind] -eq $t) { continue }
        if ($had.ContainsKey($kind)) { $said += ('{0} {1} -> {2} C' -f $kind, ([double]$had[$kind]).ToString('0.#', $invC), $t.ToString('0.#', $invC)); if ($t -gt [double]$had[$kind]) { $up = $true } }
        $had[$kind] = $t; $script:learnDirty = $true
    }
    if ($said.Count -eq 0) { return }
    $fl = Get-Floor $key
    if ($null -ne $fl) { Set-Floor $key $null }
    $st.fastFrom = $(if ($up) { $now } else { $null })
    Write-Log ('learn: {0} ({1}): target {2}{3}{4}' -f $key, $script:profName, ($said -join ', '), $(if ($null -ne $fl) { (': the floor {0}% of the old target is dropped' -f $fl.ToString('+0.#;-0.#;0', $invC)) } else { '' }), $(if ($up) { '; slowing the fan while it stays under' } else { '' }))
}
# a fan's percent as the owner reads it: the one fan of a laptop has a speed
function Get-SpeedText([double]$pct) {
    if ($script:perHeader) { return ('{0}%' -f [math]::Round($pct).ToString($invC)) }
    return ('{0} rpm' -f ([math]::Round(($minRpm + $pct * [math]::Max(100, $maxRpm - $minRpm) / 100.0) / 100.0) * 100).ToString($invC))
}
function Get-MaxText([string]$over, [double]$top) {
    if ($top -ge 100) { return ('at full speed, still {0} C over: more fan cannot cool it further' -f $over) }
    return ('at the highest speed set for this fan ({0}), still {1} C over' -f (Get-SpeedText $top), $over)
}
# how long a reading stays in the window: at least 3 of them, whatever intervalSec is
function Get-KeepSec {
    $s = $(if ($SimStepSec -gt 0) { [double]$SimStepSec } else { [math]::Min(3600.0, [math]::Max(1.0, [double][int]$cfg.intervalSec)) })
    return [math]::Max(75.0, 2.5 * $s)
}
# only bursts in the last learnRushLongSec: over the target for no more than a part of it, and under it on average? No, until the
# readings reach back that far. A load that is there half of the time is none of them: the fan stays up for it
function Test-OnlyBursts($st, $now) {
    $t = $(if ($st.win.Count -gt 0) { $st.win[$st.win.Count - 1][4] } else { $null }); if ($null -eq $t) { return $false }
    $x = Get-SourceErr @(@($t.Keys) | Where-Object { [string]$_ -like 'cpu*' -or [string]$_ -like 'gpu*' }) $t; if ($null -eq $x) { return $false }
    $l = $st.long
    if ($l.Count -gt 0 -and ($now - $l[$l.Count - 1][0]).TotalSeconds -gt (Get-KeepSec)) { $l.Clear() }
    $l.Add(@($now, [double]$x))
    while ($l.Count -gt 1 -and ($now - $l[1][0]).TotalSeconds -ge $script:learnRushLongSec) { $l.RemoveAt(0) }
    if (($now - $l[0][0]).TotalSeconds -lt $script:learnRushLongSec) { return $false }
    $sum = 0.0; $over = 0; foreach ($q in $l) { $sum += $q[1]; if ($q[1] -gt 0) { $over++ } }
    return (($sum / $l.Count) -lt -1 -and $over -le $l.Count * $script:learnRushLongPart)
}
# how far the CPU or the GPU was over its own target in the last $sec seconds, at least the newest 3 readings; the board's
# target is left out: some board sensor is over it on many PCs, whatever a fan does. $null = not enough readings
function Get-OverErrs($st, $now, [double]$sec) {
    $minN = $script:learnHardMinN
    if ($st.win.Count -lt $minN -or ($now - $st.win[0][0]).TotalSeconds -lt $sec) { return $null }
    $from = $st.win.Count - $minN
    for ($i = 0; $i -lt $st.win.Count; $i++) { if (($now - $st.win[$i][0]).TotalSeconds -le $sec + 0.001) { $from = [math]::Min($from, $i); break } }
    $e = New-Object System.Collections.Generic.List[double]
    for ($i = $from; $i -lt $st.win.Count; $i++) {
        $t = $st.win[$i][4]; if ($null -eq $t) { continue }
        $x = Get-SourceErr @(@($t.Keys) | Where-Object { [string]$_ -like 'cpu*' -or [string]$_ -like 'gpu*' }) $t
        if ($null -ne $x) { $e.Add([double]$x) }
    }
    if ($e.Count -eq 0) { return $null }
    return , $e.ToArray()
}
# Well over the target (learnRushC: most readings of learnRushSec, or the mean of 30 s) for longer than a spike: the fan goes
# up by 1 to 3% a second to its real maximum, whatever the profile's offset and learnUpPct are ($st.push, on top of the trim,
# never saved). maxPct / maxRpm, a pin and learning off hold. What it added stays until it was under the target for
# learnRushKeepSec, so heat that comes and goes finds the fan still up, then goes 1 to 5% per 30 s. Where only bursts come
# again and again, learnRushLongSec that were mostly under the target let it go 1 to 2% per 30 s
function Step-Rush($st, [string]$key, [double]$pct, [bool]$atMax, [double]$top, $now, [string]$lost) {
    $bursts = Test-OnlyBursts $st $now
    $e = Get-OverErrs $st $now $script:learnRushSec; if ($null -eq $e) { return }
    $h = Get-OverErrs $st $now $script:learnSustainSec
    $half = $(if ($null -ne $h) { ($h | Measure-Object -Sum).Sum / $h.Count } else { $null })
    $last = $e[$e.Count - 1]; $recent = ($e | Measure-Object -Sum).Sum / $e.Count
    $srt = [double[]]$e.Clone(); [array]::Sort($srt); $most = $srt[[int][math]::Floor($srt.Count / 3)]
    $level = $(if ($most -ge $script:learnRushC) { $most } elseif ($null -ne $half) { $half } else { 0.0 })
    if ($recent -gt 0) { $st.hotAt = $now }
    $cool = ($null -eq $st.hotAt -or ($now - $st.hotAt).TotalSeconds -ge $script:learnRushKeepSec)
    if ($cool) { $st.told = $false }
    $due = ($null -eq $st.pushAt -or ($now - $st.pushAt).TotalSeconds -ge $script:learnSustainSec)
    $up = [double]$script:prof.learnUpPct
    if ($level -ge $script:learnRushC) {
        if (-not $st.told) { $st.told = $true; Write-Log ('learn: {0} ({1}): {2} C over target and it lasts: fan up fast, to its maximum if needed' -f $key, $script:profName, $level.ToString('0.0', $invC)) }
        $st.hot = $true; $add = 0.0
        if (-not $atMax -and $last -gt 0) {
            $dt = $(if ($st.win.Count -ge 2) { [math]::Min($script:learnSustainSec, ($now - $st.win[$st.win.Count - 2][0]).TotalSeconds) } else { 0.0 })
            $add = [math]::Min(3.0, [math]::Max(1.0, $level / $script:learnRushC)) * $dt
            $st.push = [math]::Min(100.0, $st.push + $add); $st.pushAt = $now
        }
        $over = $level.ToString('0', $invC)
        $st.why = $(if ($atMax) { Get-MaxText $over $top } else { '{0} C over target: fan up to {1}' -f $over, (Get-SpeedText ([math]::Min($top, $pct + $add))) })
    }
    elseif ($st.hot) {
        $st.hot = $false; $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now
        $st.why = ('cooling down ({0} C {1} target): the fan stays up for now' -f [math]::Abs($recent).ToString('0.0', $invC), $(if ($recent -ge 0) { 'over' } else { 'under' }))
    }
    elseif ($null -ne $half -and $half -ge $script:learnHardC -and -not $atMax -and $due -and (Get-Trim $key) -ge $up) {
        # over by less, with all of the trim used: past the profile's limit too, at the learner's own pace
        $add = [math]::Min(4.0, [math]::Max(1.0, [math]::Round($half)))
        $st.push = [math]::Min(100.0, $st.push + $add); $st.pushAt = $now
        $st.why = ('{0} C over target: +{1}%, more than the profile''s +{2}%' -f $half.ToString('0.0', $invC), $add.ToString($invC), $up.ToString($invC))
        Write-Log ('learn: {0} ({1}): {2}' -f $key, $script:profName, $st.why)
    }
    elseif ($null -ne $half -and $half -lt -1 -and $st.push -gt 0 -and $due -and -not $lost -and ($cool -or $bursts)) {
        $less = [math]::Min($st.push, $(if ($half -gt -3) { 1.0 } else { [math]::Min($(if ($cool) { 5.0 } else { 2.0 }), [math]::Max(2.0, [math]::Ceiling(-$half))) }))
        $st.push -= $less; $st.pushAt = $now
        $st.why = ('back under target ({0} C): -{1}%' -f (-$half).ToString('0.0', $invC), $less.ToString('0.#', $invC))
        Write-Log ('learn: {0} ({1}): {2}; {3}% of the extra speed left' -f $key, $script:profName, $st.why, $st.push.ToString('0.#', $invC))
    }
}
# the extra percent of Step-Rush now; a pin and learning off end it, and so does another profile whose target is not exceeded;
# one that is still over it also gets what the last one had learned by now, so the switch does not slow a fan that is needed
function Get-Push($lr, [string]$key) {
    if (-not $lr) { return 0.0 }
    $pinned = $(if ($script:perHeader) { $null -ne $script:ctl.pins[$key] } else { $null -ne $script:ctl.pinRpm })
    $end = $pinned -or -not (Test-LearnOn)
    if (-not $end -and [string]$lr.pushProf -ne [string]$script:profName) {
        $t = $(if ($lr.win.Count -gt 0) { $lr.win[$lr.win.Count - 1][4] } else { $null })
        $x = $(if ($null -ne $t) { Get-SourceErr @($t.Keys) $t } else { $null })
        $end = ($null -eq $x -or $x -le 0)
    }
    if ($end) { $lr.push = 0.0; $lr.hot = $false; $lr.hotAt = $null; $lr.told = $false }
    elseif ([string]$lr.pushProf -ne [string]$script:profName -and ($lr.hot -or $lr.push -gt 0)) {
        $t = $script:learn.trims[[string]$lr.pushProf]; $was = $(if ($t -and $t.ContainsKey($key)) { [double]$t[$key] } else { 0.0 })
        $lr.push = [math]::Min(100.0, $lr.push + [math]::Max(0.0, $was - (Get-Trim $key)))
    }
    $lr.pushProf = [string]$script:profName
    return [double]$lr.push
}
# $top: the fan's highest percent here
function Step-Learn($st, [string]$key, [double]$err, [double]$pct, [double]$temp, $load, [bool]$atMax, [bool]$atMin, $now, $srcT = $null, [string]$lost = '', [bool]$stale = $false, [double]$top = 100) {
    Step-Trim $st $key $err $pct $temp $load $atMax $atMin $now $srcT $lost $stale $top
    Step-Rush $st $key $pct $atMax $top $now $lost
}
function Step-Trim($st, [string]$key, [double]$err, [double]$pct, [double]$temp, $load, [bool]$atMax, [bool]$atMin, $now, $srcT, [string]$lost, [bool]$stale, [double]$top) {
    $st.gain = Get-SensGain $key $load $pct; $st.lost = $lost
    if ($lost -and $null -ne $st.fastSeen) { $gap = $now - $st.fastSeen; foreach ($c in 'quietFrom', 'idleFrom') { if ($null -ne $st[$c]) { $st[$c] = $st[$c] + $gap } } }
    # v1.2.1: the window's errors are read against the active profile's targets. After a profile switch (Quiet -> Game) or
    # a target edit, each kept sample is read again against the new targets from its own source temps, so the 30 s mean is
    # right at the first poll after it (a temp held over the new target steps a trim under 0 back at once, not up to 30 s
    # late); the mean of the decision under way starts over (v1.2.2: so do the overshoot count and the floor's quiet clock)
    # v1.2.5: the fast walk down belongs to the profile whose target was raised: a switch sets it aside with the time it has
    # run, and it goes on when that profile runs again; it never slows the fan under another profile
    if ([string]$st.fastProf -ne [string]$script:profName) {
        if ($null -eq $st.fastKept) { $st.fastKept = @{} }
        if ($st.fastProf -and $null -ne $st.fastFrom) { $st.fastKept[[string]$st.fastProf] = ($st.fastSeen - $st.fastFrom).TotalSeconds }
        $ran = $st.fastKept[[string]$script:profName]; [void]$st.fastKept.Remove([string]$script:profName)
        $st.fastFrom = $(if ($null -ne $ran) { $now.AddSeconds(-$ran) } else { $null }); $st.fastProf = [string]$script:profName
    }
    $st.fastSeen = $now
    Update-LearnTargets $st $key $srcT $now
    $tsig = '{0}|{1}|{2}|{3}' -f $script:profName, $script:prof.cpuTargetC, $script:prof.gpuTargetC, $script:prof.boardTargetC
    if ($null -ne $st.tsig -and $st.tsig -ne $tsig) {
        foreach ($w in $st.win) { $w[3] = $(if ($null -ne $w[4] -and $w[4].Count -gt 0) { Get-SourceErr @($w[4].Keys) $w[4] } else { $null }) }
        $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now; $st.backN = 0; $st.backAt = $null; $st.quietFrom = $null; $st.idleFrom = $null; $st.hotAt = $null; $st.long.Clear()
        Write-Log ('learn: {0} ({1}): targets changed: the last {2:N0} s read again against them' -f $key, $script:profName, $script:learnSustainSec)
    }
    $st.tsig = $tsig
    $st.win.Add(@($now, $temp, $pct, $err, $srcT, $stale))
    while ($st.win.Count -gt 1 -and ($now - $st.win[0][0]).TotalSeconds -gt (Get-KeepSec)) { $st.win.RemoveAt(0) }
    if ($null -ne $st.lastPct -and [math]::Abs($pct - $st.lastPct) -ge 5) { $st.changeAt = $now }
    $st.lastPct = $pct
    $first = $st.win[0]
    if (($now - $first[0]).TotalSeconds -ge 60) {
        $tMin = 999.0; $tMax = -999.0; $pMin = 999.0; $pMax = -999.0; $sum = 0.0; $anyStale = $false
        foreach ($w in $st.win) { if ($w[5]) { $anyStale = $true }; $tv = [double]$w[1]; $pv = [double]$w[2]; $sum += $tv; if ($tv -lt $tMin) { $tMin = $tv }; if ($tv -gt $tMax) { $tMax = $tv }; if ($pv -lt $pMin) { $pMin = $pv }; if ($pv -gt $pMax) { $pMax = $pv } }
        if (($tMax - $tMin) -le 1.0 -and ($pMax - $pMin) -le 2) {
            if (-not $anyStale) { Add-Sens $key $load $pct ($sum / $st.win.Count) }
            if ($null -ne $st.changeAt) {
                $settle = [math]::Max(0.0, ($first[0] - $st.changeAt).TotalSeconds)
                # v1.2.1: a fan that only settles minutes after its step (a spiky CPU is rarely steady for 60 s) gave a
                # settle time of half an hour (1751 s on the owner's PC); only a settle inside 300 s is a settle time
                if ($settle -le 300) {
                    $old = $script:learn.tau[$key]
                    $script:learn.tau[$key] = $(if ($null -eq $old) { $settle } else { 0.7 * [double]$old + 0.3 * $settle })
                    $script:learnDirty = $true
                }
                $st.changeAt = $null
            }
        }
    }
    $trim = Get-Trim $key
    $sus = Get-SustainedErr $st $now
    # v1.2.2: an overshoot ends when the 30 s mean is back at or under the target (the next one counts its steps from 1);
    # the floor's quiet clock runs while every 30 s mean stays learnQuietC or more under the target
    if ($null -ne $sus) {
        if ($sus.mean -le 0) { $st.backN = 0 }
        if ($sus.mean -gt -$script:learnQuietC) { $st.quietFrom = $null } elseif ($null -eq $st.quietFrom) { $st.quietFrom = $now }
        if ($sus.mean -gt -$script:learnIdleC) { $st.idleFrom = $null } elseif ($null -eq $st.idleFrom) { $st.idleFrom = $now }
        $fl = Get-Floor $key
        if ($null -ne $fl) {
            $fw = ''
            if ($null -ne $st.idleFrom -and ($now - $st.idleFrom).TotalSeconds -ge $script:learnIdleSec) {
                Set-Floor $key $null; $fw = ('floor {0}% cleared: {1:N0} min with every 30 s mean at least {2:N0} C under target' -f $fl.ToString('+0.#;-0.#;0', $invC), ($script:learnIdleSec / 60.0), $script:learnIdleC)
            }
            elseif ($null -ne $st.quietFrom -and ($now - $st.quietFrom).TotalSeconds -ge $script:learnFloorSec) {
                $st.quietFrom = $now
                if ($fl - 1 -le -[double]$script:prof.learnDownPct) { Set-Floor $key $null; $fw = ('floor {0}% cleared: {1:N0} min with every 30 s mean at least {2:N0} C under target (the next step is the profile limit -{3}%)' -f $fl.ToString('+0.#;-0.#;0', $invC), ($script:learnFloorSec / 60.0), $script:learnQuietC, $script:prof.learnDownPct) }
                else { Set-Floor $key ($fl - 1); $fw = ('floor {0}% -> {1}%: {2:N0} min with every 30 s mean at least {3:N0} C under target' -f $fl.ToString('+0.#;-0.#;0', $invC), ($fl - 1).ToString('+0.#;-0.#;0', $invC), ($script:learnFloorSec / 60.0), $script:learnQuietC) }
            }
            if ($fw) { Write-Log ('learn: {0} ({1}): {2}' -f $key, $script:profName, $fw) }
        }
    }
    # over the target while a slower step waits or waited for a lost temp, with nothing to step back: no trim under 0 holds the
    # target here, the same floor as after a step back to 0
    if (($lost -or $st.waited) -and $trim -ge 0 -and $null -ne $sus -and $sus.mean -gt 0) {
        $fl = Get-Floor $key; $st.waited = $false; $st.fastFrom = $null
        if ($null -eq $fl -or $fl -lt 0) { Set-Floor $key 0.0; Write-Log ('learn: {0} ({1}): over target with no trim under 0: floor 0%' -f $key, $script:profName) }
    }
    if ($trim -lt 0) {
        # a large sustained overshoot -> back to 0 now: the mean error of the last 20 s is 3 C or more over the target
        $hard = Get-SustainedErr $st $now $script:learnHardSec $script:learnHardMinN
        if ($null -ne $hard -and $hard.mean -ge $script:learnHardC) {
            $st.why = $(if ($hard.lo -ge $script:learnHardC) { 'over target for {0:N0} s (at least {1} C over): trim back to 0' -f $script:learnHardSec, $hard.lo.ToString('0.0', $invC) }
                else { 'over target for {0:N0} s (mean {1} C over): trim back to 0' -f $script:learnHardSec, $hard.mean.ToString('0.0', $invC) })
            Set-Trim $key 0; Set-Floor $key 0.0; $st.fastFrom = $null; $st.backN++; $st.backAt = $now; $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now; $st.err = $hard.mean
            Write-Log ('learn: {0} ({1}): {2}' -f $key, $script:profName, $st.why)
            return
        }
        # a sustained overshoot -> step back in proportion: the mean error of the last 30 s is over the target (every
        # sample over it, or mostly over it with brief dips under it); at most once per 30 s
        if ($null -ne $sus -and $sus.mean -gt 0 -and ($null -eq $st.backAt -or ($now - $st.backAt).TotalSeconds -ge $script:learnSustainSec)) {
            $step = Get-BackStep $trim $sus.mean $st.backN; $new = $trim + $step
            $st.why = ('over target for {0:N0} s (mean {1} C over): step back +{2}%{3}' -f $script:learnSustainSec, $sus.mean.ToString('0.0#', $invC), $step.ToString('0.#', $invC),
                $(if ($st.backN -gt 0) { ' (step {0} of this overshoot)' -f ($st.backN + 1) } else { '' }))
            Set-Trim $key $new; Set-Floor $key $new; $st.fastFrom = $null; $st.backN++; $st.backAt = $now; $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now; $st.err = $sus.mean
            Write-Log ('learn: {0} ({1}): {2}; trim now {3}%' -f $key, $script:profName, $st.why, ([double]$new).ToString('+0.#;-0.#;0', $invC))
            return
        }
    }
    # v1.2.5: the fast walk down after a raised target (the guards above already ran at this poll)
    if ($null -ne $st.fastFrom -and ($now - $st.fastFrom).TotalSeconds -gt $script:learnRetargetSec) { $st.fastFrom = $null }
    if ($null -ne $st.fastFrom -and $null -ne $sus -and $sus.mean -lt -$script:learnRetargetC -and $err -lt 0 -and -not $atMin -and $trim -gt -[double]$script:prof.learnDownPct) {
        if ($null -ne $st.fastAt -and ($now - $st.fastAt).TotalSeconds -lt $script:learnSustainSec) { return }
        $step = [math]::Max(2.0, [math]::Min(5.0, [math]::Floor(-$sus.mean)))
        if ($trim -gt 0) { $step = [math]::Max($step, [math]::Ceiling($trim / 2)) }
        $new = [double][math]::Max(-[double]$script:prof.learnDownPct, $trim - $step)
        if ($lost) { $st.why = ('{0} C under the raised target: hold' -f (-$sus.mean).ToString('0.0', $invC)); $st.waited = $true; $st.fastAt = $now; $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now; $st.err = $sus.mean; return }
        $st.why = ('{0} C under the raised target: -{1}% (quieter)' -f (-$sus.mean).ToString('0.0', $invC), ($trim - $new).ToString('0.#', $invC))
        # the per-header percent follows the trim itself (Invoke-Headers): the hysteresis band is about the temp, and would
        # hide the first steps. Never under the curve at the smoothed temp (Step-HeaderPct)
        $st.ease = [double]$st.ease + ($new - $trim)
        Set-Trim $key $new; $st.fastAt = $now; $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now; $st.err = $sus.mean
        Write-Log ('learn: {0} ({1}): {2}; trim now {3}%' -f $key, $script:profName, $st.why, $new.ToString('+0.#;-0.#;0', $invC))
        return
    }
    $st.errSum += $err; $st.errN++
    $tau = $script:learn.tau[$key]
    $every = [math]::Max(20.0, [math]::Min(120.0, $(if ($null -ne $tau) { [double]$tau } else { 30.0 })))
    # a long settle time is no reason to wait while it is this hot
    if ($null -ne $sus -and $sus.mean -ge $script:learnHardC) { $every = [math]::Min($every, $script:learnSustainSec) }
    if ($null -eq $st.stepAt) { $st.stepAt = $now; return }
    if (($now - $st.stepAt).TotalSeconds -lt $every) { return }
    $avg = $st.errSum / [math]::Max(1, $st.errN); $st.errSum = 0.0; $st.errN = 0; $st.stepAt = $now
    $p = $script:prof; $new = $trim; $a = [math]::Abs($avg).ToString('0.0', $invC)
    if ($avg -gt 1.0) {
        # a trim under 0: once the 30 s window is full the any-poll guard above owns it (a decision over a short settle
        # time can be one X3D burst: 85, 85 C at 15 s polls with a cool sample before them is not a sustained overshoot);
        # before that (the first 30 s, after a restart or a dropout) the decision steps it back the same way
        if ($trim -lt 0 -and $null -eq $sus) {
            $step = Get-BackStep $trim $avg $st.backN; $new = $trim + $step; Set-Floor $key $new; $st.fastFrom = $null; $st.backN++; $st.backAt = $now
            $why = $(if ($new -ge 0) { '{0} C over target with the trim under 0: back to 0' -f $a } else { '{0} C over target with the trim under 0: step back +{1}%' -f $a, $step.ToString('0.#', $invC) })
        }
        elseif ($trim -lt 0) { $why = ('{0} C over target since the last decision, the 30 s mean {1} C {2}: the 30 s guard decides, hold' -f $a, [math]::Abs($sus.mean).ToString('0.0', $invC), $(if ($sus.mean -gt 0) { 'over' } else { 'under' })) }
        elseif ($atMax) {
            # what it needs to hold the target is learned, as far as the profile lets it: the extra speed becomes trim
            $step = [math]::Min([double]$p.learnUpPct - $trim, [math]::Min([double]$st.push, [math]::Min(4.0, [math]::Max(1.0, [math]::Round($avg)))))
            $new = $trim + [math]::Max(0.0, $step); $st.push -= $new - $trim; $why = Get-MaxText $a $top
        }
        elseif ($trim -ge $p.learnUpPct) { $why = ('{0} C over target, trim at the profile limit +{1}%' -f $a, $p.learnUpPct) }
        else { $step = [math]::Min(4, [math]::Max(1, [math]::Round($avg))); $new = [math]::Min($p.learnUpPct, $trim + $step); $why = ('{0} C over target: +{1}%' -f $a, ($new - $trim)) }
    }
    # one of the two comes down at a time, and the trim is what was learned
    elseif ($avg -lt -1.0 -and $st.push -gt 0) { $why = ('back under target ({0} C): the extra speed goes first' -f $a) }
    elseif ($avg -lt -3.0) {
        $fl = Get-Floor $key
        if ($atMin) { $why = ('{0} C under target, the fan is at its min: hold' -f $a) }
        elseif ($trim -le -$p.learnDownPct) { $why = ('{0} C under target, trim at the profile limit -{1}%' -f $a, $p.learnDownPct) }
        elseif ($null -ne $fl -and $trim -le $fl) { $why = ('{0} C under target, at the floor {1}% (the quietest trim that held the target here): hold' -f $a, $fl.ToString('+0.#;-0.#;0', $invC)) }
        else { $new = $trim - 1; if ($null -ne $fl -and $new -lt $fl) { $new = $fl }; $why = ('{0} C under target: -{1}% (quieter)' -f $a, ($trim - $new).ToString('0.#', $invC)) }
    }
    elseif ($avg -lt -1.0 -and $trim -gt 0) { $new = $trim - 1; $why = ('back under target ({0} C): -1%' -f $a) }
    else { $why = ('inside the target band ({0} C {1}): hold' -f $a, $(if ($avg -ge 0) { 'over' } else { 'under' })) }
    if ($lost -and $new -lt $trim) { $new = $trim; $st.waited = $true; $why = ('{0} C under target: hold' -f $a) }
    if ($new -ne $trim) { Set-Trim $key $new; Write-Log ('learn: {0} ({1}): {2}; trim now {3}%' -f $key, $script:profName, $why, ([double]$new).ToString('+0.#;-0.#;0', $invC)) }
    $st.why = $why; $st.err = $avg
}
function New-LearnState { return @{ gain = $null; win = (New-Object System.Collections.Generic.List[object]); lastPct = $null; changeAt = $null; errSum = 0.0; errN = 0; stepAt = $null; why = 'collecting the first samples'; err = $null; tsig = $null; backN = 0; backAt = $null; quietFrom = $null; idleFrom = $null; fastFrom = $null; fastAt = $null; fastProf = $null; fastSeen = $null; fastKept = @{}; ease = 0.0; lost = ''; waited = $false; push = 0.0; pushProf = ''; pushAt = $null; hot = $false; hotAt = $null; told = $false; long = (New-Object System.Collections.Generic.List[object]) } }
# the learner's reason for the status files and the card, with what waits for a temp that is not read
function Get-LearnWhy($lr) {
    if (-not $lr) { return '' }
    return ([string]$lr.why + $(if ($lr.lost) { '; no slower step while {0} is not read' -f $lr.lost } else { '' }))
}
# the error of a fan: the hottest of its source temps against its own target (cpu* -> cpuTargetC, gpu* -> gpuTargetC,
# anything else -> boardTargetC); $null when none reads
function Get-SourceTarget([string]$k) {
    if ($k -like 'cpu*') { return [double]$script:prof.cpuTargetC } elseif ($k -like 'gpu*') { return [double]$script:prof.gpuTargetC } else { return [double]$script:prof.boardTargetC }
}
# the source temps a fan's error is read from (source key -> temp, the ones that read): kept with each window sample so
# the error can be read again against other targets (a profile switch)
function Get-SourceTemps($src, $temps) {
    $m = @{}
    foreach ($k in @($src)) { $v = $temps[[string]$k]; if ($null -ne $v) { $m[[string]$k] = [double]$v } }
    return $m
}
function Get-SourceErr($src, $temps) {
    $best = $null
    foreach ($k in @($src)) {
        $v = $temps[[string]$k]; if ($null -eq $v) { continue }
        $e = [double]$v - (Get-SourceTarget ([string]$k))
        if ($null -eq $best -or $e -gt $best) { $best = $e }
    }
    return $best
}
# the header's settings under the active profile and its learned trim (the curve shifted and offset, the limits replaced)
function Get-EffSettings($h) {
    $s = $h.set; $p = $script:prof
    if (-not $p -or -not $s) { return $s }
    if ($h.pump -or $h.role -notin @('radiator', 'case')) {
        # a profile's pump speed only raises the owner's fixed pump speed (pumpFixedPct), never lowers it
        if ($h.pump -and $null -ne $p.pumpFixedPct -and $null -ne $s.pumpFixedPct) { $e = $s.Clone(); $e.pumpFixedPct = [int][math]::Max([int]$s.pumpFixedPct, [int]$p.pumpFixedPct); return $e }
        return $s
    }
    $r = $p[$h.role]
    $e = $s.Clone()
    $trim = $(if (Test-LearnOn) { Get-Trim $h.name } else { 0.0 }) + (Get-Push $h.lr ([string]$h.name))
    $base = $(if ($r.curve) { $r.curve } else { $s.curve })
    $off = [double]$r.offset + $trim
    $pts = [Array]::CreateInstance([object], @($base).Count)
    for ($i = 0; $i -lt @($base).Count; $i++) {
        $a = [Array]::CreateInstance([double], 2)
        $a[0] = [math]::Round([double]$base[$i][0] + [double]$r.shiftC, 1)
        $a[1] = [math]::Round([math]::Max(0.0, [math]::Min(100.0, [double]$base[$i][1] + $off)), 1)
        $pts[$i] = $a
    }
    $e.curve = $pts
    # a profile minPct 0 = the fan's own min (as the profile editor says), never a 0% floor
    if ($null -ne $r.min -and [double]$r.min -gt 0) { $e.minPct = [double]$r.min }
    if ($null -ne $r.max) { $e.maxPct = [double]$r.max }
    if ($e.maxPct -lt $e.minPct) { $e.maxPct = $e.minPct }
    $e.trim = $trim
    return $e
}

# the thermal log: thermal-log.csv next to the config, one row every thermalLogEverySec (default 10 s; 0 = off), rotated
# to thermal-log.csv.1 past thermalLogMaxKB (default 4096 KB). Columns: time, profile, ceiling (1 = on), cpu, gpu (C), cpuW
# (CPU package W), gpuLoad (%) (empty = no reading), fans: "<name>=<percent set>%/<rpm>rpm/<source temp>C/<trim %>" per
# driven header joined by "; " (the single-curve fan: "fan=<rpm set>rpm/<rpm read>rpm/<temp>C/<trim rpm>"); "-" = no
# reading. v1.2.2 appends cpuMHz (the average effective core clock) and cpuMaxMHz (the highest core clock in the sample)
# at the end (empty = no reading; Get-CpuClock), so a reader that takes the 1.2.1 columns by position still reads them;
# a file whose column line is not the current one (written by 1.2.1 or older) is moved to thermal-log.csv.1 on the first
# row, and the new file starts with the current column line. Shared writes: a reader never blocks it.
$script:tlogHead = 'time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans,cpuMHz,cpuMaxMHz'
function Add-SharedText([string]$path, [string]$text) {
    $fs = New-Object System.IO.FileStream($path, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete))
    try { $b = (New-Object System.Text.UTF8Encoding($false)).GetBytes($text); $fs.Write($b, 0, $b.Length) } finally { $fs.Dispose() }
}
$script:tlogAt = [datetime]::MinValue; $script:tlogFail = ''; $script:tlogHeadOk = $false
function Write-ThermalRow($now, $cpu, $gpu, [string]$fans) {
    if ($script:tlogEvery -le 0 -or ($sim -and -not $Config)) { return }
    if (($now - $script:tlogAt).TotalSeconds -lt $script:tlogEvery) { return }
    $script:tlogAt = $now
    $n1 = { param($v) if ($null -eq $v) { '' } else { ([double]$v).ToString('0.0', $invC) } }
    $n0 = { param($v) if ($null -eq $v) { '' } else { ([double]$v).ToString('0', $invC) } }
    $line = '{0},{1},{2},{3},{4},{5},{6},"{7}",{8},{9}' -f $now.ToString('yyyy-MM-dd HH:mm:ss'), ($script:profName -replace '[,"]', ''), $(if ($script:ceil) { 1 } else { 0 }),
        (& $n1 $cpu), (& $n1 $gpu), (& $n1 $script:cpuWNow), $(if ($null -ne $script:gpuLoadNow) { ([double]$script:gpuLoadNow).ToString('0', $invC) } else { '' }), ($fans -replace '"', "'"),
        (& $n0 $script:cpuMHzNow), (& $n0 $script:cpuMaxMHzNow)
    try {
        $new = -not (Test-Path -LiteralPath $script:tlogPath)
        # v1.2.2: the first row of a run checks the column line of a kept file once; another one (1.2.1: no clock columns)
        # moves it to thermal-log.csv.1, so one file never mixes two column layouts
        if (-not $new -and -not $script:tlogHeadOk) {
            $head = ''
            try { $rd = New-Object System.IO.StreamReader((New-Object System.IO.FileStream($script:tlogPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)))); try { $head = [string]$rd.ReadLine() } finally { $rd.Dispose() } } catch { $head = '' }
            if ($head.TrimStart([char]0xFEFF) -ne $script:tlogHead) {
                Move-Item -LiteralPath $script:tlogPath -Destination ($script:tlogPath + '.1') -Force; $new = $true
                Write-Log ('thermal log: columns changed (now {0}): the older rows are in thermal-log.csv.1' -f $script:tlogHead)
            }
        }
        $script:tlogHeadOk = $true
        if (-not $new -and (Get-Item -LiteralPath $script:tlogPath).Length -gt $script:tlogMaxKB * 1024) {
            Move-Item -LiteralPath $script:tlogPath -Destination ($script:tlogPath + '.1') -Force; $new = $true
            Write-Log ('thermal log: rotated at {0} KB (the older rows are in thermal-log.csv.1)' -f $script:tlogMaxKB)
        }
        Add-SharedText $script:tlogPath ($(if ($new) { $script:tlogHead + "`r`n" } else { '' }) + $line + "`r`n")
        $script:tlogFail = ''
    } catch { if ($script:tlogFail -ne $_.Exception.Message) { $script:tlogFail = $_.Exception.Message; Write-Log ('thermal log: write failed ({0}); the fans are not affected' -f $_.Exception.Message) } }
}

# fan-auto.json: what the automation does and why (the app's Profile card): the profile and why, the ceiling, the learning,
# per fan the percent, trim, learner's reason, sensitivity and settle time, and the pins. Written when it changes, at
# least every 30 s
$script:autoSig = ''; $script:autoWroteAt = [datetime]::MinValue
function Write-AutoStatus($now, $fans) {
    if ($sim -and -not $Config) { return }
    $o = [ordered]@{ version = 1; at = $now.ToString('yyyy-MM-ddTHH:mm:ss'); pid = $PID; profile = $script:profName; profileWhy = $script:profWhy
        defaultProfile = $script:profDefault; pinned = $script:ctl.pin; profiles = @($script:profiles.get_Keys())
        auto = [ordered]@{ enabled = [bool]$script:autoCfg.enabled; rules = @(@($script:autoCfg.rules) | ForEach-Object { [ordered]@{ profile = $_.profile; processes = @($_.processes); gpuLoadPct = $_.gpuLoadPct } }) }
        ceiling = [ordered]@{ active = [bool]$script:ceil; why = $(if ($script:ceil) { $script:ceilWhy } else { '' }); cpuC = $script:ceilC; gpuC = $script:gpuCeilC }
        learning = [ordered]@{ on = [bool](Test-LearnOn); why = (Get-LearnOffWhy) }
        targets = [ordered]@{ cpuC = $script:prof.cpuTargetC; gpuC = $script:prof.gpuTargetC; boardC = $script:prof.boardTargetC }
        fans = @($fans); thermalLog = 'thermal-log.csv'
        # v1.2.2: the CPU clocks of this poll (Get-CpuClock; null = no reading); not in the change signature (written with
        # the next change or within 30 s)
        cpuMHz = $(if ($null -ne $script:cpuMHzNow) { [math]::Round($script:cpuMHzNow) } else { $null })
        cpuMaxMHz = $(if ($null -ne $script:cpuMaxMHzNow) { [math]::Round($script:cpuMaxMHzNow) } else { $null })
        # v1.2.2: the raised cooling health warnings, as in fan-status.json (the laptop writes no fan-status.json)
        health = @($script:healthItems) }
    $sig = (@($o.Keys | Where-Object { $_ -notin @('at', 'cpuMHz', 'cpuMaxMHz') } | ForEach-Object { $_ + '=' + ($o[$_] | ConvertTo-Json -Depth 5 -Compress) }) -join '|')
    if ($sig -eq $script:autoSig -and ($now - $script:autoWroteAt).TotalSeconds -lt 30) { return }
    $script:autoSig = $sig; $script:autoWroteAt = $now
    try { Write-JsonAtomic $script:autoPath $o 6 } catch {}
}
# ---- v1.2.2: cooling health warnings (fan-health.json; fan-status.json and fan-auto.json "health") ----
# Pure script, deterministic, no LLM. Each poll the fan task gives the health check what it just read; the check compares
# it with a baseline of the same hardware, built from its own readings over the first days and kept in fan-health.json:
#   fan-wear      a driven fan header: the rpm it reaches at a percent (10% bins, a straight-line fit of rpm on percent
#                 inside the bin); a drop of health.fanDropPct (10%) or more against the baseline. Laptop: the rpm read
#                 against the rpm commanded (500 rpm bins); no rpm read back (razer-cli gives none) = no fan-wear check
#   thermal       the CPU temp at a package-power bin of the active profile (the learner's 20 W load bins, Get-SensKey; a
#                 straight-line fit of temp on W inside the bin); a rise of health.thermalRiseC (5 C) or more. Per profile,
#                 not per fan-percent bin: the fans follow the temp, so a hotter CPU runs them in a higher bin and would be
#                 compared with another bin's baseline; a profile fixes the fan speed at a temp, so its bins compare like
#                 with like (a quieter trim the learner keeps runs at most about 1 C warmer: well under the threshold)
#   pump          the pump header's rpm (per fixed percent, or per 10 C CPU-temp bin while the board drives it); a drop
#                 of health.pumpDropPct (10%) or more
#   learn-pinned  a learner fan whose trim sits at the active profile's learnUpPct (it already adds all it may)
# A sample counts only when its bin has held 30 s (thermal 60 s: the temp follows the power); a bin's baseline is ready
# after health.baselineMinutes (30 min) of such samples spread over at least health.baselineHours (24 h). Then
# it moves only slowly (time constant health.baselineDays, 30 days, and only from samples within half the threshold),
# so a slow loss is not learned away. Per warning a 30 min average of the deviation (healthEmaSec) is compared with the
# threshold: it is raised once that average has stayed at or over it for health.persistHours (4 h) of samples, and
# cleared once it has stayed under half of it for health.clearHours (1 h); learn-pinned: the trim at the limit for
# persistHours, cleared after clearHours at least 2% under it. Nothing is sampled (and no clock moves) while the hard
# ceiling holds and for 120 s after it (healthSettleSec), for 120 s after a start or a profile switch, for a stalled fan
# (already run at its max), a fan with no rpm, a CPU with no temp or no power reading (a dropout restarts the 30 s / 60 s
# hold), or with health.enabled false (then "health" is empty). One log line when a warning is raised and one when it
# clears. fan-health.json is written every 5 min when something changed, at once on a raise or a clear, and on exit; an
# unreadable one starts clean, logged, kept as fan-health.json.bad. Deleting it starts every baseline again (a new fan).
$script:healthPath = Join-Path $cfgDir 'fan-health.json'
$script:healthCfg = @{ enabled = $true; persistHours = 4.0; clearHours = 1.0; baselineHours = 24.0; baselineMinutes = 30.0; fanDropPct = 10.0; pumpDropPct = 10.0; thermalRiseC = 5.0; baselineDays = 30.0 }
$script:healthSettleSec = 120.0
$script:healthSteadySec = 30.0
$script:healthThermalSteadySec = 60.0
$script:healthEmaSec = 1800.0
$script:healthClearFrac = 0.5
$script:healthPinClearPct = 2.0
$script:healthGapSec = 300.0
$script:healthGoneHours = 24.0
$script:healthFanBinPct = 20.0
$script:health = @{ base = @{}; cond = @{} }; $script:healthItems = @(); $script:healthDirty = $false; $script:healthSavedAt = [datetime]::MinValue
$script:healthRt = @{ steady = @{}; pauseUntil = $null; prof = $null; lapSkip = $false; err = ''; on = $true; ambOff = $null }
function Read-HealthFile {
    $script:health = @{ base = @{}; cond = @{} }
    if (-not (Test-Path -LiteralPath $script:healthPath)) { return }
    try {
        $j = [System.IO.File]::ReadAllText($script:healthPath) | ConvertFrom-Json
        if ($null -eq $j -or $j -isnot [psobject]) { throw 'not a JSON object' }
        $h = @{ base = @{}; cond = @{} }
        if ($j.base) { foreach ($p in $j.base.PSObject.Properties) { $v = $p.Value
            if ($null -eq $v -or -not (Test-IsNum $v.n)) { continue }
            $b = @{ n = [double]$v.n; sec = [double]$v.sec; se = [double]$v.se; ne = [double]$v.ne; su = [double]$v.su; sy = [double]$v.sy; suu = [double]$v.suu; suy = [double]$v.suy; sa = [double]$v.sa; na = [double]$v.na; first = [string]$v.first; ready = ($v.ready -eq $true); mu = [double]$v.mu; my = [double]$v.my; b = [double]$v.b; at = $null }
            $h.base[$p.Name] = $b } }
        if ($j.cond) { foreach ($p in $j.cond.PSObject.Properties) { $v = $p.Value
            if ($null -eq $v) { continue }
            $h.cond[$p.Name] = @{ kind = [string]$v.kind; target = [string]$v.target; ema = $(if (Test-IsNum $v.ema) { [double]$v.ema } else { $null }); badSec = [double]$v.badSec; goodSec = [double]$v.goodSec; goneSec = [double]$v.goneSec; offAt = $null
                raised = ($v.raised -eq $true); since = [string]$v.since; startAt = [string]$v.startAt; goodAt = [string]$v.goodAt; lastAt = $null; val = $(if (Test-IsNum $v.val) { [double]$v.val } else { $null }) } } }
        $script:health = $h
        Write-Log ('health: fan-health.json read: {0} baseline bin(s) ({1} ready), {2} warning(s) raised' -f $h.base.get_Count(), @($h.base.get_Values() | Where-Object { $_.ready }).Count, @($h.cond.get_Values() | Where-Object { $_.raised }).Count)
    } catch {
        Write-Log ('health: fan-health.json unreadable ({0}): the baselines start fresh; the file is kept as fan-health.json.bad' -f $_.Exception.Message)
        try { Move-Item -LiteralPath $script:healthPath -Destination ($script:healthPath + '.bad') -Force } catch {}
        $script:health = @{ base = @{}; cond = @{} }
    }
    Update-HealthItems
}
function Save-HealthFile {
    if ($sim -and -not $Config) { return }
    $o = [ordered]@{ version = 1; at = (Get-Now).ToString('yyyy-MM-ddTHH:mm:ss')
        note = 'written by fan-curve.ps1: the cooling health baselines (per check, fan and bin: samples, sums, the fitted line; thermal bins also the sum and count of the indoor estimate their samples were taken at) and the state of each warning. Delete it to build the baselines again (a new fan, a new cooler).'
        base = [ordered]@{}; cond = [ordered]@{} }
    foreach ($k in @($script:health.base.get_Keys() | Sort-Object)) { $b = $script:health.base[$k]
        $o.base[$k] = [ordered]@{ n = $b.n; sec = [math]::Round($b.sec); se = [math]::Round($b.se, 3); ne = $b.ne; su = $b.su; sy = $b.sy; suu = $b.suu; suy = $b.suy; sa = [math]::Round([double]$b.sa, 2); na = [double]$b.na; first = $b.first; ready = [bool]$b.ready; mu = [math]::Round($b.mu, 4); my = [math]::Round($b.my, 4); b = [math]::Round($b.b, 6) } }
    foreach ($k in @($script:health.cond.get_Keys() | Sort-Object)) { $c = $script:health.cond[$k]
        $o.cond[$k] = [ordered]@{ kind = $c.kind; target = $c.target; ema = $(if ($null -ne $c.ema) { [math]::Round($c.ema, 3) } else { $null }); badSec = [math]::Round($c.badSec); goodSec = [math]::Round($c.goodSec); goneSec = [math]::Round([double]$c.goneSec)
            raised = [bool]$c.raised; since = $c.since; startAt = $c.startAt; goodAt = $c.goodAt; val = $(if ($null -ne $c.val) { [math]::Round($c.val, 2) } else { $null }) } }
    try { Write-JsonAtomic $script:healthPath $o 6; $script:healthDirty = $false; $script:healthSavedAt = Get-Now } catch { Write-Log ('health: fan-health.json write failed: {0}' -f $_.Exception.Message) }
}
# the plain sentence of a raised warning (numbers rounded to what the owner needs)
function Get-HealthMessage([string]$kind, [string]$target, $val) {
    $v = $(if ($null -ne $val) { [double]$val } else { 0.0 })
    switch ($kind) {
        'fan-wear' {
            if ($target -eq 'fan') { return ('The laptop fan reaches {0}% fewer rpm than it used to at the same setting: clean the vents and check the fan.' -f [math]::Round($v)) }
            return ('{0} spins {1}% slower than it used to at the same speed setting: check it for dust or a worn bearing.' -f $target, [math]::Round($v))
        }
        'thermal' { return ('The CPU runs {0} C hotter than it used to at the same power, fan trim and room temp: check the cooler mount, the thermal paste and the radiator for dust.' -f $v.ToString('0.0', $invC)) }
        'pump' { return ('The pump ({0}) runs {1}% slower than it used to: check the pump, its cable and the coolant.' -f $target, [math]::Round($v)) }
        'learn-pinned' {
            $who = $(if ($target -eq 'fan') { 'The laptop fan' } else { $target })
            return ('{0} has needed its full learned boost (+{1}%) for {2:N0} h or more: the curve is too low for this load, or the cooling is getting weaker.' -f $who, [math]::Round($v), $script:healthCfg.persistHours)
        }
    }
    return ''
}
# fan-status.json / fan-auto.json "health": the raised warnings, sorted by id (empty when healthy or health is off)
function Update-HealthItems {
    if (-not $script:healthCfg.enabled) { $script:healthItems = @(); return }
    $script:healthItems = @(@($script:health.cond.get_Keys() | Sort-Object) | Where-Object { $script:health.cond[$_].raised } | ForEach-Object { $c = $script:health.cond[$_]
        [ordered]@{ id = $_; kind = $c.kind; target = $c.target; message = (Get-HealthMessage $c.kind $c.target $c.val); since = $c.since; level = 'warn' } })
}
# a baseline's expected value at u (the fitted line), $null until the bin is ready
function Get-HealthExpected($b, [double]$u) { if (-not $b -or -not $b.ready) { return $null }; return $b.my + $b.b * ($u - $b.mu) }
# v1.2.2: the indoor temp a thermal sample is read against. $amb = the script's indoor estimate now ($null = none: no
# outdoor temp, see Get-HealthAmbient). A bin whose baseline was built with no estimate at all compares the CPU temp as
# it is (a fixed room: roomTempC); else the estimate now, or while there is none the mean estimate of the bin's own
# samples (so its fitted line is read at the room it was built in: the plain CPU temp against the plain baseline)
function Get-HealthAmbFor($b, $amb) {
    $fix = $(if ($null -ne $indoorSetC) { [double]$indoorSetC } else { 26.0 })
    if ($b -and $b.ready -and [double]$b.na -le 0) { return $fix }
    if ($null -ne $amb) { return [double]$amb }
    if ($b -and [double]$b.na -gt 0) { return [double]$b.sa / [double]$b.na }
    return $fix
}
# the script's indoor estimate for the thermal check ($null when it has no outdoor temp to move it), logged once when it
# goes and once when it comes back
function Get-HealthAmbient($now) {
    $e = $null; try { $e = Get-IndoorEstimate $now } catch { $e = $null }
    if ($e -and $e.known) {
        if ($script:healthRt.ambOff -eq $true) { Write-Log ('health: the indoor estimate is back ({0} C): the thermal check reads the CPU temp against the room again' -f ([double]$e.room).ToString('0.0', $invC)) }
        $script:healthRt.ambOff = $false
        return [double]$e.room
    }
    if ($script:healthRt.ambOff -ne $true) {
        $why = $(if ($e -and $e.why) { $e.why } else { 'no ambient settings' })
        Write-Log ('health: no indoor estimate ({0}): the thermal check compares the CPU temp as it is, as before 1.2.2, so a hotter room can read as a weaker cooler until the estimate comes back' -f $why)
    }
    $script:healthRt.ambOff = $true
    return $null
}
# why a raised learn-pinned warning that gets no sample is no longer true ('' = it may still be: the trim is at the limit)
function Get-PinnedOffWhy([string]$target) {
    $off = Get-LearnOffWhy
    if ($off) { return ('learning is {0}' -f $off) }
    if (-not $script:prof) { return 'no profile is active' }
    $lim = [double]$script:prof.learnUpPct; $tr = [double](Get-Trim $target)
    if ($tr -le $lim - $script:healthPinClearPct) { return ('the trim is {0}%, under the profile limit +{1}%' -f $tr.ToString('+0.#;-0.#;0', $invC), $lim.ToString('0.#', $invC)) }
    return ''
}
function Add-HealthBase([string]$bk, [string]$kind, [double]$u, [double]$y, $now, [double]$dev, [double]$thr, $emaNow = $null, $amb = $null) {
    $b = $script:health.base[$bk]
    if (-not $b) { $b = @{ n = 0.0; sec = 0.0; se = 0.0; ne = 0.0; su = 0.0; sy = 0.0; suu = 0.0; suy = 0.0; sa = 0.0; na = 0.0; first = $now.ToString('yyyy-MM-ddTHH:mm:ss'); ready = $false; mu = 0.0; my = 0.0; b = 0.0; at = $null }; $script:health.base[$bk] = $b }
    $dt = $(if ($null -ne $b.at) { [math]::Min($script:healthGapSec, [math]::Max(0.0, ($now - $b.at).TotalSeconds)) } else { 0.0 }); $b.at = $now
    if (-not $b.ready) {
        # thermal: the indoor estimate of each sample is kept with the bin (its sum and count)
        if ($null -ne $amb) { $b.sa = [double]$b.sa + [double]$amb; $b.na = [double]$b.na + 1 }
        # the deviation the check sees on its other (ready) bins while this one is built: a bin first seen while the
        # cooling is already worse is anchored to the old baseline by the mean of it over all its samples (none seen = 0)
        if ($null -ne $emaNow) { $b.se += [double]$emaNow; $b.ne++ }
        $b.n++; $b.sec += $dt; $b.su += $u; $b.sy += $y; $b.suu += $u * $u; $b.suy += $u * $y
        $first = [datetime]::MinValue; [void][datetime]::TryParse($b.first, $invC, [System.Globalization.DateTimeStyles]::AssumeLocal, [ref]$first)
        if ($b.sec -ge $script:healthCfg.baselineMinutes * 60.0 -and ($now - $first).TotalHours -ge $script:healthCfg.baselineHours) {
            $b.mu = $b.su / $b.n; $b.my = $b.sy / $b.n; $var = $b.suu / $b.n - $b.mu * $b.mu
            $sl = $(if ($var -gt 0.25) { ($b.suy / $b.n - $b.mu * $b.my) / $var } else { 0.0 })
            # the slope of a bin is held to what the hardware can do: rpm per % (fan, laptop rpm per rpm), C per W
            $hi = $(switch ($kind) { 'thermal' { 1.5 } 'pump' { 0.0 } default { [math]::Max(0.0, 3.0 * [math]::Abs($b.my) / [math]::Max(1.0, [math]::Abs($b.mu))) } })
            $b.b = [math]::Max(0.0, [math]::Min($hi, $sl)); $b.ready = $true
            if ($b.ne -gt 0) { $off = $b.se / $b.n
                if ($kind -eq 'thermal') { $b.my -= $off } else { $f = 1.0 - [math]::Max(-50.0, [math]::Min(50.0, $off)) / 100.0; $b.my /= $f; $b.b /= $f } }
        }
        $script:healthDirty = $true
        return
    }
    # ready: only a sample within half the threshold moves it, and slowly (a slow loss is not learned away)
    if ([math]::Abs($dev) -lt $thr * $script:healthClearFrac -and $dt -gt 0) {
        $e = $(Get-HealthExpected $b $u); $b.my += ($y - $e) * (1.0 - [math]::Exp(-$dt / ($script:healthCfg.baselineDays * 86400.0)))
        $script:healthDirty = $true
    }
}
# one poll of the health check: $samples = @{ kind; target; key (bin); u; y; amb (thermal: the indoor estimate or $null) }
# (learn-pinned: y = trim, u = the limit); $pause = why nothing is sampled this poll ('' = sample)
function Step-Health($now, $samples, [string]$pause) {
    if (-not $script:healthCfg.enabled) { if ($script:healthItems.Count -gt 0) { $script:healthItems = @() }; $script:healthRt.on = $false; return }
    if (-not $script:healthRt.on) { $script:healthRt.on = $true; $script:healthRt.steady = @{} }
    if ($pause) { $script:healthRt.steady = @{}; foreach ($c in @($script:health.cond.get_Values())) { $c.offAt = $null }; return }
    $seen = @{}
    foreach ($s in @($samples)) {
        if (-not $s) { continue }
        $id = '{0}:{1}' -f $s.kind, $s.target; $seen[$id] = $true
        $c = $script:health.cond[$id]
        if (-not $c) { $c = @{ kind = [string]$s.kind; target = [string]$s.target; ema = $null; badSec = 0.0; goodSec = 0.0; goneSec = 0.0; offAt = $null; raised = $false; since = ''; startAt = ''; goodAt = ''; lastAt = $null; val = $null }; $script:health.cond[$id] = $c }
        $dt = $(if ($null -ne $c.lastAt) { [math]::Min($script:healthGapSec, [math]::Max(0.0, ($now - $c.lastAt).TotalSeconds)) } else { 0.0 }); $c.lastAt = $now
        if ([double]$c.goneSec -ne 0) { $c.goneSec = 0.0; $script:healthDirty = $true }; $c.offAt = $null
        if ($s.kind -eq 'learn-pinned') {
            $lim = [double]$s.u; $c.val = $lim; $bad = ([double]$s.y -ge $lim - 0.05); $good = ([double]$s.y -le $lim - $script:healthPinClearPct)
        } else {
            # the bin must have held still: 30 s (thermal 60 s) since it last changed or since the last gap in readings
            $st = $script:healthRt.steady[$id]
            if (-not $st -or $st.key -ne [string]$s.key) { $script:healthRt.steady[$id] = @{ key = [string]$s.key; from = $now }; continue }
            if (($now - $st.from).TotalSeconds -lt $(if ($s.kind -eq 'thermal') { $script:healthThermalSteadySec } else { $script:healthSteadySec })) { continue }
            $bk = '{0}|{1}|{2}' -f $s.kind, $s.target, $s.key
            $thr = $(switch ($s.kind) { 'thermal' { $script:healthCfg.thermalRiseC } 'pump' { $script:healthCfg.pumpDropPct } default { $script:healthCfg.fanDropPct } })
            # thermal: the CPU temp over the indoor temp (a hotter room is not a weaker cooler); the others as read
            $y = [double]$s.y
            if ($s.kind -eq 'thermal') { $y -= (Get-HealthAmbFor $script:health.base[$bk] $s.amb) }
            $e = Get-HealthExpected $script:health.base[$bk] ([double]$s.u)
            $dev = 0.0
            if ($null -ne $e) { $dev = $(if ($s.kind -eq 'thermal') { $y - $e } else { $(if ($e -gt 1) { ($e - $y) * 100.0 / $e } else { 0.0 }) }) }
            Add-HealthBase $bk $s.kind ([double]$s.u) $y $now $dev $thr $c.ema $(if ($s.kind -eq 'thermal') { $s.amb } else { $null })
            if ($null -eq $e) { continue }
            $c.ema = $(if ($null -eq $c.ema) { $dev } else { $c.ema + ($dev - $c.ema) * (1.0 - [math]::Exp(-$dt / $script:healthEmaSec)) })
            $c.val = $c.ema; $bad = ($c.ema -ge $thr); $good = ($c.ema -lt $thr * $script:healthClearFrac)
        }
        $script:healthDirty = $true
        if (-not $c.raised) {
            # the clock starts at the first sample over the threshold (since = then) and counts the seconds of samples after it
            if ($bad) {
                if (-not $c.startAt) { $c.startAt = $now.ToString('yyyy-MM-ddTHH:mm:ss'); $c.badSec = 0.0 } else { $c.badSec += $dt }
                if ($c.badSec -ge $script:healthCfg.persistHours * 3600.0) {
                    $c.raised = $true; $c.since = $c.startAt; $c.goodSec = 0.0; $c.goodAt = ''
                    Write-Log ('health: warning {0} raised (since {1}): {2}' -f $id, $c.since, (Get-HealthMessage $c.kind $c.target $c.val))
                    Update-HealthItems; Save-HealthFile
                }
            } else { $c.badSec = 0.0; $c.startAt = '' }
        } else {
            if ($good) {
                if (-not $c.goodAt) { $c.goodAt = $now.ToString('yyyy-MM-ddTHH:mm:ss'); $c.goodSec = 0.0 } else { $c.goodSec += $dt }
                if ($c.goodSec -ge $script:healthCfg.clearHours * 3600.0) {
                    Clear-HealthCond $id $c ('back {0} for {1} h' -f $(if ($c.kind -eq 'learn-pinned') { 'under the profile limit' } else { 'within half the threshold of its baseline' }), $script:healthCfg.clearHours.ToString('0.##', $invC))
                }
            } else { $c.goodSec = 0.0; $c.goodAt = '' }
            if ($c.raised) { Update-HealthItems }
        }
    }
    # v1.2.2: a warning whose check gets no sample this poll (counted only while the task runs and is not paused):
    # - learn-pinned: cleared after clearHours in which learning stayed off (in fan-curve.json, in the app, or for the
    #   active profile, a pinned profile included) or the trim stayed 2% or more under the active profile's limit,
    #   measured or not (a fan pinned in the app with learning on and its trim still at the limit keeps it); one not yet
    #   raised starts its clock again;
    # - fan-wear, pump and thermal: cleared after healthGoneHours (24 h) no longer measured (not in healthRt.live, see
    #   Get-HealthSamples: the header set off, set to board control (monitor-only, dry-run or waiting included: not written)
    #   or removed from the config or the hardware; thermal:
    #   no fan on a CPU source driven), logged "cleared: no longer measured"; a sample resets the count. Still measured
    #   with no sample (a stalled fan, no rpm on a header still there, no CPU power or temp reading): no clock moves
    foreach ($id in @($script:health.cond.get_Keys())) {
        if ($seen.ContainsKey($id)) { continue }
        $c = $script:health.cond[$id]
        $dt = $(if ($null -ne $c.offAt) { [math]::Min($script:healthGapSec, [math]::Max(0.0, ($now - $c.offAt).TotalSeconds)) } else { 0.0 }); $c.offAt = $now
        if ($c.kind -eq 'learn-pinned') {
            $why = Get-PinnedOffWhy $c.target
            if (-not $c.raised) { if ($why -and $c.startAt) { $c.badSec = 0.0; $c.startAt = ''; $script:healthDirty = $true }; continue }
            if (-not $why) { if ($c.goodAt) { $c.goodSec = 0.0; $c.goodAt = ''; $script:healthDirty = $true }; continue }
            if (-not $c.goodAt) { $c.goodAt = $now.ToString('yyyy-MM-ddTHH:mm:ss'); $c.goodSec = 0.0 } else { $c.goodSec += $dt }
            $script:healthDirty = $true
            if ($c.goodSec -ge $script:healthCfg.clearHours * 3600.0) { Clear-HealthCond $id $c ('{0} for {1} h' -f $why, $script:healthCfg.clearHours.ToString('0.##', $invC)) }
        } elseif ($c.raised) {
            if ($null -ne $script:healthRt.live -and $script:healthRt.live.ContainsKey($id)) { continue }
            $c.goneSec = [double]$c.goneSec + $dt; if ($dt -gt 0) { $script:healthDirty = $true }
            if ($c.goneSec -ge $script:healthGoneHours * 3600.0) { Clear-HealthCond $id $c ('no longer measured (for {0:N0} h: the header is off, on board control or gone, or no fan on a CPU source is driven)' -f $script:healthGoneHours) }
        }
    }
    # a check with no sample this poll (no reading, a stall, the fan not driven): its bin starts its hold again
    foreach ($k in @($script:healthRt.steady.get_Keys())) { if (-not $seen.ContainsKey($k)) { [void]$script:healthRt.steady.Remove($k) } }
}
# a raised warning cleared: one log line with why, the items and fan-health.json at once
function Clear-HealthCond([string]$id, $c, [string]$why) {
    $c.raised = $false; $c.badSec = 0.0; $c.goodSec = 0.0; $c.goodAt = ''; $c.startAt = ''; $c.goneSec = 0.0
    Write-Log ('health: warning {0} cleared: {1}' -f $id, $why)
    $c.since = ''; Update-HealthItems; Save-HealthFile
}
# v1.2.2: the fan part of a thermal bin, coarse (healthFanBinPct, 20% wide): 't<n>' = the learner's trim in 20% steps
# (t-20 = -20 to -0.1%, t0 = 0 to 19.9%, t20 = +20%), or 'p<n>' = the held speed in 20% steps while that fan is pinned
# in the app (p40 = 40 to 59.9%). That fan: the radiator when it follows the CPU, else the first driven fan on a CPU source;
# the laptop fan (its rpm on its min..max span). Not the fan speed itself: on its curve the fan follows the CPU temp, so a cooler that
# runs hotter would move its fan into another speed bin and be compared with a baseline that was hotter too (the rise
# hidden); the trim and a pin are the parts of the speed that do not follow the temp
function Get-HealthFanBin([double]$pct, [bool]$pinned, $trim) {
    $w = [double]$script:healthFanBinPct
    if ($pinned) { return ('p{0}' -f [int]([math]::Floor([math]::Max(0.0, [math]::Min(100.0, $pct)) / $w) * $w)) }
    $tr = $(if ($null -ne $trim -and $null -ne ($trim -as [double])) { [double]($trim -as [double]) } else { 0.0 })
    return ('t{0}' -f [int]([math]::Floor($tr / $w) * $w))
}
# the samples of this poll from what the fan task read and set; $lap = @{ cmd; read; min; max } on the single-curve fan
# (v1.2.2 gate fix 2: $script:healthRt.live = the checks still measured this poll, sampled or not: a pump header that is
# there, a fan header the task writes (mode 'software', the only mode sampled: not dry-run, monitor-only or waiting,
# where the board drives it) and thermal while such a fan has a CPU source; the laptop fan and thermal. A stall, no rpm
# or no CPU power or temp reading leaves a check in it)
function Get-HealthSamples($cpu, $lap) {
    $out = New-Object System.Collections.Generic.List[object]
    $w = $script:cpuWNow; $thPct = $null; $thFan = $null; $thRad = $false
    $live = @{}; $script:healthRt.live = $live
    if ($script:perHeader) {
        foreach ($h in $script:hdrs) {
            if ($h.pump) {
                $live['pump:' + [string]$h.name] = $true
                if ($null -eq $h.rpm) { continue }
                $k = $(if ($h.mode -eq 'fixed') { 'fixed{0}' -f [int]$h.lastPct } elseif ($null -ne $cpu) { 'board{0}' -f ([int]([math]::Floor([double]$cpu / 10.0) * 10)) } else { $null })
                if ($k) { $out.Add(@{ kind = 'pump'; target = [string]$h.name; key = $k; u = 0.0; y = [double]$h.rpm }) }
                continue
            }
            if ([string]$h.mode -eq 'software') {
                $live['fan-wear:' + [string]$h.name] = $true
                if ($h.eff -and @($h.eff.source | Where-Object { [string]$_ -like 'cpu*' }).Count -gt 0) { $live['thermal:cpu'] = $true }
            }
            if ($h.mode -ne 'software' -or $null -eq $h.st -or $null -eq $h.st.pct) { continue }
            $pct = [double]$h.st.pct
            # the thermal bin's fan: the radiator when it follows the CPU, else the first driven fan on a CPU source; its
            # setting (trim or hold), not its rpm, so a poll with no rpm reading keeps the bin
            if ((-not $thRad) -and $h.eff -and @($h.eff.source | Where-Object { [string]$_ -like 'cpu*' }).Count -gt 0 -and ($null -eq $thPct -or [string]$h.role -eq 'radiator')) {
                $thPct = $pct; $thFan = Get-HealthFanBin $pct ([string]$h.st.why -eq 'pinned') $h.eff.trim; $thRad = ([string]$h.role -eq 'radiator')
            }
            # a stalled fan is already run at its max (handled); no rpm or 0 rpm is no reading
            if ($h.zeroRun -ge 1 -or [string]$h.st.why -eq 'stalled' -or $null -eq $h.rpm -or $h.rpm -le 0) { continue }
            $out.Add(@{ kind = 'fan-wear'; target = [string]$h.name; key = [string]([int]([math]::Round($pct / 10.0, [MidpointRounding]::AwayFromZero) * 10)); u = $pct; y = [double]$h.rpm })
            if ($h.lr -and (Test-LearnOn) -and [string]$h.st.why -ne 'pinned' -and $h.eff -and $null -ne $h.eff.trim) { $out.Add(@{ kind = 'learn-pinned'; target = [string]$h.name; key = ''; u = [double]$script:prof.learnUpPct; y = [double]$h.eff.trim }) }
        }
    } elseif ($lap) {
        $live['fan-wear:fan'] = $true; $live['thermal:cpu'] = $true
        $span = [math]::Max(100.0, [double]$lap.max - [double]$lap.min)
        $thPct = [math]::Max(0.0, [math]::Min(100.0, ([double]$lap.cmd - [double]$lap.min) * 100.0 / $span))
        if ($null -ne $lap.read -and [double]$lap.read -gt 0) {
            $out.Add(@{ kind = 'fan-wear'; target = 'fan'; key = [string]([int]([math]::Round([double]$lap.cmd / 500.0) * 500)); u = [double]$lap.cmd; y = [double]$lap.read })
        } elseif (-not $script:healthRt.lapSkip) { $script:healthRt.lapSkip = $true; Write-Log 'health: the laptop fan reports no rpm back: no fan-wear check (thermal and learn-pinned run)' }
        if ($script:lapLr -and (Test-LearnOn) -and $null -eq $script:ctl.pinRpm) { $out.Add(@{ kind = 'learn-pinned'; target = 'fan'; key = ''; u = [double]$script:prof.learnUpPct; y = [double](Get-Trim 'fan') }) }
    }
    # thermal bin (v1.2.2): the active profile, the 20 W package power bin and the fan bin of the CPU's fan
    # (Get-HealthFanBin: the learner's trim in 20% steps, or the held speed in 20% steps while the fan is pinned), so a
    # trim the learner keeps (the fan run quieter or faster at the same power) is compared with the baseline of its own
    # fan setting and never moves the baseline of another; the profile stays in the key (its curve sets another fan speed
    # at the same temp)
    if ($null -ne $cpu -and $null -ne $w -and $null -ne $thPct -and [double]$w -gt 0) {
        $out.Add(@{ kind = 'thermal'; target = 'cpu'; key = ('{0}|{1}|{2}' -f $script:profName, (Get-SensKey $w 0).Split('|')[0], $thFan); u = [double]$w; y = [double]$cpu; amb = (Get-HealthAmbient (Get-Now)) })
    }
    return $out.ToArray()
}
# the health check of this poll: never touches a fan; any failure is logged once and the fans go on
function Update-Health($cpu, $lap = $null) {
    try {
        $now = Get-Now; $pause = ''
        if ($null -eq $script:healthRt.pauseUntil) { $script:healthRt.pauseUntil = $now.AddSeconds($script:healthSettleSec) }
        if ($script:healthRt.prof -ne $script:profName) { if ($null -ne $script:healthRt.prof) { $script:healthRt.pauseUntil = $now.AddSeconds($script:healthSettleSec) }; $script:healthRt.prof = $script:profName }
        if ($script:ceil) { $script:healthRt.pauseUntil = $now.AddSeconds($script:healthSettleSec); $pause = 'ceiling' }
        elseif ($now -lt $script:healthRt.pauseUntil) { $pause = 'settling' }
        Step-Health $now $(if ($pause) { @() } else { Get-HealthSamples $cpu $lap }) $pause
        if ($script:healthDirty -and ($now - $script:healthSavedAt).TotalSeconds -ge 300) { Save-HealthFile }
        $script:healthRt.err = ''
    } catch { if ($script:healthRt.err -ne $_.Exception.Message) { $script:healthRt.err = $_.Exception.Message; Write-Log ('health: check failed ({0}); the fans are not affected' -f $_.Exception.Message) } }
}
# -SimHeaders / -SimLoad test hook: "control": [ { "poll": N, "json": { ... } } ] writes fan-control.json before poll N, as
# the app does (only with -Config, a test copy); "remove": true deletes it
function Invoke-SimControl {
    if (-not $script:simLd -or -not $Config) { return }
    foreach ($ed in @($script:simLd.control)) {
        if (-not $ed -or [int]$ed.poll -ne $script:simPoll -or $ed.done) { continue }
        $ed | Add-Member -NotePropertyName done -NotePropertyValue $true -Force
        if ($ed.remove) { [System.IO.File]::Delete($script:ctlPath) } else { Write-JsonAtomic $script:ctlPath $ed.json 6 }
        Write-Log ('sim: fan-control.json written before poll {0}' -f $script:simPoll)
    }
}
Read-ProfileConfigSafe $cfg -Quiet:($ListProfiles)
if ($ListProfiles) {
    # -ListProfiles: the profiles as the script reads them (built-ins merged with fan-curve.json), the auto rules, the
    # ceiling and the learning switch, as JSON; reads no sensor, writes nothing (the app's tests compare its own copy)
    $o = [ordered]@{ defaultProfile = $script:profDefault; profiles = [ordered]@{}; auto = $script:autoCfg; hardCeilingC = $script:ceilC; gpuCeilingC = $script:gpuCeilC; ceilingReleaseC = $script:ceilRelC; learning = $script:learnCfg; thermalLogEverySec = $script:tlogEvery; thermalLogMaxKB = $script:tlogMaxKB }
    foreach ($k in $script:profiles.get_Keys()) { $o.profiles[$k] = $script:profiles[$k] }
    Write-Output ($o | ConvertTo-Json -Depth 8)
    exit 0
}
try { $script:profCfgTime = (Get-Item -LiteralPath $cfgPath).LastWriteTimeUtc } catch {}
if (-not $Generate -and -not $Calibrate -and -not $RestoreAuto -and -not $AmbientOnce) { Read-LearnFile; Limit-Trims; Read-HealthFile }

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

# v1.1.1: the fan task's own exit restore when it is newer than the task's last start line in fan-curve.log, read from the
# log's last 256 KB: @{ at = its time; partial = $false } for "exit: fan headers back to the board default" or "exit: fan
# back to auto", @{ at; partial = $true; failed = '<names>' } for "exit: fan headers partly back to the board default"
# (a SetDefault failed); $null when there is none (killed before its restore, or never stopped)
function Get-ExitRestored {
    try {
        if (-not (Test-Path -LiteralPath $logPath)) { return $null }
        $fs = New-Object System.IO.FileStream($logPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]'ReadWrite, Delete')
        try { $n = [math]::Min($fs.Length, 262144); [void]$fs.Seek(-$n, [System.IO.SeekOrigin]::End); $buf = New-Object byte[] $n; [void]$fs.Read($buf, 0, $n) } finally { $fs.Dispose() }
        $lines = [System.Text.Encoding]::UTF8.GetString($buf) -split "`n"
        for ($i = $lines.Count - 1; $i -ge 0; $i--) {
            $ln = $lines[$i].Trim()
            if ($ln -match '^(\S+ \S+) exit: fan headers partly back to the board default \([^)]*\): \d+ failed: (.*)$') { return @{ at = $Matches[1]; partial = $true; failed = $Matches[2].Trim() } }
            if ($ln -match '^(\S+ \S+) exit: (fan headers back to the board default|fan back to auto)') { return @{ at = $Matches[1]; partial = $false; failed = '' } }
            if ($ln -match '^\S+ \S+ start pid=') { return $null }
        }
    } catch {}
    return $null
}
# -RestoreAuto: the app's Turn off stops the task (Stop-ScheduledTask ends the script, so its exit restore never runs),
# then runs this hidden: the same Restore-FanOnExit the loop runs on exit (onExit "auto": the backend's auto mode)
if ($RestoreAuto) {
    $rc = 0
    if ($DryRun) { Write-Log ("restore-auto: dry-run: would restore auto (fan backend {0})" -f $script:fan.name) }
    else {
        if ($script:fan.name -eq 'none' -and $backendPref -ne 'none') {
            # the configured backend did not open (lhm needs admin, razer-cli missing): nothing was restored
            # v1.1.1: Turn off asks the task to stop (fan-curve.stop) and the task, which runs as admin, puts every fan
            # header back to the board default on its way out; its exit line, newer than its last start, confirms it
            $done = Get-ExitRestored
            # v1.1.1 (gate note 7): a partial exit restore is reported as partial (exit 1), never as done
            if ($done -and $done.partial) { Write-Log ('restore-auto: restore failed: partial: the fan task put only some fan headers back to board control when it stopped ({0}); not restored: {1}' -f $done.at, $done.failed); $done = $null }
            elseif ($done) { Write-Log ('restore-auto: nothing left to do: the fan task already put the fans back to board control when it stopped ({0})' -f $done.at) }
            elseif ($backendPref -eq 'auto') {
                # auto found nothing writable from this process: a monitor-only PC has nothing to restore, but a task that
                # drives the fan through LHM (admin) cannot be told apart from here, so report it unconfirmed
                Write-Log 'restore-auto: restore failed: no fan control found from here (backend auto); a monitor-only PC has nothing to restore, LHM fan control needs admin'
            }
            else { Write-Log ("restore-auto: restore failed: fan backend {0} did not open (got none)" -f $backendPref) }
            if (-not $done) { $rc = 1 }
        }
        else {
            try {
                Restore-FanOnExit
                if (@($script:hdrRestoreFail).Count -gt 0) { Write-Log ('restore-auto: restore failed: partial: not restored: {0}' -f (@($script:hdrRestoreFail) -join ', ')); $rc = 1 }
                else { Write-Log ("restore-auto: fan back to auto (fan backend {0})" -f $script:fan.name) }
            }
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
# v1.2.5: a copy this script started ends with it (its job). One that ends early, or gives no reading for 5 min (hung), is
# started again after 2, 4, 8 ... at most 60 min; a copy the owner started is never ended for that
$script:hwJob = $null; $script:hwFails = 0; $script:hwNextAt = [datetime]::MinValue; $script:hwGoodAt = [datetime]::MinValue; $script:hwBadAt = $null
function Stop-OwnHwInfo { if ($null -ne $script:hwJob) { Close-KillJob $script:hwJob $null; $script:hwJob = $null; try { [void]$script:hwProc.WaitForExit(5000) } catch {} } }
function Start-HwInfo {
    if (-not $cfg.hwinfoExe -or -not (Test-Path $cfg.hwinfoExe)) { return }
    if ($null -ne $script:hwJob) {
        $dead = $true; try { $dead = $script:hwProc.HasExited } catch {}
        # asked here too: with another CPU source (ThrottleStop) the fan loop does not read it, and that is no hang
        $answers = $null -ne (Read-HwInfo); $now = Get-Date
        if ($answers -or ($null -ne $script:hwBadAt -and $script:hwGoodAt -gt $script:hwBadAt)) { $script:hwBadAt = $null }
        if (-not $answers -and $null -eq $script:hwBadAt) { $script:hwBadAt = $now }
        if ($dead -or ($null -ne $script:hwBadAt -and ($now - $script:hwBadAt).TotalMinutes -ge 5)) {
            if ($script:hwGoodAt -gt $script:hwStarted.AddMinutes(10)) { $script:hwFails = 0 }
            $script:hwFails++; $wait = [math]::Min(60, [math]::Pow(2, [math]::Min(10, $script:hwFails))); $script:hwNextAt = $now.AddMinutes($wait)
            Write-Log ('HWiNFO {0}; started again in {1:N0} min' -f $(if ($dead) { 'ended' } else { 'gave no reading for 5 min and was ended' }), $wait)
            Stop-OwnHwInfo; $script:hwProc = $null; $script:hwStarted = $null; $script:hwBadAt = $null
        }
    }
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
        if ($null -ne $script:hwJob) { Stop-OwnHwInfo }
        else { try { $hwProc.Kill(); $hwProc.WaitForExit(5000) | Out-Null } catch { Write-Log "HWiNFO kill failed: $($_.Exception.Message)" } }
        $running = Get-Process -Name 'HWiNFO64' -ErrorAction SilentlyContinue
        if ($running) { Write-Log 'HWiNFO still running after kill; no second copy started'; return }
    }
    if (-not $running -and (Get-Date) -ge $script:hwNextAt) {
        $job = New-KillJob
        try { $hwProc = Start-Process -FilePath $cfg.hwinfoExe -WindowStyle Minimized -PassThru; if ($null -ne $job) { [void]$script:jobApi::AssignProcessToJobObject($job, $hwProc.Handle) } }
        catch { Close-KillJob $job $null; $script:hwFails++; $script:hwNextAt = (Get-Date).AddMinutes([math]::Min(60, [math]::Pow(2, [math]::Min(10, $script:hwFails)))); throw }
        $script:hwProc = $hwProc; $script:hwStarted = Get-Date; $script:hwJob = $job; $script:hwBadAt = $null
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
        $script:hwGoodAt = Get-Date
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
            $cpuHw.Update(); $script:cpuHwAt = Get-Date
            # v1.0.1: the CPU Total load under LHM too, so the cpu-watch busy trigger (cpuWatch.loadPct) works on lhm
            $ld = $cpuHw.Sensors | Where-Object { $_.SensorType -eq 'Load' -and $_.Name -eq 'CPU Total' } | Select-Object -First 1
            if ($ld -and $null -ne $ld.Value -and $ld.Value -ge 0 -and $ld.Value -le 100) { $script:cpuLoad = [double]$ld.Value }
            # CPU Package first; Core Max only when Package is missing or unreadable (Write-CpuSensor logs which one)
            # v1.1.0: AMD Ryzen names its package temp 'Core (Tctl/Tdie)' (no 'CPU Package'); before Core Max
            foreach ($sn in @('CPU Package', 'Core (Tctl/Tdie)', 'Core Max')) {
                $s = $cpuHw.Sensors | Where-Object { $_.SensorType -eq 'Temperature' -and $_.Name -eq $sn } | Select-Object -First 1
                if ($s -and $null -ne $s.Value -and $s.Value -gt 0 -and $s.Value -lt 120) { $script:cpuSensorNow = $sn; Set-CpuSource 'lhm'; return [double]$s.Value }
            }
        } catch {}
    }
    Set-CpuSource 'gpu-only'
    return $null
}
# v1.2.5: an nvidia-smi that does not answer in nvWaitMs is ended, and not asked again for a growing pause (Get-HungWait);
# meanwhile there is no GPU temp, as when none reads. With several GPUs, one that was read before and is not now counts as
# not read when it was the hottest: a cooler GPU never answers for it, not in LibreHardwareMonitor and not in nvidia-smi
$script:nvWaitMs = 5000; $script:nvHung = 0; $script:nvNextAt = [datetime]::MinValue; $script:nvBad = ''; $script:gpuSeenC = @{}
function Get-GpuTemp {
    # order: LibreHardwareMonitor (NVIDIA, AMD, Intel; the hottest GPU core) -> nvidia-smi (NVIDIA only), asked when no GPU reads
    # there or an NVIDIA one does not read any more. It answers for the NVIDIA GPUs only when it names a temp for each of them,
    # and never for another make. $script:gpuNow (Update-Ceiling reads it): t = the real readings of this poll per GPU, c = the
    # hottest last reading of a GPU that is not read now
    if ($null -eq $script:gpuSeenC) { $script:gpuSeenC = @{} }; if ($null -eq $script:gpuCore) { $script:gpuCore = @{} }
    $t = @{}; $nvAll = 0; $nvOut = @(); $i = -1
    foreach ($g in @($script:gpuHw)) {
        $i++; $k = "lhm$i"; $isNv = ([string]$g.HardwareType -eq 'GpuNvidia'); if ($isNv) { $nvAll++ }
        try {
            $g.Update()
            $s = $g.Sensors | Where-Object { [string]$_.SensorType -eq 'Temperature' -and $_.Name -eq 'GPU Core' } | Select-Object -First 1
            # a GPU that had a core sensor stays with it: another sensor of the card never answers for it
            if ($s) { $script:gpuCore[$k] = $true } elseif (-not $script:gpuCore[$k]) { $s = $g.Sensors | Where-Object { [string]$_.SensorType -eq 'Temperature' } | Select-Object -First 1 }
            if ($s -and $null -ne $s.Value) { $v = [double]$s.Value; if ($v -gt 0 -and $v -lt 120) { $t[$k] = $v; $script:gpuSeenC[$k] = $v } }
        } catch {}
        if ($isNv -and -not $t.ContainsKey($k)) { $nvOut += $k }
    }
    # every NVIDIA GPU reads in LibreHardwareMonitor: what nvidia-smi said before is not needed any more
    if ($nvAll -gt 0 -and $nvOut.Count -eq 0) { foreach ($k in @($script:gpuSeenC.Keys)) { if ($k -like 'nv*') { $script:gpuSeenC.Remove($k) } } }
    $best = ($t.Values | Measure-Object -Maximum).Maximum
    if (($null -eq $best -or @($nvOut | Where-Object { $script:gpuSeenC.ContainsKey($_) }).Count -gt 0) -and (Get-Date) -ge $script:nvNextAt) {
        $nv = Get-Command 'nvidia-smi' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        $r = $null; $ran = $false
        if ($nv) { try { $r = Invoke-Program $nv.Source '--query-gpu=temperature.gpu --format=csv,noheader,nounits' $script:nvWaitMs; $ran = $true } catch {} }
        if ($ran -and $null -eq $r) {
            $script:nvHung++; $wait = Get-HungWait $script:nvHung; $script:nvNextAt = (Get-Date).AddSeconds($wait)
            # no output here: this returns a value (Write-Log also writes to the output stream)
            $null = Write-Log ('nvidia-smi did not answer in {0:N0} s and was ended; next try in {1:N0} s, no GPU temp until then' -f ($script:nvWaitMs / 1000), $wait)
        } elseif ($ran) {
            $script:nvHung = 0; $script:nvNextAt = [datetime]::MinValue
            # one line per NVIDIA GPU, in its own order: which line is which GPU is not known here, so the hottest one counts
            $nt = @{}; $n = -1
            if ($r.code -eq 0) { foreach ($ln in @($r.out.Trim() -split '\r?\n')) { $n++; if ($ln -match '^\s*(\d+)\s*$') { $v = [double]$Matches[1]; if ($v -gt 0 -and $v -lt 120) { $nt["nv$n"] = $v } } } }
            if ($nvAll -gt 0 -and $nt.Count -ge $nvAll) {
                $v = ($nt.Values | Measure-Object -Maximum).Maximum; foreach ($k in $nvOut) { $t[$k] = $v; $script:gpuSeenC[$k] = $v }
                foreach ($k in @($script:gpuSeenC.Keys)) { if ($k -like 'nv*') { $script:gpuSeenC.Remove($k) } }
            } else { foreach ($k in $nt.Keys) { $t[$k] = $nt[$k]; $script:gpuSeenC[$k] = $nt[$k] } }
            $bad = $(if ($r.code -ne 0) { 'failed with exit code {0}' -f $r.code } elseif ($nt.Count -eq 0) { 'gave no temperature' } elseif ($nt.Count -lt $nvAll) { 'gave {0} temperature(s) for {1} NVIDIA GPUs' -f $nt.Count, $nvAll } else { '' })
            if ($bad -and $script:nvBad -ne $bad) { $null = Write-Log ('nvidia-smi {0}: no GPU temp until it answers' -f $bad) }
            $script:nvBad = $bad
        }
    }
    $best = ($t.Values | Measure-Object -Maximum).Maximum; $lost = $null
    foreach ($k in @($script:gpuSeenC.Keys)) { if (-not $t.ContainsKey($k) -and ($null -eq $lost -or $script:gpuSeenC[$k] -gt $lost)) { $lost = $script:gpuSeenC[$k] } }
    $script:gpuNow = @{ t = $t; c = $lost }
    if ($null -ne $best -and ($null -eq $lost -or $lost -le $best)) { return [double]$best }
    return $null
}

# ---- rpm limits (validated: 2000..5000, steps of 100) ----
$maxRpm = Get-ValidRpm $(if ($null -ne $cfg.maxRpm) { $cfg.maxRpm } else { 5000 })
$minRpm = [int][math]::Min($maxRpm, (Get-ValidRpm $(if ($null -ne $cfg.minRpm) { $cfg.minRpm } else { 2600 })))
$fallbackRpm = Get-ValidRpm $(if ($null -ne $cfg.fallbackRpm) { $cfg.fallbackRpm } else { 4000 })

# ---- curve ----
$points = @($cfg.curve | ForEach-Object { , @([double]$_[0], (Get-ValidRpm $_[1])) })
# v1.2.0: the single curve under the active profile (its laptop part): the profile's own curve or the config's, read
# shiftC later, plus offsetRpm and the learned trim (rpm), inside the profile's minRpm..maxRpm (never outside the config's)
$script:lapPts = $points; $script:lapShift = 0.0; $script:lapOff = 0.0; $script:lapMin = $minRpm; $script:lapMax = $maxRpm; $script:lapTrimRpm = 0; $script:lapLr = $null
function Update-LaptopCurve {
    $l = $(if ($script:prof) { $script:prof.laptop } else { $null })
    $script:lapPts = $(if ($l -and $l.curve) { @($l.curve | ForEach-Object { , @([double]$_[0], (Get-ValidRpm $_[1])) }) } else { $points })
    $script:lapShift = $(if ($l) { [double]$l.shiftC } else { 0.0 })
    $span = [math]::Max(100, $maxRpm - $minRpm)
    # Get-Push first, learning on or off: off ends the extra speed
    $push = $(if ($script:perHeader) { 0.0 } else { Get-Push $script:lapLr 'fan' })
    $trim = $(if ((Test-LearnOn) -and -not $script:perHeader) { (Get-Trim 'fan') + $push } else { 0.0 })
    $script:lapTrimRpm = [int]([math]::Round($trim * $span / 100.0 / 100.0, [MidpointRounding]::AwayFromZero) * 100)
    $script:lapOff = $(if ($l) { [double]$l.offset } else { 0.0 }) + $script:lapTrimRpm
    $script:lapMin = [int][math]::Min($maxRpm, [math]::Max($minRpm, $(if ($l -and $null -ne $l.min) { Get-ValidRpm $l.min } else { $minRpm })))
    $script:lapMax = [int][math]::Max($script:lapMin, [math]::Min($maxRpm, $(if ($l -and $null -ne $l.max) { Get-ValidRpm $l.max } else { $maxRpm })))
}
function Get-CurveRpm([double]$t) {
    $pp = $script:lapPts; $t = $t - $script:lapShift
    if ($t -le $pp[0][0]) { $r = $pp[0][1] }
    elseif ($t -ge $pp[-1][0]) { $r = $pp[-1][1] }
    else {
        for ($i = 0; $i -lt $pp.Count - 1; $i++) {
            $a = $pp[$i]; $b = $pp[$i + 1]
            if ($t -ge $a[0] -and $t -le $b[0]) {
                $r = $a[1] + ($b[1] - $a[1]) * ($t - $a[0]) / ($b[0] - $a[0]); break
            }
        }
    }
    $r = [int]([math]::Round(($r + $script:lapOff) / 100) * 100)
    return [int][math]::Max($script:lapMin, [math]::Min($script:lapMax, (Get-ValidRpm $r)))
}

# the thermal log's fans column and fan-auto.json's rows per fan for this poll (the per-header fans or the single-curve
# fan): $fanRead = the fan rpm read back ($null = none), $tmax = the max temp ($null = none readable)
function Get-PollFanRows([int]$current, $fanRead, $tmax) {
    $fanRows = @(); $fanTxt = ''
    if ($script:perHeader) {
        $drvModes = @('software', 'dry-run', 'monitor', 'fixed')
        $fanTxt = (@($script:hdrs | Where-Object { $_.mode -in $drvModes } | ForEach-Object { '{0}={1}%/{2}rpm/{3}C/{4}' -f $_.name, $_.st.pct, $(if ($null -ne $_.rpm) { [int]$_.rpm } else { '-' }),
                    $(if ($null -ne $_.raw) { ([double]$_.raw).ToString('0.0', $invC) } else { '-' }), $(if ($_.eff -and $null -ne $_.eff.trim) { ([double]$_.eff.trim).ToString('+0;-0;0', $invC) } else { '0' }) }) -join '; ')
        $fanRows = @($script:hdrs | Where-Object { $_.role -in @('radiator', 'case') -or $_.pump } | ForEach-Object {
                [ordered]@{ name = $_.name; role = $_.role; mode = $_.mode; pct = $(if ($_.mode -in $drvModes) { $_.st.pct } else { $null })
                    trimPct = $(if ($_.eff -and $null -ne $_.eff.trim) { [math]::Round([double]$_.eff.trim, 1) } else { $null }); learnWhy = (Get-LearnWhy $_.lr)
                    gainC10 = $(if ($_.lr -and $null -ne $_.lr.gain) { [math]::Round([double]$_.lr.gain, 1) } else { $null }); settleSec = $(if ($null -ne $script:learn.tau[$_.name]) { [math]::Round([double]$script:learn.tau[$_.name]) } else { $null })
                    floorPct = $(if ($null -ne ($fl = Get-Floor ([string]$_.name))) { [math]::Round($fl, 1) } else { $null })
                    pinnedPct = $script:ctl.pins[[string]$_.name]; note = $_.note } })
    } else {
        $frv = $(if ($null -ne $fanRead) { [int]$fanRead } else { '-' })
        $fanTxt = 'fan={0}rpm/{1}rpm/{2}C/{3}' -f $current, $frv, $(if ($null -ne $tmax) { ([double]$tmax).ToString('0.0', $invC) } else { '-' }), $script:lapTrimRpm.ToString('+0;-0;0', $invC)
        $fanRows = @([ordered]@{ name = 'fan'; role = 'laptop'; mode = $script:fan.name; rpm = $current; trimRpm = $script:lapTrimRpm; learnWhy = (Get-LearnWhy $script:lapLr)
                gainC10 = $(if ($script:lapLr -and $null -ne $script:lapLr.gain) { [math]::Round([double]$script:lapLr.gain, 1) } else { $null }); settleSec = $(if ($null -ne $script:learn.tau['fan']) { [math]::Round([double]$script:learn.tau['fan']) } else { $null })
                floorPct = $(if ($null -ne ($fl = Get-Floor 'fan')) { [math]::Round($fl, 1) } else { $null })
                pinnedRpm = $script:ctl.pinRpm; note = (@($(if ($script:ceil) { 'hard ceiling: ' + $script:ceilWhy } elseif ($null -ne $script:ctl.pinRpm) { 'pinned in the app' }), $(if ($script:lapLostTxt -and -not ($script:ceil -and $script:ceilWhy -like 'no GPU temp*')) { $script:lapLostTxt })) -ne $null -join '; ') })
    }
    return @{ txt = $fanTxt; rows = $fanRows }
}

# ---- reactive parts (each with an on/off switch in fan-curve.json, default on) ----
function Get-CfgNum([string]$name, [double]$def) { $v = $cfg.$name; if ($null -eq $v) { return $def }; try { return [double]$v } catch { return $def } }
# an on/off value, one rule for every on/off key (the switches below and roomTempFixed) and the same as the app's
# ReactiveStore.ScriptOn (its Settings reader ReactiveStore.Load, MainWindow.DriveParams and ReactiveStore.IndoorParams
# all call it): a JSON true = on; a string "true" (trimmed, any case, so " true " is on) or the number 1 = on; anything
# else (false, "false", "yes", "1", 0, 2, an array) = off. A missing or null key is the caller's default
function Test-CfgOn($v) {
    if ($v -is [bool]) { return $v }
    if ($v -is [string]) { return [string]::Equals($v.Trim(), 'true', [System.StringComparison]::OrdinalIgnoreCase) }
    if ($v -is [int] -or $v -is [long] -or $v -is [double] -or $v -is [decimal]) { return ([double]$v -eq 1) }
    return $false
}
# a switch (boostEnabled, rampDownEnabled, ambientEnabled): missing or null = on, else Test-CfgOn
function Get-CfgOn([string]$name) {
    $v = $cfg.$name; if ($null -eq $v) { return $true }
    return [bool](Test-CfgOn $v)
}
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
$rampStep = [int]([math]::Max(100, [math]::Round((Get-CfgNum 'rampDownStep' 200) / 100.0, [MidpointRounding]::AwayFromZero) * 100))
$rampEvery = [math]::Max(1, (Get-CfgNum 'rampDownEverySec' 15))
# ambient floor: room above ambientBaseC raises minRpm by ambientRpmPerC per C (capped at maxRpm); unknown or older
# than 2 h = no change. Humidity never changes the fan, so it is neither logged nor shown (ambient.json keeps the raw value).
$ambOn = Get-CfgOn 'ambientEnabled'
$ambBase = Get-CfgNum 'ambientBaseC' 25
$ambPerC = [math]::Max(0, (Get-CfgNum 'ambientRpmPerC' 100))
$ambEvery = [math]::Max(60, (Get-CfgNum 'ambientEverySec' 900))
$ambTimeoutSec = 10
$ambStaleSec = 7200
# indoor estimate (v1.2.3; the owner is almost always indoors), derived from the Open-Meteo OUTDOOR temp, deterministic:
#   indoor = clamp(min(outdoor + roomRiseC, roomTempC), 10, 40)
# - cold outside: no heating, so the room sits roomRiseC (default 4 C, 0..10) above the outdoor temp (body, PC and sun
#   heat in a closed room): outdoor 16 -> 20;
# - hot outside: the AC holds the room at roomTempC (default 24 C, 10..40; the older key indoorSetpointC is read when
#   roomTempC is missing): the warmest the room gets, so outdoor 30 or 35 -> 24;
# - no outdoor temp (no location, a failed fetch, ambient.json missing, of another place, older than 2 h or dated more
#   than 10 min ahead of the clock) = roomTempC alone (the warm
#   end: more fan, never less, while the weather is unknown);
# - a fixed room (the owner override): roomTempFixed on (Test-CfgOn: true, " true ", 1; missing = off) or the older
#   outdoorNudge 0 = roomTempC always, the outdoor
#   temp ignored. outdoorNudge > 0 and outdoorNudgeMaxC (1.0.2 to 1.2.2: a fixed roomTempC, default 26, nudged x0.6
#   of the gap toward the outdoor temp, up to 6 C either way) are no longer read.
# Hot days raise the floor only when roomTempC is above ambientBaseC: the estimate never exceeds roomTempC.
# Every number is held inside its README range; a room temp outside is logged and clamped. Get-IndoorParams is the one
# reader of these keys (tests/room.tests.ps1 loads it; app ReactiveStore.IndoorParams is its twin)
function Get-IndoorParams($c) {
    $room = 24.0; $raw = $null
    if ($null -ne $c.roomTempC) { try { $room = [double]$c.roomTempC; $raw = $room } catch {} }
    elseif ($null -ne $c.indoorSetpointC) { try { $room = [double]$c.indoorSetpointC; $raw = $room } catch {} }
    if ([double]::IsNaN($room) -or [double]::IsInfinity($room)) { $room = 24.0; $raw = $null }
    # double literals: [math]::Min(1, 0.1) picks the int overload in PowerShell and returns 0
    $room = [double][math]::Max(10.0, [math]::Min(40.0, [double]$room))
    $rise = 4.0
    if ($null -ne $c.roomRiseC) { try { $rise = [double]$c.roomRiseC } catch {} }
    if ([double]::IsNaN($rise) -or [double]::IsInfinity($rise)) { $rise = 4.0 }
    $rise = [double][math]::Max(0.0, [math]::Min(10.0, [double]$rise))
    $fixed = ($null -ne $c.roomTempFixed -and [bool](Test-CfgOn $c.roomTempFixed))
    if (-not $fixed -and $null -ne $c.outdoorNudge) { try { $fixed = ([double]$c.outdoorNudge -eq 0) } catch {} }
    return @{ room = $room; raw = $raw; rise = $rise; fixed = $fixed }
}
$ip0 = Get-IndoorParams $cfg
$indoorSetC = [double]$ip0.room; $roomRiseC = [double]$ip0.rise; $roomFixed = [bool]$ip0.fixed
if ($null -ne $ip0.raw -and [double]$ip0.raw -ne $indoorSetC) { Write-Log ('roomTempC {0} C is outside 10..40: using {1} C' -f ([double]$ip0.raw).ToString([cultureinfo]::InvariantCulture), $indoorSetC.ToString([cultureinfo]::InvariantCulture)) }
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
    # the Open-Meteo OUTDOOR temp (the Room (est.) estimate is derived from it: min(outdoor + roomRiseC, roomTempC)); humidity drives nothing, so it is not logged
    Write-Log ("ambient: outdoor={0:N1} C (Open-Meteo, {1}, {2},{3})" -f $t, $locName, $locLatQ.ToString($invC), $locLonQ.ToString($invC))
}
function Read-AmbientCache {
    try {
        if (-not (Test-Path -LiteralPath $ambCachePath)) { return }
        $c = Get-Content -LiteralPath $ambCachePath -Raw | ConvertFrom-Json
        if ($null -eq $c.tempC -or -not $c.at) { return }
        if ([double]::IsNaN([double]$c.tempC) -or [double]::IsInfinity([double]$c.tempC)) { return }
        # a cache of another location is not this room
        if ($null -eq $c.latitude -or $null -eq $c.longitude -or [math]::Abs([double]$c.latitude - $locLatQ) -gt 0.011 -or [math]::Abs([double]$c.longitude - $locLonQ) -gt 0.011) { return }
        # 'at' as the app's ReadAmbient reads it (AssumeLocal): an offset or a Z = that instant; no offset = local time
        # (Set-Ambient always writes an offset; a no-offset 'at' is a hand-edited or another tool's file)
        $at = if ($c.at -is [datetime]) { $c.at } else { [datetime]::Parse([string]$c.at, $invC, [System.Globalization.DateTimeStyles]::AssumeLocal) }
        if ($at.Kind -eq [DateTimeKind]::Unspecified) { $at = [datetime]::SpecifyKind($at, [DateTimeKind]::Local) }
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
        # let go of once it has really stopped (Update-Ambient): never a second fetch beside one that hangs
        $script:ambPs = $null; $script:ambStuck = $ps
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
    if ($script:ambStuck) {
        if ([string]$script:ambStuck.InvocationStateInfo.State -in @('Running', 'Stopping')) { return }
        try { $script:ambStuck.Dispose() } catch {}; $script:ambStuck = $null
    }
    $now = Get-Date
    if ($now -lt $script:ambNextAt) { return }
    $script:ambNextAt = $now.AddSeconds($ambEvery)
    try { Start-AmbientFetch } catch { Set-AmbientFail $_.Exception.Message }
}
# the indoor estimate (the room-temp floor and, v1.2.2, the thermal health check read the same one; v1.2.3 formula
# above): room = min(outdoor + roomRiseC, roomTempC) held in 10..40 from a fresh outdoor temp, roomTempC with a fixed
# room or no fresh outdoor temp; known = ambientEnabled and an outdoor temp at most 2 h old and at most 10 min ahead
# (else why says what is missing); basis = how the value was reached (the log's ambient= note)
function Get-IndoorEstimate([datetime]$now) {
    $a = $script:amb
    $out = $null; $outNote = 'outdoor unknown'; $why = ''
    if (-not $ambOn) { $why = 'ambientEnabled is false' }
    elseif ($a -and $null -ne $a.tempC) {
        $age = ($now - $a.at).TotalSeconds
        if ($age -gt $ambStaleSec) { $outNote = 'outdoor stale {0} min' -f [int]($age / 60); $why = ('the outdoor temp is {0} min old' -f [int]($age / 60)) }
        # dated more than 10 min ahead of the clock (the clock was set back): not trusted, as the app's ReadAmbient
        elseif ($age -lt -600) { $outNote = 'outdoor dated {0} min ahead' -f [int](-$age / 60); $why = ('the outdoor temp is dated {0} min ahead of the clock' -f [int](-$age / 60)) }
        else { $out = [double]$a.tempC; $outNote = 'outdoor ' + $out.ToString('0.0', $invC) + 'C' }
    } else { $why = 'no outdoor temp: no location set, or not fetched yet' }
    $rs = $indoorSetC.ToString('0.0', $invC)
    if ($roomFixed) { $room = $indoorSetC; $basis = 'fixed roomTempC {0}C, {1} not used' -f $rs, $outNote }
    elseif ($null -eq $out) { $room = $indoorSetC; $basis = 'roomTempC {0}C, {1}' -f $rs, $outNote }
    else {
        $warm = $out + $roomRiseC
        $room = [math]::Max(10.0, [math]::Min(40.0, [math]::Min($warm, $indoorSetC)))
        $basis = $(if ($warm -le $indoorSetC) { '{0} +{1}C unheated, under the AC cap {2}C' -f $outNote, $roomRiseC.ToString('0.0', $invC), $rs }
            else { '{0} +{1}C would be {2}C, the AC holds roomTempC {3}C' -f $outNote, $roomRiseC.ToString('0.0', $invC), $warm.ToString('0.0', $invC), $rs })
    }
    return @{ room = [math]::Round([double]$room, 1); known = ($ambOn -and $null -ne $out); out = $out; outNote = $outNote; why = $why; basis = $basis }
}
function Get-AmbientFloor([datetime]$now) {
    # returns @{ floor = effective minRpm; note = why }
    if (-not $ambOn) { return @{ floor = $minRpm; note = 'off' } }
    $ie = Get-IndoorEstimate $now
    $room = [double]$ie.room
    $src = 'indoor {0}C ({1})' -f $room.ToString('0.0', $invC), $ie.basis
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

# ---- per-header control: detect the headers, write hardware.json, generate "headers" when the config has none ----
if (-not $sim -or $SimHeaders) {
    try { Initialize-Headers } catch { Write-Log "headers: detection failed: $($_.Exception.Message)"; $script:perHeader = $false }
    # the legacy lhm controls (-Calibrate, -RestoreAuto) never hold a pump or an empty header
    if ($script:perHeader) {
        $script:lhmControls = @($script:lhmControls | Where-Object { $c = $_; -not @($script:hdrs | Where-Object { ($_.pump -or -not $_.seen) -and $_.ctl -and [string]$_.ctl.Name -eq [string]$c.Name }).Count })
    }
}
# v1.2.0 test hook: the auto-switch load and the fan-control.json edits per poll (-SimLoad, or the -SimHeaders fixture's
# own "load" / "control" keys)
if ($SimLoad) { $script:simLd = Get-Content -LiteralPath $SimLoad -Raw | ConvertFrom-Json }
elseif ($script:simHdr -and ($null -ne $script:simHdr.load -or $null -ne $script:simHdr.control)) { $script:simLd = $script:simHdr }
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
$tgtDownStep = [int][math]::Max(100, (Get-CfgNum 'targetDownStepRpm' 200))
# rate limit of the down steps (hysteresis is the margin band; anti-windup: the loop rpm is clamped to curve..maxRpm
# every poll and never steps up while the temp is falling, so no error piles up while the fan sits at a bound)
$tgtDownEvery = [math]::Max(3.0, [math]::Min(120.0, [double](Get-CfgNum 'targetDownEverySec' 15)))
$script:tgtPrevErr = $null; $script:tgtDownAt = [datetime]::MinValue
Write-Log ("mode: {0}{1}; ambient floor uses the indoor estimate ({2})" -f $(if ($tmode) { 'target' } else { 'curve' }),
    $(if ($tmode) { " (cpu {0} C, gpu {1} C, margin {2} C, +{3} rpm/C up to +{4} while above and rising, -{5} rpm every {6} s below by the margin; the curve is the floor)" -f $cpuTargetC, $gpuTargetC, $tgtMargin, $tgtGain, $tgtMaxStep, $tgtDownStep, $tgtDownEvery } else { '' }),
    $(if ($roomFixed) { 'fixed room {0} C: roomTempFixed true or outdoorNudge 0, the outdoor temp is not used' -f $indoorSetC.ToString($invC) }
      else { 'min(outdoor + {0} C, roomTempC {1} C), roomTempC alone with no fresh outdoor temp' -f $roomRiseC.ToString($invC), $indoorSetC.ToString($invC) }))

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

# v1.1.1 Turn off: the app drops fan-curve.stop next to the config and waits; this (elevated) loop sees it within one
# poll, leaves the loop, and its exit restore (finally, Restore-FanOnExit) puts every written header back to the board
# default. Stop-ScheduledTask would kill the script before that restore, and the app cannot write LHM fan controls
# without admin. A stop file left from before this start is removed first
$script:stopPath = Join-Path $cfgDir 'fan-curve.stop'
if (-not $Once) { try { if (Test-Path -LiteralPath $script:stopPath) { [System.IO.File]::Delete($script:stopPath) } } catch {} }
try {
    while ($true) {
        # -SimHeaders "stopAtPoll": N drops the stop file before poll N, as the app's Turn off does (tests, -Config only)
        if ($script:simHdr -and $Config -and $null -ne $script:simHdr.stopAtPoll -and $simIdx -eq [int]$script:simHdr.stopAtPoll) { [System.IO.File]::WriteAllText($script:stopPath, 'stop') }
        if (-not $Once -and (Test-Path -LiteralPath $script:stopPath)) {
            try { [System.IO.File]::Delete($script:stopPath) } catch {}
            Write-Log 'stop: Turn off asked the fan task to stop; the fans go back to board control before it exits'
            break
        }
        if ($sim) {
            if ($simIdx -ge $simList.Count) { break }
            if ($simIdx -gt 0) { $script:simNow = $script:simNow.AddSeconds($simStep) }
        } else {
            try { Invoke-ThrottleStopPrune } catch { Write-Log "throttlestop prune failed: $($_.Exception.Message)" }   # start, then once per day
        }
        $wantNow = 0; $script:razerSafetyHung = $false; $script:gpuNow = $null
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
            # v1.2.0: the profile (pin, auto rule or default), the hard ceiling and the load numbers, before any fan is set
            $script:simPoll = $(if ($sim) { [math]::Max(0, $simIdx - 1) } else { 0 })
            # a failure in the profile layer (a bad config value, a file it reads) keeps the last profile and never skips the
            # hard ceiling or the fan writes below; logged once per distinct message
            try {
                Invoke-SimControl
                Update-ProfileConfig
                $script:gpuLoadNow = Get-GpuLoad
                $script:cpuWNow = $(try { Get-CpuPowerW } catch { $null })
                $ck = $(try { Get-CpuClock } catch { @{ avg = $null; max = $null } }); $script:cpuMHzNow = $ck.avg; $script:cpuMaxMHzNow = $ck.max
                Select-Profile (Get-Now)
                $script:profErr = ''
            } catch { if ($script:profErr -ne $_.Exception.Message) { $script:profErr = $_.Exception.Message; Write-Log ('profile: error, the last profile stays: {0}' -f $_.Exception.Message) }
                if (-not $script:prof) { $script:profName = $script:profDefault; $script:prof = $script:profiles[$script:profDefault]; $script:profWhy = 'default (the profile layer failed: ' + $script:profErr + ')' } }
            # the ceiling check itself failing = the safe side: full speed until it works again
            try { Update-Ceiling $cpu $gpu } catch { if (-not $script:ceil) { Write-Log ('ceiling: check failed ({0}): every driven fan at full speed' -f $_.Exception.Message) }; $script:ceil = $true; $script:ceilWhy = 'ceiling check failed' }
            try { Update-LaptopCurve } catch { Write-Log ('profile: laptop curve not updated: {0}' -f $_.Exception.Message) }
            if ($script:perHeader) {
                if ($script:simHdr) { $script:simHdrIdx = [math]::Max(0, $simIdx - 1) }
                try { Invoke-Headers $cpu $gpu ($loop % [int]$cfg.verifyEveryLoops -eq 0); $script:hdrFail = 0 }
                catch {
                    $script:hdrFail++; Write-Log "headers: error: $($_.Exception.Message)"
                    # under the hard ceiling every written header still gets its 100%, each on its own; else 3 in a row: every
                    # written header back to the board default (never left at a stale low percent)
                    if ($script:ceil) { foreach ($h in $script:hdrs) { if ($h.written) { try { Set-HeaderPct $h 100; $h.lastPct = 100 } catch {} } } }
                    elseif ($script:hdrFail -ge 3) { try { Restore-Headers; Write-Log 'headers: 3 errors in a row, written headers back to the board default' } catch {} }
                }
            }
            # v1.2.5: a temp that was read before and is not now goes on counting with its last reading, so losing the hotter
            # sensor never slows the fan, also not when the ceiling it caused lets go; only a slower step of the learner waits
            $cpuC = $cpu; $gpuC = $gpu; $lostN = @(); $lostT = @()
            if ($null -eq $cpu -and $null -ne $script:cpuLastC) { $cpuC = $script:cpuLastC; $lostN += 'CPU'; $lostT += (Get-LostText 'cpu' $script:cpuLostAt $cpuC) }
            if ($null -eq $gpu -and $null -ne $script:gpuLastC) { $gpuC = $script:gpuLastC; $lostN += 'GPU'; $lostT += (Get-LostText 'gpu' $script:gpuLostAt $gpuC) }
            $lostC = ($lostN.Count -gt 0); $script:lapLost = $lostN -join ', '; $script:lapLostTxt = $(if ($lostC) { ($lostT -join '; ') + $script:lostCounts } else { '' })
            if ($script:lapLr) { $script:lapLr.lost = '' }
            $noTemp = ($null -eq $cpu -and $null -eq $gpu)
            if ($noTemp -and -not $script:ceil) { throw 'no temperature readable' }
            if ($noTemp -and -not $lostC) {
                # no CPU and no GPU temp, none ever read, while the hard ceiling holds (Update-Ceiling names the sensor loss): no
                # curve can run without a temp, yet the ceiling holds here as on the per-header path (Invoke-Headers above): the single-curve
                # fan's target is maxRpm every poll, written on a change and re-asserted on the verify poll; the log line, the
                # thermal log and fan-auto.json go on. The curve state (samples, rise, hysteresis) waits for a temp
                $now = Get-Now; $target = $maxRpm
                # v1.2.4: the rpm the fan ran before the ceiling (and its ramp clock) kept as the ceiling's shadow, unless a
                # ceiling that already holds keeps one: released, the fan drops straight back to its curve from there
                if ($null -eq $script:ceilShadow) { $script:ceilShadow = @{ rpm = $current; at = $lastChangeAt } }
                $verify = ($loop % [int]$cfg.verifyEveryLoops -eq 0)
                $reassert = (Test-Reassert $verify $current $target)
                $why = 'final={0} ramp=ceiling (no temperature readable: the curve cannot run) profile={1} ceiling="{2}"' -f $target, $script:profName, $script:ceilWhy
                $sig = 'notemp|{0}' -f $target
                $fanTok = ''; $fr = $null
                if ($script:fan.name -in @('none', 'lhm')) { $fr = Read-FanRpm; $fanTok = ' fan=' + $(if ($null -ne $fr) { "$fr" } else { '-' }) }
                if ($script:fan.name -eq 'none') {
                    if ($target -ne $current -or $Once -or $sim -or $sig -ne $lastSig) { Write-Log ("cpu=- gpu=- target={0} monitor-only{1} | {2}" -f $target, $fanTok, $why) }
                } elseif ($target -ne $current -or $reassert) {
                    Set-FanRpm $target $true
                    Write-Log ("cpu=- gpu=- -> {0} rpm{1}{2} | {3}" -f $target, $fanTok, $(if ($reassert -and $target -eq $current) { ' (re-assert)' } else { '' }), $why)
                } elseif ($Once -or $sim -or $sig -ne $lastSig) {
                    Write-Log ("cpu=- gpu=- target={0} unchanged{1} | {2}" -f $target, $fanTok, $why)
                }
                if ($target -ne $current) { $lastChangeAt = $now }
                $current = $target; $lastSig = $sig
                $pr = Get-PollFanRows $current $(if ($fanTok -and $null -ne $fr) { [int]$fr } else { $null }) $null
                Write-ThermalRow $now $cpu $gpu $pr.txt
                Write-AutoStatus $now $pr.rows
                if ($script:learnDirty -and ($now - $script:learnSavedAt).TotalSeconds -ge 300) { Save-LearnFile }
                $failStreak = 0
                $loop++
                if ($Once) { break }
                if (-not $sim) { Start-Sleep -Seconds ([int]$cfg.intervalSec) }
                continue
            }
            # the curve state goes on with the last readings, also with no temp read at all ($noTemp: the fan runs at maxRpm), so a
            # release is never slower than with every reading there
            $tmax = (@($cpuC, $gpuC) | Where-Object { $null -ne $_ } | Measure-Object -Maximum).Maximum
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
                if ($null -ne $cpuC) { $errs += ([double]$cpuC - $cpuTargetC) }
                if ($null -ne $gpuC) { $errs += ([double]$gpuC - $gpuTargetC) }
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
            # 4 ramp: up immediate, down at most rampStep per rampEvery since the last change. v1.2.4: under the hard
            # ceiling the ramp goes on from the rpm it would run without it ($script:ceilShadow, kept below), never from
            # the maxRpm the ceiling forced: released, the fan drops straight back to the curve, no ramp-down from maxRpm
            $rCur = $current; $rAt = $lastChangeAt; $fromCeil = $false
            if ($null -ne $script:ceilShadow) { $rCur = [int]$script:ceilShadow.rpm; $rAt = $script:ceilShadow.at; $script:ceilShadow = $null; $fromCeil = (-not $script:ceil) }
            $ramp = 'none'
            if ($rCur -eq 0 -or $want -ge $rCur) { $target = $want; if ($rCur -ne 0 -and $want -gt $rCur) { $ramp = 'up' } }
            elseif (-not $rampOn) { $target = $want; $ramp = 'down direct' }
            elseif ($boostDrop -gt 0) { $target = [int][math]::Max($want, $rCur - $boostDrop); $ramp = 'down -{0} (short boost)' -f ($rCur - $target) }
            elseif (($now - $rAt).TotalSeconds -ge $rampEvery) { $target = [int][math]::Max($want, $rCur - $rampStep); $ramp = 'down -{0}' -f ($rCur - $target) }
            else { $target = $rCur; $ramp = 'hold {0:N0}s' -f ($rampEvery - ($now - $rAt).TotalSeconds) }
            $boostDrop = 0
            # v1.2.0: a pinned rpm (fan-control.json "pinRpm", the single-curve fan) replaces the target; the hard ceiling beats
            # everything: maxRpm at once
            if ($null -ne $script:ctl.pinRpm -and -not $script:perHeader) { $target = Get-ValidRpm $script:ctl.pinRpm; $ramp = 'pinned' }
            if ($fromCeil -and $target -ne $current) { $ramp = 'ceiling released: {0} -> {1}{2}' -f $current, $target, $(if ($ramp -ne 'none') { ' (' + $ramp + ')' } else { '' }) }
            if ($script:ceil) { $script:ceilShadow = @{ rpm = $target; at = $(if ($target -ne $rCur) { $now } else { $rAt }) }; $target = $maxRpm; $ramp = 'ceiling' }
            # v1.2.0: the single-curve learner (a per-header desktop learns per fan in Invoke-Headers); percent = of minRpm..maxRpm
            # (as there: a lost temp counts with its last reading, and a ceiling only a lost sensor caused does not stop it)
            if (-not $script:perHeader -and (-not $script:ceil -or $script:ceilSoft) -and $null -eq $script:ctl.pinRpm -and (Test-LearnOn)) {
                $errs2 = @()
                if ($null -ne $cpuC) { $errs2 += ([double]$cpuC - $script:prof.cpuTargetC) }
                if ($null -ne $gpuC) { $errs2 += ([double]$gpuC - $script:prof.gpuTargetC) }
                if ($errs2.Count -gt 0) {
                    if (-not $script:lapLr) { $script:lapLr = New-LearnState }
                    $spanL = [math]::Max(100, $maxRpm - $minRpm)
                    $lapT = @{}; if ($null -ne $cpuC) { $lapT['cpu'] = [double]$cpuC }; if ($null -ne $gpuC) { $lapT['gpu'] = [double]$gpuC }
                    $staleL = ($lostC -and ($noTemp -or $tmax -gt (@($cpu, $gpu) | Where-Object { $null -ne $_ } | Measure-Object -Maximum).Maximum))
                    $rpmL = $(if ($script:ceil) { [double]$script:ceilShadow.rpm } else { [double]$target })
                    Step-Learn $script:lapLr 'fan' ([double](($errs2 | Measure-Object -Maximum).Maximum)) (($rpmL - $minRpm) * 100.0 / $spanL) ([double]$tmax) $script:cpuWNow ($up -ge $script:lapMax) ($up -le $script:lapMin) $now $lapT $script:lapLost $staleL $(if ($script:lapMax -ge $maxRpm) { 100.0 } else { ($script:lapMax - $minRpm) * 100.0 / $spanL })
                }
            }
            $wantNow = $target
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
            # v1.2.0: the active profile (and the ceiling when on) at the end of the line
            if ($lostC) { $why += (' not-read="{0}"' -f (@($(if ($null -eq $cpu -and $null -ne $cpuC) { 'CPU, last {0} C counts' -f $cpuC.ToString('0.0', $invC) }), $(if ($null -eq $gpu -and $null -ne $gpuC) { 'GPU, last {0} C counts' -f $gpuC.ToString('0.0', $invC) })) -ne $null -join '; ')); $sig += '|not-read' }
            $why += (' profile={0}{1}' -f $script:profName, $(if ($script:ceil) { ' ceiling="' + $script:ceilWhy + '"' } else { '' }))
            $head = 'cpu={0} gpu={1} avg={2:N1}' -f $cpu, $gpu, $tavg
            if ($noTemp) { $head = 'cpu=- gpu=-'; $sig = 'notemp|{0}' -f $target; $why = 'final={0} ramp=ceiling (no temperature readable: the curve cannot run) profile={1} ceiling="{2}"' -f $target, $script:profName, $script:ceilWhy }
            $verify = ($loop % [int]$cfg.verifyEveryLoops -eq 0)
            if ($script:fan.name -eq 'none') {
                $why += ' monitor-only'
                # auto: look again for a writable fan now and then (a driver or razer-cli may come up after logon)
                if ($backendPref -eq 'auto' -and $loop % 100 -eq 99) {
                    Select-FanBackend
                    if ($script:fan.name -ne 'none') { Write-Log ("fan backend: {0} ({1})" -f $script:fan.name, $script:fan.why) }
                }
            }
            $reassert = (Test-Reassert $verify $current $target)
            # the fan rpm read back (lhm and monitor-only: LibreHardwareMonitor fan sensors), "-" when none reads
            $fanTok = ''
            if ($script:fan.name -in @('none', 'lhm')) { $fr = Read-FanRpm; $fanTok = ' fan=' + $(if ($null -ne $fr) { "$fr" } else { '-' }) }
            if ($script:fan.name -eq 'none') {
                # monitor-only: nothing is written, so the line names the curve target, never "-> N rpm"
                if ($target -ne $current -or $Once -or $sig -ne $lastSig -or ($sim -and $noTemp)) {
                    Write-Log ("{0} target={1} monitor-only{2} | {3}" -f $head, $target, $fanTok, $why)
                }
                if ($target -ne $current) { $lastChangeAt = $now }
                $current = $target
            } elseif ($target -ne $current -or $reassert) {
                Set-FanRpm $target ([bool]($reassert -or $noTemp))
                Write-Log ("{0} -> {1} rpm{2}{3} | {4}" -f $head, $target, $fanTok, $(if ($reassert -and $target -eq $current) { ' (re-assert)' } else { '' }), $why)
                if ($target -ne $current) { $lastChangeAt = $now }
                $current = $target
            } elseif ($Once -or $sim -or $sig -ne $lastSig) {
                Write-Log ("{0} target={1} unchanged{2} | {3}" -f $head, $target, $fanTok, $why)
            }
            # v1.2.4: released from the ceiling, the ramp-down clock is the one the fan had without it (as the rpm is)
            if ($fromCeil) { $lastChangeAt = $(if ($target -ne $rCur) { $now } else { $rAt }) }
            $lastSig = $sig
            # v1.2.0: the thermal log row, fan-auto.json and, every 5 minutes when something was learned, fan-learn.json
            # v1.2.2: the cooling health check of the single-curve fan (per header it runs in Invoke-Headers)
            if (-not $script:perHeader) { Update-Health $cpu @{ cmd = $current; read = $(if ($fanTok -and $null -ne $fr) { [double]$fr } else { $null }); min = $minRpm; max = $maxRpm } }
            $pr = Get-PollFanRows $current $(if ($fanTok -and $null -ne $fr) { [int]$fr } else { $null }) $(if ($noTemp) { $null } else { $tmax })
            Write-ThermalRow $now $cpu $gpu $pr.txt
            Write-AutoStatus $now $pr.rows
            if ($script:learnDirty -and ($now - $script:learnSavedAt).TotalSeconds -ge 300) { Save-LearnFile }
            $failStreak = 0
        } catch {
            $failStreak++
            Write-Log "error: $($_.Exception.Message)"
            # v1.2.5: the fallback never slows the fan: at least the rpm it has and the one this poll wanted, maxRpm under the hard
            # ceiling (then at once, not after 3). Not when a safety write hung in this poll: that was this poll's try
            if (($failStreak -ge 3 -or $script:ceil) -and -not $DryRun -and $script:fan.name -ne 'none' -and -not $script:razerSafetyHung) {
                $safeRpm = [int](@($fallbackRpm, $current, $wantNow, $(if ($script:ceil) { $maxRpm } else { 0 })) | Measure-Object -Maximum).Maximum
                try { Set-FanRpm $safeRpm $true; $current = $safeRpm; $lastChangeAt = Get-Now; Write-Log "fallback $safeRpm rpm" } catch {}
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
    # per-header: every written header back to the board default (the mocked -SimHeaders controls too); a backend other
    # than lhm never wrote one, so this is a no-op there
    if (-not $Once -and ($script:simHdr -or (-not $DryRun -and $script:fan.name -ne 'lhm'))) { try { if ($script:simHdr) { Restore-HeadersOnExit 'sim, per header' } else { Restore-Headers } } catch { Write-Log "exit: header restore failed: $($_.Exception.Message)" } }
    # v1.2.0: what was learned since the last save
    if ($script:learnDirty) { try { Save-LearnFile } catch {} }
    if ($script:healthDirty) { try { Save-HealthFile } catch {} }
    if ($lhm) { try { $lhm.Close() } catch {} }
    if ($mutex) { try { $mutex.ReleaseMutex() } catch {} }
}
