# v1.2.2 cooling health tests: the real health check of fan-curve.ps1 (Get-HealthSamples, Step-Health, Update-Health, the
# fan-health.json reader and writer: every top-level function of the script loaded from its source, never copied) driven
# poll by poll against a deterministic model of the owner's PC (7800X3D, radiator "CPU Optional Fan", case "System Fan
# #1", pump "System Fan #4 / Pump") and laptop (Blade 17, one fan in rpm): no hardware, no admin, no LLM, a simulated
# clock, seeded random numbers (System.Random: the same run every time). The default thresholds and delays run (fan and
# pump drop 10%, CPU rise 5 C, baseline 24 h and 30 min of samples, warn after 4 h, clear after 1 h), at 120 s polls (the real poll is 3 s; every sample counts its own seconds, up to healthGapSec). Then one
# run of the whole script (-SimHeaders, a temp folder copy) shows the warning in fan-status.json and fan-curve.log.
# Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/health.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
# Pass criteria (each one a check below):
#   - 6 days of noise, X3D spikes, load changes, a load mix that moves after day 2, restarts every 6 h, sensor dropouts,
#     profile switches and hard-ceiling hits on a healthy PC: no warning, no log line;
#   - a gradual rpm loss of the radiator fan (0 to 20% over 2 days from day 3): fan-wear raised for that fan only, not
#     before its loss reached 10% plus 4 h, within 10 h of that; a clean fan (back to full rpm): cleared within 4 h;
#   - a gradual rise of the CPU's thermal resistance (+8 C at 70 W over 2 days): thermal raised (target cpu) not before
#     the rise reached 5 C plus 4 h, at most 8 h after it reached 8 C; cleared within 4 h after the cooler is fixed; a
#     sudden +8 C (a slipped mount): raised 4 to 6 h after, cleared within 3 h of the fix;
#   - a pump that drops 20% at day 3: pump raised 4 h to 6 h after; cleared within 4 h after it is back;
#   - a learner trim held at the profile's +20% limit: learn-pinned raised after 4 h (not at 3.9 h), cleared 1 h after it
#     is 2% or more under the limit; a pinned fan or a profile switch never raises it;
#   - the laptop: rpm read back = a fan-wear check (warns on a 15% loss); no rpm read back (razer-cli) = no fan-wear check,
#     one log line, the thermal check still runs;
#   - fan-health.json survives a restart (a raised warning stays raised, same since); a corrupt one starts clean, logged,
#     kept as .bad; health.enabled false = no items.
#   - v1.2.2 gate fixes (section 9): a learn-pinned warning raised (radiator trim +20 for 2 h, persistHours 1) clears 1 h
#     after learning goes off in fan-curve.json (24 h run), in the app or for a pinned profile, logged; a fan held in the
#     app keeps it while its stored trim is at the limit and clears it 1 h after it is +15%; a fan-wear warning on a header
#     set to board control and a pump warning on a removed header clear after 24 h without a sample (not at 23 h; a
#     restart keeps the count, a sample starts it again), logged 'cleared: no longer measured'; still measured with no
#     sample moves no clock: a fan stalled 25 h, no rpm 24.7 h on a fan and a pump header still there, a CPU with no
#     power reading 25 h keep theirs (then board control, removed, no CPU fan driven: cleared at 24 h; a fan in
#     monitor-only, dry-run or waiting is not written: its fan-wear and thermal clear at 24 h too); the thermal bin is profile,
#     20 W and the learner's trim in 20% steps (or the held speed), so the curve moving the fan keeps the bin and the
#     learner moving the trim builds its own bins without moving the old ones; baselines at room 26 C, then room 31 C with
#     the same cooler: no warning; a real +5 C cooler loss at room 26 C: warned 4 to 8 h after (thermalRiseC 4 in both);
#     no indoor estimate: the temp compared as it is, logged once.
param([string]$Only = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$Script = Join-Path $root 'fan-curve.ps1'
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-Run([string]$s) { return (-not $Only -or @($Only -split ',') -contains $s) }
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }

# ---- load the script's own functions and health constants (top level only; nothing of its main body runs) ----
$perr = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
if ($perr -and $perr.Count -gt 0) { Write-Output ('setup error: {0} does not parse: {1}' -f $Script, $perr[0].Message); exit 2 }
foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
foreach ($as in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.AssignmentStatementAst] -and $a.Left.Extent.Text -match '^\$script:health(SettleSec|SteadySec|ThermalSteadySec|EmaSec|ClearFrac|PinClearPct|GapSec|GoneHours|FanBinPct)$' }, $false)) { . ([scriptblock]::Create($as.Extent.Text)) }
$cfgLine = $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.AssignmentStatementAst] -and $a.Left.Extent.Text -eq '$script:healthCfg' }, $false) | Select-Object -First 1
. ([scriptblock]::Create($cfgLine.Extent.Text)); $defCfg = $script:healthCfg.Clone()
$invC = [System.Globalization.CultureInfo]::InvariantCulture
$sim = $true; $Config = 'health-sim'
$script:simNow = [datetime]'2026-12-14T08:00:00'
$script:logLines = New-Object System.Collections.Generic.List[string]
function Write-Log([string]$msg) { $script:logLines.Add(('{0} {1}' -f $script:simNow.ToString('MM-dd HH:mm'), $msg)) }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-health-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$script:healthPath = Join-Path $work 'fan-health.json'
# the indoor estimate (Get-IndoorEstimate) reads these script values; ambient off unless a case turns it on
# (v1.2.3: indoor = min(outdoor + roomRiseC, roomTempC); roomTempC 40 here caps no room the model uses, so the outdoor
# temp fetched is the room minus roomRiseC)
$ambOn = $false; $indoorSetC = 40.0; $roomRiseC = 4.0; $roomFixed = $false; $ambStaleSec = 7200; $script:amb = $null
function New-Prof([double]$up = 20) { return @{ cpuTargetC = 80; gpuTargetC = 78; boardTargetC = 55; learnUpPct = $up; learnDownPct = 20; learn = $true } }
function Reset-Health([hashtable]$cfg = $null) {
    $script:health = @{ base = @{}; cond = @{} }; $script:healthItems = @(); $script:healthDirty = $false; $script:healthSavedAt = [datetime]::MinValue
    $script:healthRt = @{ steady = @{}; pauseUntil = $null; prof = $null; lapSkip = $false; err = ''; on = $true }
    $script:healthCfg = $defCfg.Clone(); if ($cfg) { foreach ($k in $cfg.Keys) { $script:healthCfg[$k] = $cfg[$k] } }
    $script:logLines.Clear(); $script:simNow = [datetime]'2026-12-14T08:00:00'
    $script:profName = 'Balanced'; $script:prof = New-Prof; $script:ceil = $false; $script:learnCfg = $true; $script:ctl = @{ pin = $null; learning = $true; pins = @{}; pinRpm = $null }
    $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; resetAt = '' }
    if (Test-Path -LiteralPath $script:healthPath) { Remove-Item -LiteralPath $script:healthPath -Force }
}
function Get-LearnOffWhy { if (-not $script:learnCfg) { return 'off' }; return '' }
function New-Hdr([string]$name, [string]$role, [bool]$pump = $false) {
    return @{ name = $name; role = $role; pump = $pump; mode = $(if ($pump) { 'read-only' } else { 'software' }); rpm = $null; zeroRun = 0; lastPct = 0
        st = @{ pct = $null; why = '' }; eff = @{ source = @('cpu'); trim = 0.0 }; lr = @{ why = '' } }
}
function Restart-Health { Save-HealthFile; $script:health = @{ base = @{}; cond = @{} }; $script:healthItems = @(); $script:healthRt = @{ steady = @{}; pauseUntil = $null; prof = $null; lapSkip = $false; err = ''; on = $true }; Read-HealthFile }

# ---- the PC model (one poll = 120 s, temps and rpm steady within it) ----
# CPU temp = 33 C + W x (0.45 x thermal factor + 0.10 + 0.20 x (1 - radiator%/100)^2) + X3D spike (6% of polls, +5 to
# +10 C) + noise (+-0.4 C); radiator % = 35 + 2 x (temp - 50), case % = 30 + 1.5 x (temp - 50) (held 30..100); rpm =
# 250 + 13 x % (radiator), 300 + 14 x % (case), x the fan's wear factor, +-1% noise; pump 3190 rpm +-15 x pump factor.
# Load: segments of 2 to 20 min (1 to 10 polls) at a seeded watt in lo..hi (lo2..hi2 from day 2 on when set).
# $o = @{ days; seed; lo; hi; lo2; hi2; spikes; drops (bool: dropouts); restarts (bool: every 6 h); profSwitch (bool:
# Game for 30 min every 8 h); ceilHits (bool: a hard ceiling for 2 polls every 12 h); wear = { fan = sb(day) -> factor };
# therm = sb(day) -> factor; pump = sb(day) -> factor; trimAt = sb(day) -> radiator trim or $null; room = sb(day) -> the
# room temp in C (v1.2.2: ambient on, the outdoor temp fetched fresh each poll at the value that moves the indoor
# estimate to it, v1.2.3: room - roomRiseC; the CPU temp moves with it 1:1); noAmb (bool: ambient off, the room still moves the CPU temp);
# addC = sb(day) -> C added to the die (a cooler loss the same at every power); trimMoves (bool: the radiator trim is added
# to its curve percent); cfg = health keys over the defaults }
function Invoke-Pc($o) {
    Reset-Health $o.cfg
    $rng = New-Object System.Random([int]$o.seed)
    $script:perHeader = $true
    $rad = New-Hdr 'CPU Optional Fan' 'radiator'; $case = New-Hdr 'System Fan #1' 'case'; $pmp = New-Hdr 'System Fan #4 / Pump' 'pump' $true
    $script:hdrs = @($case, $pmp, $rad)
    $n = [int]([double]$o.days * 720); $W = 60.0; $segEnd = 0; $T = 60.0
    $ev = New-Object System.Collections.Generic.List[object]; $prev = @{}; $peak = @{}
    for ($i = 1; $i -le $n; $i++) {
        $script:simNow = ([datetime]'2026-12-14T08:00:00').AddSeconds($i * 120); $day = $i / 720.0
        if ($i -ge $segEnd) { $lo = $o.lo; $hi = $o.hi; if ($o.lo2 -and $day -ge 2) { $lo = $o.lo2; $hi = $o.hi2 }; $W = $lo + $rng.NextDouble() * ($hi - $lo); $segEnd = $i + 1 + $rng.Next(10) }
        $tf = $(if ($o.therm) { & $o.therm $day } else { 1.0 })
        $pr = [math]::Max(35.0, [math]::Min(100.0, [math]::Round(35 + 2 * ($T - 50) + $(if ($o.trimMoves) { [double](& $o.trimAt $day) } else { 0.0 }))))
        $pc = [math]::Max(30.0, [math]::Min(100.0, [math]::Round(30 + 1.5 * ($T - 50))))
        $x = 1.0 - $pr / 100.0
        $sp = 0.0; if ($o.spikes -and $rng.NextDouble() -lt 0.06) { $sp = 5 + 5 * $rng.NextDouble() }
        $nz = ($rng.NextDouble() - 0.5) * 0.8
        $rm = $(if ($o.room) { [double](& $o.room $day) } else { 26.0 })
        $script:ambOn = [bool]($o.room -and -not $o.noAmb); $script:amb = @{ tempC = $rm - $roomRiseC; at = $script:simNow }
        $Tdie = 33 + ($rm - 26.0) + $W * (0.45 * $tf + 0.10 + 0.20 * $x * $x) + $(if ($o.addC) { [double](& $o.addC $day) } else { 0.0 }); $T = [math]::Round($Tdie + $sp + $nz, 1)
        $wr = $(if ($o.wear) { & $o.wear $day } else { 1.0 }); $pf = $(if ($o.pump) { & $o.pump $day } else { 1.0 })
        $rad.st.pct = $pr; $case.st.pct = $pc; $rad.lastPct = $pr; $case.lastPct = $pc
        $rad.rpm = [math]::Round((250 + 13 * $pr) * $wr * (1 + ($rng.NextDouble() - 0.5) * 0.02))
        $case.rpm = [math]::Round((300 + 14 * $pc) * (1 + ($rng.NextDouble() - 0.5) * 0.02))
        $pmp.rpm = [math]::Round(3190 * $pf + ($rng.NextDouble() - 0.5) * 30)
        $tr = $(if ($o.trimAt) { & $o.trimAt $day } else { $null }); $rad.eff.trim = $(if ($null -ne $tr) { [double]$tr } else { -3.0 })
        $script:cpuWNow = $W; $cpu = $T
        # dropouts: 1 poll in 200 a fan reads no rpm, 1 in 300 the CPU no temp and no power
        if ($o.drops) { if ($rng.NextDouble() -lt 0.005) { $rad.rpm = $null }; if ($rng.NextDouble() -lt 0.0033) { $cpu = $null; $script:cpuWNow = $null } }
        $mi = $i % 360
        $script:ceil = ($o.ceilHits -and $mi -ge 100 -and $mi -lt 102)
        if ($o.profSwitch) { $pm = $i % 240; if ($pm -ge 100 -and $pm -lt 115) { $script:profName = 'Game'; $script:prof = New-Prof 15 } else { $script:profName = 'Balanced'; $script:prof = New-Prof 20 } }
        Update-Health $cpu
        if ($o.restarts -and $i % 180 -eq 0) { Restart-Health }
        foreach ($k in @($script:health.cond.get_Keys())) {
            $r = [bool]$script:health.cond[$k].raised
            if ([bool]$prev[$k] -ne $r) { $ev.Add(@{ id = $k; raised = $r; day = $day; since = $script:health.cond[$k].since }); $prev[$k] = $r }
            $e = $script:health.cond[$k].ema; if ($null -ne $e -and ($null -eq $peak[$k] -or $e -gt $peak[$k])) { $peak[$k] = [double]$e }
        }
    }
    return @{ ev = $ev; items = @($script:healthItems); log = @($script:logLines); peak = $peak }
}
function Get-Ev($r, [string]$id, [bool]$raised) { return @($r.ev | Where-Object { $_.id -eq $id -and $_.raised -eq $raised }) }
function Get-HealthLog($r) { return @($r.log | Where-Object { $_ -match 'health: warning' }) }

try {
    if (Test-Run '1') {
    # ---- 1 a healthy PC with everything that must not warn ----
    foreach ($seed in 1, 2) {
        $r = Invoke-Pc @{ days = 6; seed = $seed; lo = 40; hi = 90; lo2 = 60; hi2 = 90; spikes = $true; drops = $true; restarts = $true; profSwitch = $true; ceilHits = $true }
        $ready = @($script:health.base.get_Values() | Where-Object { $_.ready }).Count
        $pk = (@($r.peak.Keys | Sort-Object | ForEach-Object { '{0} {1}' -f $_, ([math]::Round($r.peak[$_], 1)).ToString($invC) }) -join ', ')
        Test-That ($r.ev.Count -eq 0 -and $r.items.Count -eq 0 -and (Get-HealthLog $r).Count -eq 0 -and $ready -ge 10) "healthy seed $seed : 6 days of noise, X3D spikes, load changes, restarts, dropouts, profile switches and ceiling hits raise nothing (events $($r.ev.Count), $ready ready bins; peak 30 min deviation: $pk; thresholds 10% / 5 C)"
        Write-Output ("healthy seed {0}: peak 30 min deviation after the baselines are ready: {1} (fan and pump %, cpu C; thresholds 10% and 5 C)" -f $seed, $pk)
    }
    Test-That (@($r.log | Where-Object { $_ -match 'health: fan-health\.json read' }).Count -ge 20) "healthy: each restart reads fan-health.json back ($(@($r.log | Where-Object { $_ -match 'health: fan-health\.json read' }).Count) reads)"

    }
    if (Test-Run '2') {
    # ---- 2 gradual rpm loss of the radiator fan, then a clean fan ----
    $r = Invoke-Pc @{ days = 7; seed = 3; lo = 40; hi = 90; spikes = $true; drops = $true; restarts = $true; wear = { param($d) if ($d -lt 3) { 1.0 } elseif ($d -lt 5) { 1.0 - 0.1 * ($d - 3) } elseif ($d -lt 6) { 0.8 } else { 1.0 } } }
    $up = @(Get-Ev $r 'fan-wear:CPU Optional Fan' $true); $dn = @(Get-Ev $r 'fan-wear:CPU Optional Fan' $false)
    $at10 = 4.0; $hUp = $(if ($up.Count) { ($up[0].day - $at10) * 24 } else { -1 })
    Test-That ($up.Count -eq 1 -and $hUp -ge 4 -and $hUp -le 10) "wear: radiator fan-wear raised once, $([math]::Round($hUp, 1)) h after its loss reached 10% (4 to 10 h)"
    Test-That ($dn.Count -eq 1 -and ($dn[0].day - 6) * 24 -le 4 -and $dn[0].day -gt 6) "wear: cleared $(if ($dn.Count) { [math]::Round(($dn[0].day - 6) * 24, 1) } else { 'never' }) h after the fan is clean (at most 4 h)"
    Test-That (@($r.ev | Where-Object { $_.id -ne 'fan-wear:CPU Optional Fan' }).Count -eq 0) "wear: nothing else raised ($(@($r.ev | Where-Object { $_.id -ne 'fan-wear:CPU Optional Fan' } | ForEach-Object { $_.id }) -join ', '))"
    Test-That (@($r.log | Where-Object { $_ -match 'health: warning fan-wear:CPU Optional Fan raised \(since 2026-12-\d\dT\d\d:\d\d:\d\d\): CPU Optional Fan spins \d+% slower than it used to at the same speed setting: check it for dust or a worn bearing\.' }).Count -eq 1 -and @($r.log | Where-Object { $_ -match 'health: warning fan-wear:CPU Optional Fan cleared' }).Count -eq 1) 'wear: one log line when raised, one when cleared'

    }
    if (Test-Run '3') {
    # ---- 3 gradual thermal resistance rise (+8 C at 70 W), then fixed ----
    $k8 = 8.0 / (70 * 0.45)
    $r = Invoke-Pc @{ days = 8; seed = 4; lo = 40; hi = 90; spikes = $true; drops = $true; therm = { param($d) if ($d -lt 3) { 1.0 } elseif ($d -lt 5) { 1.0 + $k8 * ($d - 3) / 2 } elseif ($d -lt 7) { 1.0 + $k8 } else { 1.0 } } }
    $up = @(Get-Ev $r 'thermal:cpu' $true); $dn = @(Get-Ev $r 'thermal:cpu' $false)
    $at5 = 3 + 2 * 5.0 / 8.0; $hUp = $(if ($up.Count) { ($up[0].day - $at5) * 24 } else { -1 })
    $hFull = $(if ($up.Count) { ($up[0].day - 5) * 24 } else { 99 })
    Test-That ($up.Count -eq 1 -and $hUp -ge 4 -and $hFull -le 8) "thermal: raised $([math]::Round($hUp, 1)) h after the rise reached 5 C at 70 W (at least 4 h) and $([math]::Round($hFull, 1)) h after it reached its full 8 C (at most 8 h)"
    Test-That ($dn.Count -eq 1 -and $dn[0].day -gt 7 -and ($dn[0].day - 7) * 24 -le 4) "thermal: cleared $(if ($dn.Count) { [math]::Round(($dn[0].day - 7) * 24, 1) } else { 'never' }) h after the cooler is fixed (at most 4 h)"
    Test-That (@($r.ev | Where-Object { $_.id -ne 'thermal:cpu' }).Count -eq 0) "thermal: nothing else raised ($(@($r.ev | Where-Object { $_.id -ne 'thermal:cpu' } | ForEach-Object { $_.id }) -join ', '))"
    # a sudden change (a cooler mount that slipped: +8 C at 70 W at once at day 3, fixed at day 4.5): raised 4 to 6 h after
    $r2 = Invoke-Pc @{ days = 5; seed = 9; lo = 40; hi = 90; spikes = $true; drops = $true; therm = { param($d) if ($d -ge 3 -and $d -lt 4.5) { 1.0 + $k8 } else { 1.0 } } }
    $up2 = @(Get-Ev $r2 'thermal:cpu' $true); $dn2 = @(Get-Ev $r2 'thermal:cpu' $false)
    $h2 = $(if ($up2.Count) { ($up2[0].day - 3) * 24 } else { -1 })
    Test-That ($up2.Count -eq 1 -and $h2 -ge 4 -and $h2 -le 6 -and $dn2.Count -eq 1 -and ($dn2[0].day - 4.5) * 24 -le 3 -and @($r2.ev | Where-Object { $_.id -ne 'thermal:cpu' }).Count -eq 0) "thermal step: +8 C at once raised $([math]::Round($h2, 1)) h after (4 to 6 h), cleared $(if ($dn2.Count) { [math]::Round(($dn2[0].day - 4.5) * 24, 1) } else { 'never' }) h after the fix (at most 3 h), nothing else"
    $it = $null; foreach ($e in $r.log) { if ($e -match 'health: warning thermal:cpu raised \(since [^)]+\): (.+)$') { $it = $Matches[1] } }
    Test-That ($it -match '^The CPU runs \d+\.\d C hotter than it used to at the same power, fan trim and room temp: check the cooler mount, the thermal paste and the radiator for dust\.$') "thermal: the message is one plain sentence (got $it)"

    }
    if (Test-Run '4') {
    # ---- 4 pump drop 20% at day 3, back at day 5 ----
    $r = Invoke-Pc @{ days = 6; seed = 5; lo = 40; hi = 90; spikes = $true; pump = { param($d) if ($d -ge 3 -and $d -lt 5) { 0.8 } else { 1.0 } } }
    $up = @(Get-Ev $r 'pump:System Fan #4 / Pump' $true); $dn = @(Get-Ev $r 'pump:System Fan #4 / Pump' $false)
    $hUp = $(if ($up.Count) { ($up[0].day - 3) * 24 } else { -1 })
    Test-That ($up.Count -eq 1 -and $hUp -ge 4 -and $hUp -le 6) "pump: raised $([math]::Round($hUp, 1)) h after a 20% drop (4 to 6 h)"
    Test-That ($dn.Count -eq 1 -and $dn[0].day -gt 5 -and ($dn[0].day - 5) * 24 -le 4) "pump: cleared $(if ($dn.Count) { [math]::Round(($dn[0].day - 5) * 24, 1) } else { 'never' }) h after it is back (at most 4 h)"
    $pi = @($script:healthItems)
    Test-That ($pi.Count -eq 0 -and @($r.ev | Where-Object { $_.id -ne 'pump:System Fan #4 / Pump' }).Count -eq 0) 'pump: nothing else raised, no item left after it clears'

    }
    if (Test-Run '5') {
    # ---- 5 learner pinned at the +20% limit ----
    $r = Invoke-Pc @{ days = 1; seed = 6; lo = 40; hi = 90; trimAt = { param($d) $h = $d * 24; if ($h -ge 2 -and $h -lt 8) { 20.0 } elseif ($h -ge 8 -and $h -lt 9.5) { 19.0 } else { 15.0 } } }
    $up = @(Get-Ev $r 'learn-pinned:CPU Optional Fan' $true); $dn = @(Get-Ev $r 'learn-pinned:CPU Optional Fan' $false)
    $hUp = $(if ($up.Count) { $up[0].day * 24 - 2 } else { -1 })
    Test-That ($up.Count -eq 1 -and $hUp -ge 4 -and $hUp -le 4.05) "pinned: raised $([math]::Round($hUp, 2)) h after the trim reached +20% (4 h)"
    $hDn = $(if ($dn.Count) { $dn[0].day * 24 - 9.5 } else { -1 })
    Test-That ($dn.Count -eq 1 -and $hDn -ge 0.99 -and $hDn -le 1.05) "pinned: +19% (1% under) does not clear it; cleared $([math]::Round($hDn, 2)) h after +15% (1 h)"
    Test-That (@($r.log | Where-Object { $_ -match 'learn-pinned:CPU Optional Fan raised .*: CPU Optional Fan has needed its full learned boost \(\+20%\) for 4 h or more' }).Count -eq 1) 'pinned: the raise names the fan and the limit'
    $r = Invoke-Pc @{ days = 0.165; seed = 6; lo = 40; hi = 90; trimAt = { param($d) 20.0 } }
    Test-That ((Get-Ev $r 'learn-pinned:CPU Optional Fan' $true).Count -eq 0) 'pinned: 3.9 h at the limit (with the start settle) is not enough'
    # profile switches every 8 h keep restarting the settle, Game's limit is 15: the Balanced +20 trim is under Game's limit
    $r = Invoke-Pc @{ days = 1; seed = 6; lo = 40; hi = 90; profSwitch = $true; trimAt = { param($d) 14.0 } }
    Test-That ($r.ev.Count -eq 0) "pinned: a trim under the limit across profile switches raises nothing ($($r.ev.Count) events)"
    # a fan pinned in the app: no learner sample (the trim does not move while pinned)
    Reset-Health; $script:perHeader = $true; $h = New-Hdr 'CPU Optional Fan' 'radiator'; $h.st.why = 'pinned'; $h.st.pct = 60; $h.rpm = 1030; $h.eff.trim = 20; $script:hdrs = @($h); $script:cpuWNow = 60
    $s = @(Get-HealthSamples 70 $null)
    Test-That (@($s | Where-Object { $_.kind -eq 'learn-pinned' }).Count -eq 0 -and @($s | Where-Object { $_.kind -eq 'fan-wear' }).Count -eq 1) 'pinned: a fan pinned in the app gives a fan-wear sample but no learn-pinned one'
    $h.st.why = 'stalled'; $h.zeroRun = 2; $h.rpm = 0
    Test-That (@(Get-HealthSamples 70 $null | Where-Object { $_.kind -eq 'fan-wear' }).Count -eq 0) 'stall: a stalled fan (already run at its max) gives no fan-wear sample'

    }
    if (Test-Run '6') {
    # ---- 6 the laptop ----
    function Invoke-Lap([double]$days, [int]$seed, $wear, [bool]$readable) {
        Reset-Health; $script:perHeader = $false; $script:lapLr = @{ why = '' }; $script:prof = New-Prof
        $rng = New-Object System.Random($seed); $n = [int]($days * 720); $W = 30.0; $segEnd = 0; $ev = New-Object System.Collections.Generic.List[object]; $prev = @{}
        for ($i = 1; $i -le $n; $i++) {
            $script:simNow = ([datetime]'2026-12-14T08:00:00').AddSeconds($i * 120); $day = $i / 720.0
            if ($i -ge $segEnd) { $W = 15 + $rng.NextDouble() * 40; $segEnd = $i + 1 + $rng.Next(10) }
            $cmd = [math]::Round((2600 + ($W - 15) * 60) / 100) * 100
            $T = [math]::Round(35 + $W * (0.30 + 0.45 * [math]::Pow(1 - ($cmd - 2600) / 2400, 2)) + ($rng.NextDouble() - 0.5) * 0.8, 1)
            $wr = $(if ($wear) { & $wear $day } else { 1.0 })
            $rd = $(if ($readable) { [math]::Round($cmd * $wr * (1 + ($rng.NextDouble() - 0.5) * 0.02)) } else { $null })
            $script:cpuWNow = $W
            Update-Health $T @{ cmd = $cmd; read = $rd; min = 2600; max = 5000 }
            foreach ($k in @($script:health.cond.get_Keys())) { $rr = [bool]$script:health.cond[$k].raised; if ([bool]$prev[$k] -ne $rr) { $ev.Add(@{ id = $k; raised = $rr; day = $day }); $prev[$k] = $rr } }
        }
        return @{ ev = $ev; log = @($script:logLines) }
    }
    $r = Invoke-Lap 5 7 { param($d) if ($d -lt 3) { 1.0 } else { 0.85 } } $true
    $up = @(Get-Ev $r 'fan-wear:fan' $true)
    Test-That ($up.Count -eq 1 -and ($up[0].day - 3) * 24 -ge 4 -and ($up[0].day - 3) * 24 -le 8 -and @($r.ev | Where-Object { $_.id -ne 'fan-wear:fan' }).Count -eq 0) "lap: rpm read back 15% under the commanded rpm from day 3: fan-wear:fan raised $(if ($up.Count) { [math]::Round(($up[0].day - 3) * 24, 1) } else { 'never' }) h after (4 to 8 h), nothing else"
    Test-That (@($r.log | Where-Object { $_ -match 'The laptop fan reaches \d+% fewer rpm than it used to at the same setting' }).Count -eq 1) 'lap: the message names the laptop fan'
    $r = Invoke-Lap 3 8 $null $false
    Test-That ($r.ev.Count -eq 0 -and @($r.log | Where-Object { $_ -match 'health: the laptop fan reports no rpm back: no fan-wear check' }).Count -eq 1 -and -not $script:health.cond.ContainsKey('fan-wear:fan') -and $script:health.cond.ContainsKey('thermal:cpu') -and @($script:health.base.get_Values() | Where-Object { $_.ready }).Count -ge 1) 'lap: no rpm read back (razer-cli): no fan-wear check, logged once; the thermal check runs and builds ready bins'

    }
    if (Test-Run '7') {
    # ---- 7 fan-health.json: restart keeps a raised warning, corrupt starts clean, health off ----
    Reset-Health
    $script:health.cond['pump:P'] = @{ kind = 'pump'; target = 'P'; ema = 15.0; badSec = 20000; goodSec = 0; raised = $true; since = '2026-12-14T03:00:00'; startAt = '2026-12-14T03:00:00'; lastAt = $null; val = 15.0 }
    $script:health.base['pump|P|board70'] = @{ n = 700; sec = 2100; su = 0; sy = 2233000; suu = 0; suy = 0; first = '2026-12-12T08:00:00'; ready = $true; mu = 0; my = 3190; b = 0; at = $null }
    Restart-Health
    $it = @($script:healthItems)
    Test-That ($it.Count -eq 1 -and $it[0].id -eq 'pump:P' -and $it[0].kind -eq 'pump' -and $it[0].target -eq 'P' -and $it[0].since -eq '2026-12-14T03:00:00' -and $it[0].level -eq 'warn' -and $it[0].message -eq 'The pump (P) runs 15% slower than it used to: check the pump, its cable and the coolant.' -and [double]$script:health.base['pump|P|board70'].my -eq 3190) "restart: a raised warning and its baseline survive a restart (items $(($it | ConvertTo-Json -Compress -Depth 3)))"
    Test-That ((@($it[0].Keys) -join ',') -eq 'id,kind,target,message,since,level') "contract: an item has exactly id, kind, target, message, since, level (got $(@($it[0].Keys) -join ','))"
    [System.IO.File]::WriteAllText($script:healthPath, '{ "base": { "x": ')
    $script:logLines.Clear(); Read-HealthFile
    Test-That (@($script:logLines | Where-Object { $_ -match 'health: fan-health\.json unreadable .*the baselines start fresh' }).Count -eq 1 -and (Test-Path -LiteralPath ($script:healthPath + '.bad')) -and $script:health.base.get_Count() -eq 0 -and @($script:healthItems).Count -eq 0) 'corrupt: an unreadable fan-health.json starts clean, logged, kept as .bad'
    Reset-Health
    $script:health.cond['pump:P'] = @{ kind = 'pump'; target = 'P'; ema = 15.0; badSec = 20000; goodSec = 0; raised = $true; since = '2026-12-14T03:00:00'; startAt = ''; lastAt = $null; val = 15.0 }
    Update-HealthItems; $on = @($script:healthItems).Count
    $script:healthCfg.enabled = $false; Step-Health $script:simNow @() ''
    Test-That ($on -eq 1 -and @($script:healthItems).Count -eq 0) "off: health.enabled false empties the items (on $on, off $(@($script:healthItems).Count))"
    # config keys: defaults and ranges
    $script:procPatBad = New-Object System.Collections.Generic.List[string]
    Read-ProfileConfig ([pscustomobject]@{}) -Quiet
    $d = $script:healthCfg
    Test-That ($d.enabled -and $d.persistHours -eq 4 -and $d.clearHours -eq 1 -and $d.baselineHours -eq 24 -and $d.baselineMinutes -eq 30 -and $d.fanDropPct -eq 10 -and $d.pumpDropPct -eq 10 -and $d.thermalRiseC -eq 5 -and $d.baselineDays -eq 30) 'config: the defaults (on, 4 h, 1 h, 24 h, 30 min, 10%, 10%, 5 C, 30 days)'
    Read-ProfileConfig ([pscustomobject]@{ health = [pscustomobject]@{ enabled = $false; persistHours = 0; fanDropPct = 200; thermalRiseC = 'x' } }) -Quiet
    $d = $script:healthCfg
    Test-That (-not $d.enabled -and $d.persistHours -eq 0.01 -and $d.fanDropPct -eq 80 -and $d.thermalRiseC -eq 5) 'config: enabled false read, numbers held inside their ranges, a non-number = the default'

    }
    if (Test-Run '8') {
    # ---- 8 the whole script: fan-status.json and fan-curve.log (-SimHeaders, 15 s polls, short delays in the config) ----
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $env:FANCURVE_TEST_BATTERY = '0'
    function Invoke-Case([string]$name, $healthCfg, [object[]]$radRpm, [int]$polls) {
        $d = Join-Path $work $name; New-Item -ItemType Directory -Path $d | Out-Null
        $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
        if ($healthCfg) { $c | Add-Member -NotePropertyName health -NotePropertyValue $healthCfg -Force }
        [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), ($c | ConvertTo-Json -Depth 10), $utf8)
        $f = [ordered]@{ headers = @(@{ name = 'System Fan #1'; rpm = @(1310) }, @{ name = 'System Fan #4 / Pump'; rpm = @(3190) }, @{ name = 'CPU Optional Fan'; rpm = @($radRpm) })
            temps = @(1..$polls | ForEach-Object { [ordered]@{ cpu = 70; gpu = 50; board = 40 } }); cpuPowerW = 60; control = @(@{ poll = 0; json = @{ learning = $false } }) }
        $fx = Join-Path $d 'fixture.json'; [System.IO.File]::WriteAllText($fx, ($f | ConvertTo-Json -Depth 10), $utf8)
        $so = Join-Path $d 'out.txt'
        $q = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"{0}"' -f $Script), '-Config', ('"{0}"' -f (Join-Path $d 'fan-curve.json')), '-SimHeaders', ('"{0}"' -f $fx), '-SimStepSec', '15')
        $p = Start-Process -FilePath 'powershell.exe' -ArgumentList $q -RedirectStandardOutput $so -WindowStyle Hidden -PassThru
        if (-not $p.WaitForExit(300000)) { try { $p.Kill() } catch {}; $script:fails.Add("$name : run timed out") }
        $st = $null; try { $st = Get-Content -LiteralPath (Join-Path $d 'fan-status.json') -Raw | ConvertFrom-Json } catch {}
        $au = $null; try { $au = Get-Content -LiteralPath (Join-Path $d 'fan-auto.json') -Raw | ConvertFrom-Json } catch {}
        return @{ log = $(try { [System.IO.File]::ReadAllText($so) } catch { '' }); status = $st; auto = $au; dir = $d; raw = $(try { [System.IO.File]::ReadAllText((Join-Path $d 'fan-status.json')) } catch { '' }) }
    }
    $hc = @{ baselineHours = 0; baselineMinutes = 1; persistHours = 0.05; clearHours = 0.05 }
    $r = Invoke-Case 'e2e-wear' $hc (@(@(1400) * 30) + @(@(1050) * 150)) 180
    $it = @($r.status.health)
    Test-That ($it.Count -eq 1 -and $it[0].id -eq 'fan-wear:CPU Optional Fan' -and $it[0].kind -eq 'fan-wear' -and $it[0].target -eq 'CPU Optional Fan' -and $it[0].level -eq 'warn' -and $it[0].since -match '^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d$' -and $it[0].message -match '^CPU Optional Fan spins \d+% slower') "e2e: a 25% rpm loss puts fan-wear:CPU Optional Fan in fan-status.json health (got $($r.raw.Length) bytes, items $(($it | ConvertTo-Json -Compress)))"
    Test-That (@($r.auto.health).Count -eq 1 -and $r.log -match 'health: warning fan-wear:CPU Optional Fan raised' -and (Test-Path -LiteralPath (Join-Path $r.dir 'fan-health.json'))) 'e2e: fan-auto.json carries it too, fan-curve.log says it once, fan-health.json is written'
    $r = Invoke-Case 'e2e-ok' $hc (@(1400) * 40) 40
    Test-That ($r.raw -match '"health":\s*\[\s*\]' -and @($r.status.health).Count -eq 0 -and $r.log -notmatch 'health: warning') "e2e: a healthy run writes `"health`": [] (empty array, never null)"
    # the app (when built): the dashboard banner and the clock line from the e2e-ok run's config and a status rewritten per
    # case (fresh "at"), rendered offscreen (--render never shows a window): none / one / two warnings, clocks null; light
    # and dark, 100% and 150%, 900 and 480 px; nothing cut
    $exe = Get-ChildItem -LiteralPath (Join-Path $root 'app\bin') -Recurse -Filter 'FanCurveApp.exe' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $exe) { $fails.Add('app: FanCurveApp.exe not built (dotnet build app -c Release)') } else {
        $w1 = [ordered]@{ id = 'fan-wear:CPU Optional Fan'; kind = 'fan-wear'; target = 'CPU Optional Fan'; message = 'CPU Optional Fan spins 12% slower than it used to at the same speed setting: check it for dust or a worn bearing.'; since = '2026-12-14T08:04:00'; level = 'warn' }
        $w2 = [ordered]@{ id = 'thermal:cpu'; kind = 'thermal'; target = 'cpu'; message = 'The CPU runs 6.2 C hotter than it used to at the same power, fan trim and room temp: check the cooler mount, the thermal paste and the radiator for dust.'; since = '2026-12-14T03:00:00'; level = 'warn' }
        $cases = @(@('none', @(), 4850, 5050, '4850 MHz avg, 5050 max'), @('one', @($w1), 4850, $null, '4850 MHz avg'), @('two', @($w1, $w2), 4790, 5025, '4790 MHz avg, 5025 max'), @('noclock', @(), $null, $null, ''))
        $stp = Join-Path $r.dir 'fan-status.json'; $base = Get-Content -LiteralPath $stp -Raw | ConvertFrom-Json
        foreach ($c in $cases) { foreach ($v in @(@('light', '100', '900'), @('dark', '150', '480'), @('dark', '100', '900'), @('light', '150', '480'))) {
            $base.at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss')
            $base | Add-Member -NotePropertyName cpuMHz -NotePropertyValue $c[2] -Force
            $base | Add-Member -NotePropertyName cpuMaxMHz -NotePropertyValue $c[3] -Force
            $base | Add-Member -NotePropertyName health -NotePropertyValue @($c[1]) -Force
            $js = $base | ConvertTo-Json -Depth 10
            if (@($c[1]).Count -eq 0) { $js = $js -replace '"health":\s*(null|\{\s*\})', '"health": []' }
            [System.IO.File]::WriteAllText($stp, $js, $utf8)
            $png = Join-Path $work ('app-{0}-{1}-{2}-{3}.png' -f $c[0], $v[0], $v[1], $v[2])
            $ap = Start-Process -FilePath $exe.FullName -ArgumentList @('--render', ('"{0}"' -f $png), '--config', ('"{0}"' -f (Join-Path $r.dir 'fan-curve.json')), '--theme', $v[0], '--scale', $v[1], '--width', $v[2], '--stats', '76.3,37.9,71,1389') -Wait -PassThru -WindowStyle Hidden
            $tag = "app $($c[0]) $($v -join ' ')"
            $clipRaw = try { [System.IO.File]::ReadAllText($png + '.clip.json').Trim() } catch { 'missing' }
            Test-That ($ap.ExitCode -eq 0 -and $clipRaw -eq '[]') "${tag}: renders with nothing cut (exit $($ap.ExitCode); $clipRaw)"
            $fr = try { Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json } catch { $null }
            $n = @($c[1]).Count
            $ids = @($fr.health | ForEach-Object { $_.id }) -join '|'
            Test-That ($null -ne $fr -and [bool]$fr.healthShown -eq ($n -gt 0) -and @($fr.health).Count -eq $n -and $ids -eq (@($c[1] | ForEach-Object { $_.id }) -join '|')) "${tag}: banner shown only with warnings, one row per item (shown $($fr.healthShown), ids $ids)"
            if ($n -gt 0) { Test-That ($fr.healthTitle -eq $(if ($n -eq 1) { 'Cooling check: 1 warning' } else { "Cooling check: $n warnings" }) -and @($fr.health)[0].since -eq 'Since 14 Dec 08:04') "${tag}: banner title and since line (got '$($fr.healthTitle)', '$(@($fr.health)[0].since)')" }
            Test-That ($fr.clock -eq $c[4]) "${tag}: clock line '$($c[4])' (got '$($fr.clock)')"
            $at = try { [System.IO.File]::ReadAllText($png + '.alltext.txt') } catch { '' }
            Test-That ($at -notmatch ('[' + [char]0x2013 + [char]0x2014 + ']')) "${tag}: no en or em dash in the window text"
        } }
        Test-That (-not (Test-Path -LiteralPath (Join-Path $r.dir 'fan-health-toasted.json'))) 'app: a headless render raises no toast (no fan-health-toasted.json)'
    }
    }
    if (Test-Run '9') {
    # ---- 9 v1.2.2 gate fixes: learn-pinned with learning off, no longer measured, the room temp, the thermal fan bin ----
    # the script's own Get-LearnOffWhy (the stub above knows fan-curve.json only): fan-curve.json, the app, the profile
    $lw = $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq 'Get-LearnOffWhy' }, $false) | Select-Object -First 1
    . ([scriptblock]::Create($lw.Extent.Text))
    function Invoke-Polls([int]$n, [scriptblock]$each = $null) {
        for ($i = 0; $i -lt $n; $i++) { $script:simNow = $script:simNow.AddSeconds(120); if ($each) { & $each }; Update-Health 70 }
    }
    function New-PinCase([hashtable]$cfg) {
        Reset-Health $cfg; $script:perHeader = $true
        $h = New-Hdr 'CPU Optional Fan' 'radiator'; $h.st.pct = 60; $h.rpm = 1030; $h.eff.trim = 20.0; $script:hdrs = @($h); $script:cpuWNow = 60
        $script:learn.trims['Balanced'] = @{ 'CPU Optional Fan' = 20.0 }
        Invoke-Polls 60
        return $h
    }
    $pid1 = 'learn-pinned:CPU Optional Fan'
    # the gate probe: radiator trim +20 for 2 h (persistHours 1: raised), then learning off in fan-curve.json for 24 h
    $h = New-PinCase @{ persistHours = 1 }
    $was = [bool]$script:health.cond[$pid1].raised
    $script:learnCfg = $false; $t0 = $script:simNow; $clrAt = $null
    Invoke-Polls 720 { if ($null -eq $clrAt -and $script:health.cond[$pid1] -and -not $script:health.cond[$pid1].raised) { $script:clrAt = $script:simNow } }
    $clrAt = $script:clrAt
    $lines = @($script:logLines | Where-Object { $_ -match 'health: warning learn-pinned:CPU Optional Fan cleared: learning is off in fan-curve\.json' })
    Test-That ($was -and -not $script:health.cond[$pid1].raised -and @($script:healthItems).Count -eq 0 -and $lines.Count -eq 1) "pinned off: trim +20 for 2 h raised ($was), then learning off in fan-curve.json for 24 h: cleared, no item left, one log line ($($lines.Count))"
    Test-That ($null -ne $clrAt -and ($clrAt - $t0).TotalHours -le 1.1) "pinned off: cleared $(if ($clrAt) { [math]::Round(($clrAt - $t0).TotalHours, 2) } else { 'never' }) h after learning went off (clearHours 1)"
    # learning off in the app (fan-control.json)
    $h = New-PinCase @{ persistHours = 1 }; $was = [bool]$script:health.cond[$pid1].raised
    $script:ctl.learning = $false; Invoke-Polls 45
    Test-That ($was -and -not $script:health.cond[$pid1].raised -and @($script:logLines | Where-Object { $_ -match 'cleared: learning is off in the app' }).Count -eq 1) 'pinned off: learning off in the app clears it after 1 h (logged)'
    # a pinned profile with learning off ("learn": false), the fan held there by --pin
    $h = New-PinCase @{ persistHours = 1 }; $was = [bool]$script:health.cond[$pid1].raised
    $script:ctl.pin = 'Quiet'; $script:profName = 'Quiet'; $script:prof = New-Prof; $script:prof.learn = $false; Invoke-Polls 45
    Test-That ($was -and -not $script:health.cond[$pid1].raised -and @($script:logLines | Where-Object { $_ -match 'cleared: learning is off for profile Quiet' }).Count -eq 1) 'pinned off: a pinned profile with learning off clears it after 1 h (logged)'
    # the fan held in the app (no learn-pinned sample): kept while its trim stays at the limit, cleared 1 h after it is not
    $h = New-PinCase @{ persistHours = 1 }; $was = [bool]$script:health.cond[$pid1].raised
    $h.st.why = 'pinned'; Invoke-Polls 180
    $kept = [bool]$script:health.cond[$pid1].raised
    $script:learn.trims['Balanced']['CPU Optional Fan'] = 15.0; $h.eff.trim = 15.0; Invoke-Polls 45
    Test-That ($was -and $kept -and -not $script:health.cond[$pid1].raised -and @($script:logLines | Where-Object { $_ -match 'cleared: the trim is \+15%, under the profile limit \+20%' }).Count -eq 1) "pinned off: a fan held in the app keeps it while its trim is at the limit (6 h: kept $kept), clears 1 h after the trim is +15% (logged)"
    # not raised yet: learning off restarts its clock (no raise later from the hours before)
    $h = New-PinCase @{ persistHours = 3 }; $script:learnCfg = $false; Invoke-Polls 30; $script:learnCfg = $true; Invoke-Polls 60
    Test-That (-not $script:health.cond[$pid1].raised) 'pinned off: 2 h at the limit, 1 h learning off, 2 h on again at the limit (persistHours 3): its clock started again, not raised yet'

    # no longer measured: a raised fan-wear (System Fan #1 set to board control) and pump (header removed) clear after 24 h
    # without a sample, one log line each; a header still sampled keeps its warning
    Reset-Health; $script:perHeader = $true
    $rad = New-Hdr 'CPU Optional Fan' 'radiator'; $rad.st.pct = 60; $rad.rpm = 1030
    $case = New-Hdr 'System Fan #1' 'case'; $case.st.pct = 50; $case.rpm = 1000; $pm = New-Hdr 'System Fan #4 / Pump' 'pump' $true; $pm.rpm = 3190
    $script:hdrs = @($rad, $case, $pm); $script:cpuWNow = 60
    foreach ($id in @('fan-wear:System Fan #1', 'pump:System Fan #4 / Pump', 'fan-wear:CPU Optional Fan')) { $k, $tg = $id -split ':', 2
        $script:health.cond[$id] = @{ kind = $k; target = $tg; ema = 15.0; badSec = 20000; goodSec = 0; goneSec = 0; offAt = $null; raised = $true; since = '2026-12-13T03:00:00'; startAt = ''; goodAt = ''; lastAt = $null; val = 15.0 } }
    Update-HealthItems; Invoke-Polls 30
    $case.mode = 'board'; $script:hdrs = @($rad, $case)
    Invoke-Polls 690
    $at23 = @(@('fan-wear:System Fan #1', 'pump:System Fan #4 / Pump') | Where-Object { $script:health.cond[$_].raised }).Count
    Restart-Health
    Invoke-Polls 40
    $gone = @($script:logLines | Where-Object { $_ -match 'health: warning (fan-wear:System Fan #1|pump:System Fan #4 / Pump) cleared: no longer measured' })
    Test-That ($at23 -eq 2 -and -not $script:health.cond['fan-wear:System Fan #1'].raised -and -not $script:health.cond['pump:System Fan #4 / Pump'].raised -and $gone.Count -eq 2) "gone: fan-wear on a header set to board control and pump on a removed header: both still raised at 23 h ($at23 of 2), cleared after 24 h without a sample (a restart in between keeps the count), one 'cleared: no longer measured' line each ($($gone.Count))"
    Test-That ([bool]$script:health.cond['fan-wear:CPU Optional Fan'].raised -and @($script:healthItems | ForEach-Object { $_.id }) -join '|' -eq 'fan-wear:CPU Optional Fan') "gone: the radiator, still sampled, keeps its warning (items $(@($script:healthItems | ForEach-Object { $_.id }) -join '|'))"
    # a sample in the 24 h starts the count again
    Reset-Health; $script:perHeader = $true; $case.mode = 'software'; $script:hdrs = @($case); $script:cpuWNow = 60
    $script:health.cond['fan-wear:System Fan #1'] = @{ kind = 'fan-wear'; target = 'System Fan #1'; ema = 15.0; badSec = 20000; goodSec = 0; goneSec = 0; offAt = $null; raised = $true; since = '2026-12-13T03:00:00'; startAt = ''; goodAt = ''; lastAt = $null; val = 15.0 }
    Invoke-Polls 30; $case.mode = 'board'; Invoke-Polls 600; $case.mode = 'software'; Invoke-Polls 2; $case.mode = 'board'; Invoke-Polls 600
    Test-That ([bool]$script:health.cond['fan-wear:System Fan #1'].raised) 'gone: 20 h off, one sample, 20 h off again: still raised (a sample starts the 24 h again)'
    # still measured, no sample: a stall, no rpm on a header still there and driven, a CPU with no power reading move no
    # clock (the warning stays); the same checks no longer measured (board control, removed, no CPU fan driven) clear at 24 h
    function New-RaisedCond([string]$id) { $k, $tg = $id -split ':', 2
        $script:health.cond[$id] = @{ kind = $k; target = $tg; ema = 15.0; badSec = 20000; goodSec = 0; goneSec = 0; offAt = $null; raised = $true; since = '2026-12-13T03:00:00'; startAt = ''; goodAt = ''; lastAt = $null; val = 15.0 } }
    function Get-GoneLines([string]$rx) { return @($script:logLines | Where-Object { $_ -match ('health: warning (' + $rx + ') cleared') }).Count }
    Reset-Health; $script:perHeader = $true; $case = New-Hdr 'System Fan #1' 'case'; $case.st.pct = 50; $case.rpm = 1000; $script:hdrs = @($case); $script:cpuWNow = 60
    New-RaisedCond 'fan-wear:System Fan #1'; Update-HealthItems; Invoke-Polls 30
    $case.rpm = 0; $case.zeroRun = 2; $case.st.why = 'stalled'; $case.st.pct = 100; Invoke-Polls 750
    $c1 = $script:health.cond['fan-wear:System Fan #1']
    Test-That ([bool]$c1.raised -and [double]$c1.goneSec -eq 0 -and (Get-GoneLines 'fan-wear:System Fan #1') -eq 0 -and @($script:healthItems | ForEach-Object { $_.id }) -join '|' -eq 'fan-wear:System Fan #1') "still measured: a raised fan-wear, then the fan stalled at 0 rpm for 25 h: still raised, no clock (goneSec $($c1.goneSec)), not cleared, its item kept"
    Reset-Health; $script:perHeader = $true; $case = New-Hdr 'System Fan #1' 'case'; $case.st.pct = 50; $case.rpm = 1000; $pm = New-Hdr 'System Fan #4 / Pump' 'pump' $true; $pm.rpm = 3190; $script:hdrs = @($case, $pm); $script:cpuWNow = 60
    New-RaisedCond 'fan-wear:System Fan #1'; New-RaisedCond 'pump:System Fan #4 / Pump'; Update-HealthItems; Invoke-Polls 30
    $case.rpm = $null; $pm.rpm = $null; Invoke-Polls 741
    $nullUp = @(@('fan-wear:System Fan #1', 'pump:System Fan #4 / Pump') | Where-Object { $script:health.cond[$_].raised -and [double]$script:health.cond[$_].goneSec -eq 0 }).Count
    Test-That ($nullUp -eq 2 -and (Get-GoneLines 'fan-wear:System Fan #1|pump:System Fan #4 / Pump') -eq 0 -and @($script:healthItems).Count -eq 2) "still measured: a raised fan-wear and pump, then no rpm reading for 24.7 h on both headers still there (the fan driven): both still raised, no clock ($nullUp of 2), none cleared"
    # the same two then no longer measured: the fan set to board control, the pump header removed: cleared at 24 h, not at 23 h
    $case.rpm = 1000; $pm.rpm = 3190; Invoke-Polls 2; $case.mode = 'off'; $script:hdrs = @($case); Invoke-Polls 690
    $at23b = @(@('fan-wear:System Fan #1', 'pump:System Fan #4 / Pump') | Where-Object { $script:health.cond[$_].raised }).Count
    Invoke-Polls 32
    Test-That ($at23b -eq 2 -and @(@('fan-wear:System Fan #1', 'pump:System Fan #4 / Pump') | Where-Object { $script:health.cond[$_].raised }).Count -eq 0 -and (Get-GoneLines 'fan-wear:System Fan #1|pump:System Fan #4 / Pump') -eq 2) "gone after a null-rpm spell: the fan set off (board control), the pump removed: raised at 23 h ($at23b of 2), cleared at 24 h, one line each"
    # thermal: a CPU with no power reading 25 h keeps it; its only CPU fan set to board control clears it after 24 h
    Reset-Health; $script:perHeader = $true; $rad = New-Hdr 'CPU Optional Fan' 'radiator'; $rad.st.pct = 60; $rad.rpm = 1030; $script:hdrs = @($rad); $script:cpuWNow = 60
    New-RaisedCond 'thermal:cpu'; Update-HealthItems; Invoke-Polls 30
    $script:cpuWNow = $null; Invoke-Polls 750
    $thKept = [bool]$script:health.cond['thermal:cpu'].raised -and [double]$script:health.cond['thermal:cpu'].goneSec -eq 0 -and (Get-GoneLines 'thermal:cpu') -eq 0
    $script:cpuWNow = 60; $rad.mode = 'off'; Invoke-Polls 690; $th23 = [bool]$script:health.cond['thermal:cpu'].raised; Invoke-Polls 32
    Test-That ($thKept -and $th23 -and -not $script:health.cond['thermal:cpu'].raised -and (Get-GoneLines 'thermal:cpu') -eq 1) "still measured: a raised thermal with no CPU power reading for 25 h stays raised ($thKept); its only CPU fan set to board control: raised at 23 h ($th23), cleared at 24 h"
    # not written by the task (monitor-only, dry-run, waiting for the pump guard count): the board drives it and nothing is
    # sampled, so a raised fan-wear and thermal on its CPU fan are no longer measured: raised at 23 h, cleared at 24 h
    foreach ($md in @('monitor', 'dry-run', 'default')) {
        Reset-Health; $script:perHeader = $true; $rad = New-Hdr 'CPU Optional Fan' 'radiator'; $rad.st.pct = 60; $rad.rpm = 1030; $script:hdrs = @($rad); $script:cpuWNow = 60
        New-RaisedCond 'fan-wear:CPU Optional Fan'; New-RaisedCond 'thermal:cpu'; Update-HealthItems; Invoke-Polls 30
        $rad.mode = $md; Invoke-Polls 690
        $mdIds = @('fan-wear:CPU Optional Fan', 'thermal:cpu'); $md23 = @($mdIds | Where-Object { $script:health.cond[$_].raised }).Count; Invoke-Polls 32
        Test-That ($md23 -eq 2 -and @($mdIds | Where-Object { $script:health.cond[$_].raised }).Count -eq 0 -and (Get-GoneLines 'fan-wear:CPU Optional Fan|thermal:cpu') -eq 2) "not written ($md): a raised fan-wear and thermal on its CPU fan: raised at 23 h ($md23 of 2), cleared at 24 h, one line each"
    }

    # the thermal fan bin: the learner's trim in 20% steps (or the held speed), never the fan speed the curve sets
    $fbOk = ((Get-HealthFanBin 37 $false -11) -eq 't-20' -and (Get-HealthFanBin 80 $false 0) -eq 't0' -and (Get-HealthFanBin 80 $false 19.5) -eq 't0' -and (Get-HealthFanBin 80 $false 20) -eq 't20' -and (Get-HealthFanBin 50 $false $null) -eq 't0' -and (Get-HealthFanBin 65 $true 20) -eq 'p60' -and (Get-HealthFanBin 100 $true 0) -eq 'p100')
    Test-That $fbOk 'fan bin: trim -11 = t-20, 0 and 19.5 = t0, 20 = t20, none = t0; held at 65% = p60, 100% = p100'
    Reset-Health; $script:perHeader = $true; $h = New-Hdr 'CPU Optional Fan' 'radiator'; $h.st.pct = 55; $h.rpm = 960; $h.eff.trim = -11.0; $script:hdrs = @($h); $script:cpuWNow = 70
    $k1 = @(Get-HealthSamples 72 $null | Where-Object { $_.kind -eq 'thermal' })[0].key; $h.st.pct = 85; $k2 = @(Get-HealthSamples 80 $null | Where-Object { $_.kind -eq 'thermal' })[0].key
    $h.st.why = 'pinned'; $h.st.pct = 40; $k3 = @(Get-HealthSamples 80 $null | Where-Object { $_.kind -eq 'thermal' })[0].key
    Test-That ($k1 -eq 'Balanced|60|t-20' -and $k2 -eq $k1 -and $k3 -eq 'Balanced|60|p40') "fan bin: the thermal key is profile|W bin|fan bin; the curve moving the fan 55 -> 85% keeps the bin, a hold at 40% has its own (got $k1, $k2, $k3)"
    # the learner moves the radiator from -3% to +17% on day 3 (the fan faster at the same power): no warning, and the
    # t-20 bins get no sample after it (their baselines are not moved; the t0 bins are built on their own)
    $r = Invoke-Pc @{ days = 5; seed = 11; lo = 40; hi = 90; spikes = $true; trimMoves = $true; trimAt = { param($d) if ($d -lt 3) { -3.0 } else { 17.0 } } }
    $tEnd = ([datetime]'2026-12-14T08:00:00').AddDays(3).AddMinutes(4)
    $th = @($script:health.base.get_Keys() | Where-Object { $_ -like 'thermal|*' })
    $late = @($th | Where-Object { $_ -like '*|t-20' -and $script:health.base[$_].at -gt $tEnd })
    Test-That ($r.ev.Count -eq 0 -and @($th | Where-Object { $_ -like '*|t-20' }).Count -ge 2 -and @($th | Where-Object { $_ -like '*|t0' }).Count -ge 2 -and $late.Count -eq 0) "fan bin: the learner's trim -3% -> +17% raises nothing ($($r.ev.Count) events: $(@($r.ev | ForEach-Object { $_.id }) -join ', ')), $(@($th | Where-Object { $_ -like '*|t-20' }).Count) t-20 bins ($($th -join ', ')), the t-20 bins get no sample after it ($($late.Count)) and t0 bins are built ($(@($th | Where-Object { $_ -like '*|t0' }).Count))"

    # the room: baselines at room 26 C, then room 31 C (AC off, a heatwave) with the same cooler: no warning; a real +5 C
    # cooler loss at room 26 C: warned (thermalRiseC 4 in both, so the hotter room is checked against a lower bar)
    $r = Invoke-Pc @{ cfg = @{ thermalRiseC = 4 }; days = 5; seed = 12; lo = 40; hi = 90; spikes = $true; room = { param($d) if ($d -lt 3) { 26.0 } else { 31.0 } } }
    $pk = $(if ($null -ne $r.peak['thermal:cpu']) { [math]::Round($r.peak['thermal:cpu'], 1) } else { 'none' })
    $sa = @($script:health.base.get_Values() | Where-Object { [double]$_.na -gt 0 }).Count
    Test-That ($r.ev.Count -eq 0 -and $null -ne $r.peak['thermal:cpu'] -and $r.peak['thermal:cpu'] -lt 2.5 -and $sa -ge 2) "room: baselines at 26 C, then 2 days at 31 C with the same cooler: no warning ($($r.ev.Count) events), peak thermal deviation $pk C (under 2.5), $sa bins store the indoor estimate of their samples"
    $r = Invoke-Pc @{ cfg = @{ thermalRiseC = 4 }; days = 5; seed = 12; lo = 40; hi = 90; spikes = $true; room = { param($d) 26.0 }; addC = { param($d) if ($d -lt 3) { 0.0 } else { 5.0 } } }
    $up = @(Get-Ev $r 'thermal:cpu' $true)
    Test-That ($up.Count -eq 1 -and ($up[0].day - 3) * 24 -ge 4 -and ($up[0].day - 3) * 24 -le 8 -and @($r.ev | Where-Object { $_.id -ne 'thermal:cpu' }).Count -eq 0) "room: a real +5 C cooler loss at the same room 26 C: thermal raised $(if ($up.Count) { [math]::Round(($up[0].day - 3) * 24, 1) } else { 'never' }) h after (4 to 8 h), nothing else"
    # no indoor estimate (ambient off): the check compares the CPU temp as it is (as before 1.2.2) and says so once
    $r = Invoke-Pc @{ days = 5; seed = 12; lo = 40; hi = 90; spikes = $true; noAmb = $true; room = { param($d) if ($d -lt 3) { 26.0 } else { 31.0 } } }
    $no = @($r.log | Where-Object { $_ -match 'health: no indoor estimate \(ambientEnabled is false\): the thermal check compares the CPU temp as it is' })
    Test-That ($no.Count -eq 1 -and $null -ne $r.peak['thermal:cpu'] -and $r.peak['thermal:cpu'] -ge 3.5) "room: no indoor estimate: one log line ($($no.Count)), the room's +5 C reads through as before 1.2.2 (peak deviation $(if ($null -ne $r.peak['thermal:cpu']) { [math]::Round($r.peak['thermal:cpu'], 1) } else { 'none' }) C)"
    $script:ambOn = $false; $script:amb = $null
    function Get-LearnOffWhy { if (-not $script:learnCfg) { return 'off' }; return '' }
    }} catch {
    $fails.Add('setup/test error: ' + $_.Exception.Message + ' at ' + $_.InvocationInfo.ScriptLineNumber + ' ' + ($_.ScriptStackTrace -replace '\r?\n', ' <- '))
} finally {
    try { Remove-Item -LiteralPath $work -Recurse -Force } catch {}
}
if ($fails.Count -gt 0) { foreach ($f in $fails) { Write-Output "FAIL $f" }; Write-Output ('health tests: {0} passed, {1} FAILED' -f $passed, $fails.Count); exit 1 }
Write-Output ('health tests: {0} passed' -f $passed)
exit 0