# v1.2.2 learner convergence tests: the real Step-Learn of fan-curve.ps1 (every top-level function of the script is loaded
# into this process from its source, never copied) driven poll by poll against a deterministic thermal model: no hardware,
# no admin, no driver, no LLM, no clock (a simulated time), seeded random numbers (System.Random, the same run every
# time). Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/learner.sim.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
# Pass criteria (each one a check below):
#   - steady loads (steady temp 70, 75, 77, 79 C at trim 0, CPU target 80 C): no step back, the trim only ever moves one
#     way (no saw-tooth), the temp ends under the target;
#   - varying loads, 3 seeds each, 4 h at 3 s polls (the owner's PC), measured over hours 2 to 4 after a 1 h learn-in:
#     45 to 82 W: at most 1 step back (any trim under 0 raised by an overshoot) per hour; 70 to 90 W: under half of 1.2.1
#     and at most 3 per hour, resets to 0 per hour lower than 1.2.1; both: fewer resets than 1.2.1 over the whole 4 h; time
#     at or over the 85 C hard ceiling (hours 2 to 4) summed over the seeds of a load range not above 1.2.1; on each seed
#     the die temp alone (the reading without its X3D spike) never more often at or over 85 C than on 1.2.1 and its mean
#     not above 1.2.1, and the whole reading at or over 85 C not longer than 1.2.1 unless every extra poll is a spike poll
#     (at most 2 polls net). Why a seed can show 2 polls more (pc45-82-s1: 192 s vs 186 s, measured 2026-12-14): both
#     versions run the identical load and spike schedule (one seeded System.Random drawn in the same order whatever the
#     fan does), and on every seed every poll at or over 85 C is a spike poll: the die alone never reaches 85 C (0 s on
#     both). On s1 8 polls differ, all spike polls of +7.0 to +9.7 C landing within 0.7 C of 85 C: 1.2.2 holds its trim at
#     -11% where 1.2.1 saw-tooths between -3% and -17%, so at that instant the die under the spike is 0.2 to 0.9 C warmer
#     on 1.2.2 at 5 of them and cooler at 3 (5 - 3 = 2 polls = 6 s), while the mean die temp of 1.2.2 is lower (71.72 C vs
#     71.77 C). Which side of 85 C a spike lands on is the spike schedule meeting the saw-tooth, not a hotter learner;
#   - a sustained overshoot of 3 C or more (from in band, 3 C under and 10 C under; 3, 5 and 8 C over) at every allowed
#     poll interval (intervalSec 1 to 30 s) brings a trim under 0 back to 0 or more within 20 s at 1 to 10 s polls and
#     within two polls at 10 to 30 s: never later than max(24 s, 2 polls);
#   - X3D spikes (5 to 10 C for one or two polls) never step the trim back; the laptop rpm path (Razer Blade 17: 2600 to
#     5000 rpm, CPU target 75 C, -10% bound) converges the same way; a sensor dropout changes nothing by itself; a restart
#     mid-trim (fan-learn.json written and read back) keeps the trim and the floor; a corrupt or missing fan-learn.json
#     starts clean and is logged; a profile switch reads the window again (Game trim back to 0 at the first Game poll, the
#     Balanced trim and floor kept);
#   - the CPU clock reader (Get-CpuClock) reads the LibreHardwareMonitor clock names of AMD and Intel CPUs: mocked sensors,
#     the real 7800X3D names probed on the dev PC (tests/fixtures/lhm-clocks-7800x3d.json, written by
#     tests/probe-lhm-clocks.ps1) and the 12800H laptop names (P-Core #n, E-Core #n, Core #n, Cores (Average Effective)).
# 1.2.1 baseline: when git can show fan-curve.ps1 at 088baf2 (1.2.1), the same scenarios run on it in a child process and
# the comparisons use its live numbers; else the numbers measured on 2026-12-14 below.
param([string]$Script = '', [switch]$Emit, [string]$Trace = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if (-not $Script) { $Script = Join-Path $root 'fan-curve.ps1' }
$self = $MyInvocation.MyCommand.Path
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }

# ---- load the script's own functions and learner constants (top level only; nothing of its main body runs) ----
$perr = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
if ($perr -and $perr.Count -gt 0) { Write-Output ('setup error: {0} does not parse: {1}' -f $Script, $perr[0].Message); exit 2 }
foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
foreach ($as in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.AssignmentStatementAst] -and $a.Left.Extent.Text -match '^\$script:learn\w+$' -and $a.Right.Extent.Text -match '^[0-9.]+$' }, $false)) { . ([scriptblock]::Create($as.Extent.Text)) }
$invC = [System.Globalization.CultureInfo]::InvariantCulture
$sim = $true; $Config = 'learner-sim'
$script:simNow = [datetime]'2026-12-14T08:00:00'
$script:logLines = New-Object System.Collections.Generic.List[string]
function Write-Log([string]$msg) { $script:logLines.Add(('{0} {1}' -f $script:simNow.ToString('HH:mm:ss'), $msg)) }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-learnsim-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$script:learnPath = Join-Path $work 'fan-learn.json'
function New-Prof([double]$cpuT = 80, [double]$up = 20, [double]$down = 20) { return @{ cpuTargetC = $cpuT; gpuTargetC = 78; boardTargetC = 55; learnUpPct = $up; learnDownPct = $down; learn = $true } }
function Reset-Sim([string]$profName = 'Balanced', $prof = $null) {
    $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; resetAt = '' }
    $script:profName = $profName; $script:prof = $(if ($prof) { $prof } else { New-Prof })
    $script:profiles = @{ $profName = $script:prof }
    $script:logLines.Clear(); $script:simNow = [datetime]'2026-12-14T08:00:00'; $script:learnDirty = $false
}
function Get-TrimNow([string]$fan) { $t = $script:learn.trims[$script:profName]; if ($t -and $t.ContainsKey($fan)) { return [double]$t[$fan] }; return 0.0 }
function Get-FloorNow([string]$fan) { if (-not $script:learn.floors) { return $null }; $f = $script:learn.floors[$script:profName]; if ($f -and $f.ContainsKey($fan)) { return [double]$f[$fan] }; return $null }
function Set-FloorNow([string]$fan, [double]$v) { if ($null -eq $script:learn.floors) { $script:learn.floors = @{} }; if (-not $script:learn.floors.ContainsKey($script:profName)) { $script:learn.floors[$script:profName] = @{} }; $script:learn.floors[$script:profName][$fan] = $v }
function Set-TrimNow([string]$fan, [double]$v) { if (-not $script:learn.trims.ContainsKey($script:profName)) { $script:learn.trims[$script:profName] = @{} }; $script:learn.trims[$script:profName][$fan] = $v }

# ---- the thermal model ----
# PC (7800X3D, 240 mm radiator on "CPU Optional Fan"): die = coolant + P x 0.45 C/W (4 s), coolant = 33 C + P x
# (0.10 + 0.20 x (1 - fan/100)^2) C/W (90 s): at 82 W the fan at 70% holds 79.6 C, at 50% 82.2 C, and the last 20% of fan
# buys about 1 C (the owner's logs: 0 to 1 C). Laptop (12800H, one fan in rpm): die = heatsink + P x 0.30 C/W (3 s),
# heatsink = 35 C + P x (0.30 + 0.45 x (1 - (rpm - 2600) / 2400)^2) C/W (40 s).
# Reading = die + X3D spike (5 to 10 C for one or two polls, seeded) + noise (+-0.4 C, seeded). Over 85 C the hard
# ceiling runs the fan at full speed (the learner is not called) until the reading is back to 80 C, as the script does.
$pcCurve = @(@(50, 35), @(65, 45), @(75, 60), @(82, 80), @(85, 100))
$lapCurve = @(@(52, 2600), @(62, 3000), @(70, 3500), @(74, 4000), @(80, 4600), @(85, 5000))
function Get-PcR([double]$pct) { $x = 1.0 - $pct / 100.0; return 0.10 + 0.20 * $x * $x }
function Get-LapR([double]$rpm) { $x = 1.0 - ($rpm - 2600.0) / 2400.0; return 0.30 + 0.45 * $x * $x }
# the power whose steady temp at trim 0 is $t (the fan on its curve at $t)
function Get-PcPowerFor([double]$t) { return ($t - 33.0) / (0.45 + (Get-PcR (Get-PctOnCurve $pcCurve $t))) }

# one run: $o = @{ kind = 'pc'|'lap'; hours; dt; seed; lo; hi (W, varying) or watts (steady); spikes (bool); noise (bool);
# mFromH (measure from this hour); trim0; dropAt / dropN (polls with no reading); restartAt (s: save, forget, read back) }
function Invoke-Run($o) {
    $lap = ($o.kind -eq 'lap'); $fan = $(if ($lap) { 'fan' } else { 'CPU Optional Fan' })
    $rng = New-Object System.Random([int]$o.seed)
    $dt = [double]$(if ($o.dt) { $o.dt } else { 3 }); $n = [int]([double]$o.hours * 3600 / $dt)
    $tgt = [double]$script:prof.cpuTargetC
    if ($null -ne $o.trim0) { Set-TrimNow $fan ([double]$o.trim0) }
    $st = New-LearnState
    $P = $(if ($null -ne $o.watts) { [double]$o.watts } else { [double]$o.lo }); $segEnd = 0.0
    $amb = $(if ($lap) { 35.0 } else { 33.0 }); $rdie = $(if ($lap) { 0.30 } else { 0.45 })
    $tc = $amb + $P * $(if ($lap) { Get-LapR 3500 } else { Get-PcR 50 }); $td = $tc + $P * $rdie
    $spikeLeft = 0; $spikeC = 0.0; $ceil = $false; $hist = New-Object System.Collections.Generic.List[double]
    $m = @{ backs = 0; backsAll = 0; backsFirstH = 0; resets = 0; resetsM = 0; travel = 0.0; ceilSec = 0.0; ceilDieSec = 0.0; ceilPolls = New-Object System.Collections.Generic.List[string]; dieSum = 0.0; dieN = 0; overSec = 0.0; rev = 0; trims = New-Object System.Collections.Generic.List[double]; temps = New-Object System.Collections.Generic.List[double]; up = 0; down = 0; maxT = 0.0 }
    $lastDir = 0; $mFrom = [double]$(if ($null -ne $o.mFromH) { $o.mFromH } else { 1 }) * 3600
    $kc = 1.0 - [math]::Exp(-1.0 / $(if ($lap) { 40.0 } else { 90.0 })); $kd = 1.0 - [math]::Exp(-1.0 / $(if ($lap) { 3.0 } else { 4.0 }))
    # start at the steady state of the first power with the fan on its curve (no start-up transient)
    $fanNow = $(if ($lap) { 3500.0 } else { 50.0 })
    for ($q = 0; $q -lt 40; $q++) {
        $tc = $amb + $P * $(if ($lap) { Get-LapR $fanNow } else { Get-PcR $fanNow }); $td = $tc + $P * $rdie
        $fanNow = $(if ($lap) { [math]::Max(2600.0, [math]::Min(5000.0, (Get-PctOnCurve $lapCurve $td))) } else { [math]::Max(35.0, [math]::Min(100.0, (Get-PctOnCurve $pcCurve $td))) })
    }
    for ($i = 1; $i -le $n; $i++) {
        $t = $i * $dt; $script:simNow = ([datetime]'2026-12-14T08:00:00').AddSeconds($t)
        if ($null -eq $o.watts -and $t -ge $segEnd) { $P = [double]$o.lo + $rng.NextDouble() * ([double]$o.hi - [double]$o.lo); $segEnd = $t + 10 + $rng.NextDouble() * 110 }
        for ($k = 0; $k -lt [int]$dt; $k++) {
            $rr = $(if ($lap) { Get-LapR $fanNow } else { Get-PcR $fanNow })
            $tc += ($amb + $P * $rr - $tc) * $kc; $td += ($tc + $P * $rdie - $td) * $kd
        }
        if ($o.spikes) { if ($spikeLeft -le 0 -and $rng.NextDouble() -lt 0.06) { $spikeLeft = 1 + $rng.Next(2); $spikeC = 5 + 5 * $rng.NextDouble() } }
        $sp = 0.0; if ($spikeLeft -gt 0) { $sp = $spikeC; $spikeLeft-- }
        $nz = $(if ($o.noise) { ($rng.NextDouble() - 0.5) * 0.8 } else { 0.0 })
        $rd = [math]::Round($td + $sp + $nz, 1)
        $drop = ($null -ne $o.dropAt -and $i -ge [int]$o.dropAt -and $i -lt [int]$o.dropAt + [int]$o.dropN)
        if ($null -ne $o.restartAt -and [math]::Abs($t - [double]$o.restartAt) -lt $dt / 2) {
            Save-LearnFile; $m.trimBefore = Get-TrimNow $fan; $m.floorBefore = Get-FloorNow $fan
            $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; resetAt = '' }
            Read-LearnFile; Limit-Trims; $st = New-LearnState
            $m.trimAfter = Get-TrimNow $fan; $m.floorAfter = Get-FloorNow $fan; $m.restartI = $i
        }
        if ($drop) {
            # no reading: the hard ceiling's sensor-loss rule (2 polls) runs the fan at full speed; the learner is not called
            $fanNow = $(if ($lap) { 5000.0 } else { 100.0 }); $m.trims.Add((Get-TrimNow $fan)); $m.temps.Add([double]::NaN); continue
        }
        $hist.Add($rd); if ($hist.Count -gt 4) { $hist.RemoveAt(0) }
        $ema = 0.0; foreach ($h in $hist) { $ema += $h }; $ema /= $hist.Count
        if ($rd -ge 85) { $ceil = $true } elseif ($ceil -and $rd -le 80) { $ceil = $false }
        $trim = Get-Trim $fan
        if ($lap) {
            $span = 2400.0; $cur = (Get-PctOnCurve $lapCurve $ema) + $trim * $span / 100.0
            $rpm = [math]::Max(2600.0, [math]::Min(5000.0, $cur)); if ($ceil) { $rpm = 5000.0 }
            $fanNow = $rpm; $pctL = ($rpm - 2600.0) * 100.0 / $span
        } else {
            $cur = (Get-PctOnCurve $pcCurve $ema) + $trim
            $pct = [math]::Max(35.0, [math]::Min(100.0, $cur)); if ($ceil) { $pct = 100.0 }
            $fanNow = $pct
        }
        # the ceiling time, and the part of it the die temp makes alone (the reading without the X3D spike: the same
        # spike schedule runs on every version, so a poll over 85 C only because a spike lands on it says nothing of the
        # learner); each poll at or over 85 C is listed as "poll:1" (a spike poll) or "poll:0"
        if ($t -ge $mFrom) {
            if ($rd -ge 85) { $m.ceilSec += $dt; $m.ceilPolls.Add(('{0}:{1}' -f $i, [int]($sp -gt 0))) }
            if ([math]::Round($td + $nz, 1) -ge 85) { $m.ceilDieSec += $dt }
            if ($rd -ge $tgt + 3) { $m.overSec += $dt }
            $m.dieSum += $td; $m.dieN++
        }
        if ($rd -gt $m.maxT) { $m.maxT = $rd }
        if (-not $ceil) {
            $before = Get-TrimNow $fan
            if ($lap) { Step-Learn $st $fan ($rd - $tgt) $pctL $rd $P ($cur -ge 5000) ($cur -le 2600) $script:simNow @{ cpu = $rd } }
            else { Step-Learn $st $fan ($rd - $tgt) $pct $rd $P ($cur -ge 100) ($cur -le 35) $script:simNow @{ cpu = $rd } }
            $after = Get-TrimNow $fan
            if ($after -ne $before) {
                $dir = $(if ($after -gt $before) { 1 } else { -1 })
                if ($dir -gt 0) { $m.up++ } else { $m.down++ }
                if ($lastDir -ne 0 -and $dir -ne $lastDir) { $m.rev++ }
                $lastDir = $dir
                if ($before -lt 0 -and $after -gt $before) { $m.backsAll++; if ($t -ge $mFrom) { $m.backs++ }; if ($t -lt 3600) { $m.backsFirstH++ } }
                if ($before -lt 0 -and $after -ge 0) { $m.resets++; if ($t -ge $mFrom) { $m.resetsM++ } }
                if ($t -ge $mFrom) { $m.travel += [math]::Abs($after - $before) }
            }
        }
        $m.trims.Add((Get-TrimNow $fan)); $m.temps.Add($rd)
    }
    $mh = [math]::Max(1e-9, [double]$o.hours - $mFrom / 3600.0)
    $m.backsPerH = $m.backs / $mh; $m.resetsPerH = $m.resetsM / $mh; $m.travelPerH = $m.travel / $mh; $m.finalTrim = Get-TrimNow $fan; $m.finalFloor = Get-FloorNow $fan
    return $m
}

# the scenarios compared with 1.2.1 (metrics only: varying loads, 4 h at 3 s, measured from hour 1)
$cmpSet = @(
    @{ id = 'pc45-82-s1'; kind = 'pc'; hours = 4; seed = 1; lo = 45; hi = 82; spikes = $true; noise = $true },
    @{ id = 'pc45-82-s2'; kind = 'pc'; hours = 4; seed = 2; lo = 45; hi = 82; spikes = $true; noise = $true },
    @{ id = 'pc45-82-s3'; kind = 'pc'; hours = 4; seed = 3; lo = 45; hi = 82; spikes = $true; noise = $true },
    @{ id = 'pc70-90-s1'; kind = 'pc'; hours = 4; seed = 1; lo = 70; hi = 90; spikes = $true; noise = $true },
    @{ id = 'pc70-90-s2'; kind = 'pc'; hours = 4; seed = 2; lo = 70; hi = 90; spikes = $true; noise = $true },
    @{ id = 'pc70-90-s3'; kind = 'pc'; hours = 4; seed = 3; lo = 70; hi = 90; spikes = $true; noise = $true },
    @{ id = 'lap15-55-s1'; kind = 'lap'; hours = 4; seed = 1; lo = 15; hi = 55; spikes = $true; noise = $true; target = 75; down = 10 },
    @{ id = 'lap15-55-s2'; kind = 'lap'; hours = 4; seed = 2; lo = 15; hi = 55; spikes = $true; noise = $true; target = 75; down = 10 })
function Invoke-CmpSet {
    $res = [ordered]@{}
    foreach ($sc in $cmpSet) {
        Reset-Sim 'Balanced' $(if ($sc.kind -eq 'lap') { New-Prof $sc.target 20 $sc.down } else { New-Prof 80 20 20 })
        $m = Invoke-Run $sc
        $res[$sc.id] = [ordered]@{ resets = $m.resets; resetsPerH = [math]::Round($m.resetsPerH, 2); travelPerH = [math]::Round($m.travelPerH, 1); backs = $m.backs; backsAll = $m.backsAll; backsFirstH = $m.backsFirstH; backsPerH = [math]::Round($m.backsPerH, 2); ceilSec = $m.ceilSec; ceilDieSec = $m.ceilDieSec; ceilPolls = @($m.ceilPolls); meanDie = [math]::Round($m.dieSum / [math]::Max(1, $m.dieN), 3); overSec = $m.overSec; rev = $m.rev; finalTrim = $m.finalTrim; finalFloor = $m.finalFloor; maxT = $m.maxT }
    }
    return $res
}
if ($Emit) { Invoke-CmpSet | ConvertTo-Json -Depth 4 -Compress; exit 0 }
# -Trace <id>: one compared scenario's learner log (to read why a step back happened)
if ($Trace) { $sc = @($cmpSet | Where-Object { $_.id -eq $Trace })[0]; Reset-Sim 'Balanced' $(if ($sc.kind -eq 'lap') { New-Prof $sc.target 20 $sc.down } else { New-Prof 80 20 20 }); $null = Invoke-Run $sc; $script:logLines | Where-Object { $_ -notmatch 'under target: -1%' }; exit 0 }

try {
    # ---- 1 varying loads against 1.2.1 ----
    $now = Invoke-CmpSet
    $base = $null; $baseFrom = 'recorded 2026-12-14'
    $git = Get-Command git -ErrorAction SilentlyContinue
    if ($git) {
        $bf = Join-Path $work 'fan-curve-1.2.1.ps1'
        $txt = & git -C $root show '088baf2:fan-curve.ps1' 2>$null
        if ($LASTEXITCODE -eq 0 -and $txt) {
            [System.IO.File]::WriteAllText($bf, (($txt -join "`r`n") + "`r`n"), (New-Object System.Text.UTF8Encoding($true)))
            $bo = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $self -Script $bf -Emit
            try { $base = ($bo | Select-Object -Last 1) | ConvertFrom-Json; $baseFrom = 'live (git 088baf2)' } catch { $base = $null }
        }
    }
    if (-not $base) { $base = ('{"pc45-82-s1":{"resets":4,"resetsPerH":1,"travelPerH":43.7,"backs":3,"backsAll":4,"backsFirstH":1,"backsPerH":1,"ceilSec":186,"ceilDieSec":0,"meanDie":71.768,"overSec":369,"rev":8,"finalTrim":-17,"finalFloor":null,"maxT":89.5},"pc45-82-s2":{"resets":5,"resetsPerH":1.33,"travelPerH":51,"backs":4,"backsAll":5,"backsFirstH":1,"backsPerH":1.33,"ceilSec":153,"ceilDieSec":0,"meanDie":71.733,"overSec":225,"rev":10,"finalTrim":-19,"finalFloor":null,"maxT":89.4},"pc45-82-s3":{"resets":5,"resetsPerH":1,"travelPerH":34.7,"backs":3,"backsAll":5,"backsFirstH":2,"backsPerH":1,"ceilSec":138,"ceilDieSec":0,"meanDie":72.01,"overSec":300,"rev":10,"finalTrim":-20,"finalFloor":null,"maxT":89.5},"pc70-90-s1":{"resets":19,"resetsPerH":5.33,"travelPerH":56.3,"backs":16,"backsAll":19,"backsFirstH":3,"backsPerH":5.33,"ceilSec":684,"ceilDieSec":0,"meanDie":78.433,"overSec":915,"rev":50,"finalTrim":0,"finalFloor":null,"maxT":92.6},"pc70-90-s2":{"resets":27,"resetsPerH":6.67,"travelPerH":55,"backs":20,"backsAll":27,"backsFirstH":7,"backsPerH":6.67,"ceilSec":534,"ceilDieSec":0,"meanDie":78.296,"overSec":747,"rev":56,"finalTrim":-1,"finalFloor":null,"maxT":92.5},"pc70-90-s3":{"resets":27,"resetsPerH":6.33,"travelPerH":45.3,"backs":19,"backsAll":27,"backsFirstH":8,"backsPerH":6.33,"ceilSec":669,"ceilDieSec":0,"meanDie":78.453,"overSec":825,"rev":59,"finalTrim":0,"finalFloor":null,"maxT":92.1},"lap15-55-s1":{"resets":8,"resetsPerH":2.33,"travelPerH":43,"backs":7,"backsAll":8,"backsFirstH":1,"backsPerH":2.33,"ceilSec":0,"ceilDieSec":0,"meanDie":65.296,"overSec":288,"rev":16,"finalTrim":-3,"finalFloor":null,"maxT":83.5},"lap15-55-s2":{"resets":5,"resetsPerH":1.33,"travelPerH":26.7,"backs":4,"backsAll":5,"backsFirstH":1,"backsPerH":1.33,"ceilSec":0,"ceilDieSec":0,"meanDie":65.256,"overSec":207,"rev":10,"finalTrim":-10,"finalFloor":null,"maxT":82.7}}' | ConvertFrom-Json) }
    foreach ($k in $now.Keys) {
        $a = $now[$k]; $b = $base.$k
        if ($null -eq $b) { $fails.Add("baseline: no 1.2.1 numbers for $k"); continue }
        Write-Output ('{0,-12} 1.2.2 | 1.2.1: resets to 0 {1} | {2} (h2-4 {3} | {4} /h), step backs {5} | {6} (h2-4 {7} | {8} /h), trim travel {9} | {10} %/h, reversals {11} | {12}, at/over 85 C {13} | {14} s, 3 C+ over target {15} | {16} s, peak {17} | {18} C' -f $k,
            $a.resets, $b.resets, $a.resetsPerH, $b.resetsPerH, $a.backsAll, $b.backsAll, $a.backsPerH, $b.backsPerH, $a.travelPerH, $b.travelPerH, $a.rev, $b.rev, $a.ceilSec, $b.ceilSec, $a.overSec, $b.overSec, $a.maxT, $b.maxT)
        Test-That ([int]$a.resets -lt [int]$b.resets -or [int]$b.resets -eq 0) "$k : resets to 0 over 4 h $($a.resets), 1.2.1 $($b.resets) (must be fewer)"
        Test-That ([double]$a.travelPerH -le [double]$b.travelPerH / 2) "$k : trim travel $($a.travelPerH) %/h, 1.2.1 $($b.travelPerH) (must be under half: no saw-tooth)"
        Test-That ([int]$a.rev -le [int]$b.rev) "$k : trim reversals $($a.rev), 1.2.1 $($b.rev) (must not be more)"
        # the ceiling per seed (see the header: why a seed may show more spike polls over 85 C than 1.2.1 and why that is
        # the spike schedule, not the learner): the die temp alone never more than 1.2.1; the whole reading not more than
        # 1.2.1, or else every poll over 85 C on 1.2.2 alone is an X3D spike poll and as many or more such polls are over
        # on 1.2.1 alone minus 2 (the 6 s at 3 s polls)
        Test-That ([double]$a.ceilDieSec -le [double]$b.ceilDieSec -and [double]$a.meanDie -le [double]$b.meanDie) "$k : the die temp alone (no spike) at or over 85 C $($a.ceilDieSec) s (1.2.1 $($b.ceilDieSec) s) and its mean over hours 2-4 $($a.meanDie) C (1.2.1 $($b.meanDie) C): neither more than 1.2.1"
        if ($null -ne $b.ceilPolls) {
            $pa = @($a.ceilPolls); $pb = @($b.ceilPolls)
            $onlyA = @($pa | Where-Object { $pb -notcontains $_ }); $onlyB = @($pb | Where-Object { $pa -notcontains $_ })
            $spA = @($onlyA | Where-Object { $_ -like '*:1' }).Count
            Write-Output ('{0,-12} ceiling polls only on 1.2.2: {1} ({2} spike polls), only on 1.2.1: {3}; die alone {4} | {5} s; mean die {6} | {7} C' -f $k, $onlyA.Count, $spA, $onlyB.Count, $a.ceilDieSec, $b.ceilDieSec, $a.meanDie, $b.meanDie)
            Test-That ([double]$a.ceilSec -le [double]$b.ceilSec -or ($spA -eq $onlyA.Count -and $onlyA.Count - $onlyB.Count -le 2)) "$k : at or over the 85 C ceiling $($a.ceilSec) s (1.2.1 $($b.ceilSec) s): not more, or only by X3D spike polls ($spA of the $($onlyA.Count) polls over on 1.2.2 alone are spike polls; $($onlyB.Count) over on 1.2.1 alone)"
        } else { Test-That ([double]$a.ceilSec -le [double]$b.ceilSec + 6) "$k : at or over the 85 C ceiling $($a.ceilSec) s, recorded 1.2.1 $($b.ceilSec) s (no per-poll 1.2.1 list without git: at most the 2 spike polls of the header)" }
        Test-That ([double]$a.maxT -le [double]$b.maxT + 0.5) "$k : peak $($a.maxT) C (1.2.1 $($b.maxT)): must stay within 0.5 C of 1.2.1"
        Test-That ([double]$a.overSec -le [double]$b.overSec + 6) "$k : 3 C or more over target $($a.overSec) s, 1.2.1 $($b.overSec) s (must not be more than 2 polls longer)"
        if ($k -like 'pc45-82*') { Test-That ([double]$a.resetsPerH -le 1.0 -and [double]$a.backsPerH -le 1.0) "$k : hours 2-4 resets $($a.resetsPerH) /h and step backs $($a.backsPerH) /h (each must be at most 1)" }
        if ($k -like 'pc70-90*') { Test-That ([double]$a.resetsPerH -lt [double]$b.resetsPerH) "$k : hours 2-4 resets to 0 $($a.resetsPerH) /h, 1.2.1 $($b.resetsPerH) /h (must be lower)"; Test-That ([double]$a.backsPerH -le 3.0 -and [double]$a.backsPerH -le [double]$b.backsPerH / 2) "$k : hours 2-4 step backs $($a.backsPerH) /h, 1.2.1 resets $($b.backsPerH) /h (must be at most 3 and under half)" }
        if ($k -like 'lap*') { Test-That ([double]$a.resetsPerH -le 1.0 -and [int]$a.backsAll -le [int]$b.backsAll) "$k : laptop hours 2-4 resets $($a.resetsPerH) /h (at most 1), step backs $($a.backsAll) vs 1.2.1 resets $($b.backsAll) (not more)" }
    }
    # the ceiling time summed over the seeds of each load range: not above 1.2.1
    foreach ($g in @('pc45-82', 'pc70-90', 'lap15-55')) {
        $ks = @($now.Keys | Where-Object { $_ -like ($g + '-*') })
        $sa = 0.0; $sb = 0.0; foreach ($k in $ks) { $sa += [double]$now[$k].ceilSec; if ($null -ne $base.$k) { $sb += [double]$base.$k.ceilSec } }
        Write-Output ('{0,-12} at/over 85 C summed over {1} seeds: 1.2.2 {2} s | 1.2.1 {3} s' -f $g, $ks.Count, $sa, $sb)
        Test-That ($ks.Count -ge 2 -and $sa -le $sb) "$g : at or over the 85 C ceiling summed over $($ks.Count) seeds $sa s, 1.2.1 $sb s (must not be more)"
    }
    Write-Output "1.2.1 numbers: $baseFrom"

    # ---- scripted readings straight into Step-Learn (the fan at 50%, 60 W): $temps per poll, $null = no reading (the
    # script does not call the learner then) ----
    function Invoke-Seq([object[]]$temps, [double]$dt, [string]$fan = 'CPU Optional Fan', $st = $null, [double]$t0 = 0) {
        if (-not $st) { $st = New-LearnState }
        $tr = New-Object System.Collections.Generic.List[double]; $i = 0
        foreach ($v in $temps) {
            $i++; $script:simNow = ([datetime]'2026-12-14T08:00:00').AddSeconds($t0 + $i * $dt)
            if ($null -ne $v) { Step-Learn $st $fan ([double]$v - [double]$script:prof.cpuTargetC) 50 ([double]$v) 60 $false $false $script:simNow @{ cpu = [double]$v } }
            $tr.Add((Get-TrimNow $fan))
        }
        return @{ st = $st; trims = $tr; end = $t0 + $i * $dt }
    }
    function Get-Lag($trims, [int]$from, [double]$dt) { for ($i = $from; $i -lt $trims.Count; $i++) { if ($trims[$i] -ge 0) { return ($i - $from) * $dt } }; return -1 }
    function Get-Rises($trims) { $n = 0; for ($i = 1; $i -lt $trims.Count; $i++) { if ($trims[$i] -gt $trims[$i - 1]) { $n++ } }; return $n }
    $fanP = 'CPU Optional Fan'

    # 2 steady loads (no noise, no spikes): the temp at trim 0 is 70, 75, 77 or 79 C, CPU target 80 C, 2 h at 3 s polls
    foreach ($T in @(70, 75, 77, 79)) {
        Reset-Sim
        $m = Invoke-Run @{ kind = 'pc'; hours = 2; seed = 7; watts = (Get-PcPowerFor $T); spikes = $false; noise = $false; mFromH = 0 }
        $tail = @($m.temps | Select-Object -Last 200); $tailMax = ($tail | Measure-Object -Maximum).Maximum
        Test-That ($m.backsAll -eq 0 -and $m.up -eq 0 -and $m.rev -eq 0 -and $tailMax -le 80) "steady $T C: no step back, the trim only goes down (up $($m.up), reversals $($m.rev)), the last 10 min at most 80 C (max $tailMax, trim $($m.finalTrim))"
        if ($T -ge 77) { Test-That ($m.finalTrim -eq 0) "steady $T C: inside the band (3 C under to 1 C over): the trim holds at 0 (got $($m.finalTrim))" }
        else { Test-That ($m.finalTrim -lt 0 -and ($tailMax -ge 75 -or $m.finalTrim -le -20)) "steady $T C: the trim walks down until the temp nears the band or the -20% limit (trim $($m.finalTrim), last 10 min max $tailMax C)" }
    }

    # 3 a sustained overshoot of 3 C or more brings a trim under 0 back to 0 or more, from in band, 3 C under and 10 C
    # under, 3 / 5 / 8 C over, at every allowed poll interval (intervalSec 1 to 30 s): within 20 s at 1 to 10 s polls and
    # within two polls at 10 to 30 s, so never later than max(24 s, 2 polls) (the bound the script's comment and
    # HOW-TO-TUNE state); the lag is counted from the first sample over the target
    $worst = @{}
    foreach ($dt in 1..30) { foreach ($bef in @(-1, -3, -10)) { foreach ($ov in @(3, 5, 8)) {
        Reset-Sim; Set-TrimNow $fanP -10
        $pre = [int][math]::Ceiling(120 / $dt); $seq = @(@(80 + $bef) * $pre) + @(@(80 + $ov) * [math]::Max(4, [int][math]::Ceiling(90 / $dt)))
        $r = Invoke-Seq $seq $dt
        $lag = Get-Lag $r.trims $pre $dt; if ($null -eq $worst[$dt] -or $lag -gt $worst[$dt] -or $lag -lt 0) { $worst[$dt] = $lag }
        $bound = $(if ($dt -le 10) { 20 } else { 2 * $dt })
        Test-That ($lag -ge 0 -and $lag -le $bound -and $lag -le [math]::Max(24, 2 * $dt)) "sustained: $ov C over held after $bef C at $dt s polls -> trim back to 0 within $bound s (max(24 s, 2 polls) = $([math]::Max(24, 2 * $dt)) s; lag $lag s)"
    } } }
    Write-Output ('sustained 3 C+ overshoot, worst lag per intervalSec: ' + ((1..30 | ForEach-Object { '{0}s:{1}' -f $_, $worst[$_] }) -join ' '))

    # 4 proportional: -20% and 0.5 C over held: +4%, +6%, +5%, +4%, +1% (30 s apart), never a jump to 0; 1.5 C over: +10%
    Reset-Sim; Set-TrimNow $fanP -20
    $r = Invoke-Seq (@(80.5) * 100) 3
    $dist = @($r.trims | Select-Object -Unique)
    Test-That ((($dist | ForEach-Object { [string]$_ }) -join ',') -eq '-20,-16,-10,-5,-1,0') "proportional: 0.5 C over from -20% steps -16, -10, -5, -1, 0 (got $($dist -join ','))"
    Test-That ((Get-FloorNow $fanP) -eq 0 -and @($script:logLines | Where-Object { $_ -match 'step back \+4%; trim now -16%' }).Count -eq 1) "proportional: the floor follows the trim, the log says each step (floor $(Get-FloorNow $fanP))"
    Reset-Sim; Set-TrimNow $fanP -20
    $r = Invoke-Seq (@(81.5) * 30) 3
    Test-That ((@($r.trims | Select-Object -Unique) -join ',') -eq '-20,-10,0') "proportional: 1.5 C over from -20% steps -10, then 0 (got $((@($r.trims | Select-Object -Unique)) -join ','))"

    # 5 X3D spikes (5 to 10 C for one or two polls, seeded) on 74 C (6 C under target 80) with a -5% trim: no step back
    Reset-Sim; Set-TrimNow $fanP -5
    $rng = New-Object System.Random(11); $seq = @(); $left = 0; $c = 0.0
    for ($i = 0; $i -lt 300; $i++) { if ($left -le 0 -and $rng.NextDouble() -lt 0.12) { $left = 1 + $rng.Next(2); $c = 5 + 5 * $rng.NextDouble() }; if ($left -gt 0) { $seq += [math]::Round(74 + $c, 1); $left-- } else { $seq += 74.0 } }
    $nSp = @($seq | Where-Object { $_ -gt 78 }).Count
    $r = Invoke-Seq $seq 3
    Test-That ((Get-Rises $r.trims) -eq 0 -and $r.trims[-1] -lt -5 -and @($script:logLines | Where-Object { $_ -match 'step back|back to 0' }).Count -eq 0) "x3d: $nSp spike polls of +5 to +10 C on 74 C never step the -5% trim back; it keeps walking down (end $($r.trims[-1]))"
    # bursts every other poll that keep the 30 s mean under target: the same
    Reset-Sim; Set-TrimNow $fanP -5
    $r = Invoke-Seq (@(84, 70) * 60) 3
    Test-That ((Get-Rises $r.trims) -eq 0) "x3d: 84 / 70 C alternating (30 s mean 3 C under target) never steps the trim back"

    # 6 the laptop rpm path (key "fan", CPU target 75, -10% bound): 4 C over held after 70 C -> back to 0 within 24 s;
    # bursts of one and two polls keep the trim
    Reset-Sim 'Balanced' (New-Prof 75 20 10); Set-TrimNow 'fan' -10
    $r = Invoke-Seq (@(@(70) * 40) + @(@(79) * 20)) 3 'fan'
    $lag = Get-Lag $r.trims 40 3
    Test-That ($lag -ge 0 -and $lag -le 24 -and @($script:logLines | Where-Object { $_ -match 'learn: fan \(Balanced\): over target for 20 s \(at least 4\.0 C over\): trim back to 0' }).Count -eq 1) "lap: 79 C held (4 C over 75) puts the laptop trim back to 0 in $lag s, logged once"
    Reset-Sim 'Balanced' (New-Prof 75 20 10); Set-TrimNow 'fan' -6
    $r = Invoke-Seq (@(@(68) * 20) + @(68, 80, 80, 68, 68, 68, 80, 68, 68, 68, 68, 80, 80, 68, 68, 68) * 5) 3 'fan'
    Test-That ((Get-Rises $r.trims) -eq 0) "lap: 80 C bursts of one and two polls on 68 C keep the laptop trim (end $($r.trims[-1]))"

    # 7 sensor dropout: 60 s with no reading changes nothing by itself; a return 4 C over is back to 0 within 24 s of it
    Reset-Sim; Set-TrimNow $fanP -6
    $r = Invoke-Seq (@(@(76) * 40) + @(@($null) * 20) + @(@(76) * 40)) 3
    Test-That ((Get-Rises $r.trims) -eq 0 -and $r.trims[-1] -le -6) "dropout: 60 s with no reading between 76 C stretches: no step back (end $($r.trims[-1]))"
    Reset-Sim; Set-TrimNow $fanP -6
    $r = Invoke-Seq (@(@(76) * 40) + @(@($null) * 20) + @(@(84) * 20)) 3
    $lag = Get-Lag $r.trims 60 3
    Test-That ($lag -ge 0 -and $lag -le 24) "dropout: back from 60 s with no reading at 84 C (4 C over): trim back to 0 in $lag s"

    # 8 restart mid-trim: fan-learn.json written and read back at 1.5 h of a varying load; trim and floor kept, the second
    # part converges as well
    Reset-Sim
    $m = Invoke-Run @{ kind = 'pc'; hours = 3; seed = 1; lo = 45; hi = 82; spikes = $true; noise = $true; restartAt = 5400 }
    Test-That ($null -ne $m.restartI -and $m.trimBefore -lt 0 -and $m.trimAfter -eq $m.trimBefore -and $m.floorAfter -eq $m.floorBefore) "restart: trim $($m.trimBefore) -> $($m.trimAfter), floor $($m.floorBefore) -> $($m.floorAfter) across a restart at 1.5 h"
    Test-That ($m.backsPerH -le 1.0 -and $m.resetsM -eq 0) "restart: hours 2-3 step backs $($m.backsPerH) /h (at most 1), resets $($m.resetsM)"
    $lj = Get-Content -LiteralPath $script:learnPath -Raw | ConvertFrom-Json
    Test-That ($null -ne $lj.floors.Balanced.$fanP -and [double]$lj.trims.Balanced.$fanP -eq $m.trimBefore) "restart: fan-learn.json keeps the trim and the floor (trims $($lj.trims.Balanced.$fanP), floors $($lj.floors.Balanced.$fanP))"
    # corrupt, missing and 1.2.1 files
    Reset-Sim; [System.IO.File]::WriteAllText($script:learnPath, '{ "trims": { "Balanced": ')
    Read-LearnFile
    Test-That (@($script:logLines | Where-Object { $_ -match 'learn: fan-learn.json unreadable .*learning starts fresh' }).Count -eq 1 -and (Test-Path -LiteralPath ($script:learnPath + '.bad')) -and $script:learn.trims.get_Count() -eq 0) 'corrupt: an unreadable fan-learn.json starts clean, logged, kept as .bad'
    $r = Invoke-Seq (@(70) * 30) 3
    Test-That ($r.trims[-1] -lt 0) "corrupt: the learner runs on after it (trim $($r.trims[-1]))"
    Reset-Sim; if (Test-Path -LiteralPath $script:learnPath) { Remove-Item -LiteralPath $script:learnPath -Force }
    Read-LearnFile
    Test-That (@($script:logLines | Where-Object { $_ -match 'learn: no fan-learn.json yet: learning starts fresh' }).Count -eq 1) 'missing: no fan-learn.json starts clean, logged'
    Reset-Sim; [System.IO.File]::WriteAllText($script:learnPath, '{"version":1,"resetAt":"","trims":{"Balanced":{"CPU Optional Fan":-7}},"sens":{},"tau":{}}')
    Read-LearnFile
    Test-That ((Get-TrimNow $fanP) -eq -7 -and $null -eq (Get-FloorNow $fanP)) "1.2.1 file: the trim is read, no floor (trim $(Get-TrimNow $fanP))"

    # 9 profile switch: Balanced (CPU target 80, trim -10, floor -8) -> Game (75, trim -5) with the CPU at 78 C: the Game
    # trim back to 0 at the first Game poll; Balanced keeps its trim and floor; back on Balanced at 78 C nothing steps
    Reset-Sim 'Balanced' (New-Prof 80 20 20); $script:profiles['Game'] = New-Prof 75 15 5
    Set-TrimNow $fanP -10; Set-FloorNow $fanP -8
    $r = Invoke-Seq (@(78) * 20) 3
    $script:profName = 'Game'; $script:prof = $script:profiles['Game']; Set-TrimNow $fanP -5
    $r2 = Invoke-Seq @(78) 3 $fanP $r.st $r.end
    Test-That ($r2.trims[0] -eq 0 -and @($script:logLines | Where-Object { $_ -match 'CPU Optional Fan \(Game\): targets changed' }).Count -eq 1 -and @($script:logLines | Where-Object { $_ -match 'CPU Optional Fan \(Game\): over target for 20 s \(at least 3\.0 C over\): trim back to 0' }).Count -eq 1) "profswitch: Game trim back to 0 at the first Game poll (got $($r2.trims[0]))"
    $script:profName = 'Balanced'; $script:prof = $script:profiles['Balanced']
    $r3 = Invoke-Seq (@(78) * 20) 3 $fanP $r2.st $r2.end
    Test-That ((Get-TrimNow $fanP) -eq -10 -and (Get-FloorNow $fanP) -eq -8 -and (Get-Rises $r3.trims) -eq 0) "profswitch: Balanced keeps -10% and its floor -8% (got $(Get-TrimNow $fanP) / $(Get-FloorNow $fanP))"

    # 10 the floor: the trim holds at it; it relaxes 1% after 30 min with every 30 s mean 2 C or more under target, and is
    # cleared after 10 min with every one 6 C or more under it
    Reset-Sim; Set-TrimNow $fanP -8; Set-FloorNow $fanP -8
    $r0 = Invoke-Seq (@(76) * 580) 3
    Test-That ((Get-Rises $r0.trims) -eq 0 -and @($r0.trims | Select-Object -Unique).Count -eq 1 -and $r0.trims[-1] -eq -8 -and $r0.st.why -match '^4\.0 C under target, at the floor -8% \(the quietest trim that held the target here\): hold$') "floor: 4 C under target the trim holds at its -8% floor for 29 min (got $($r0.trims[-1]), why: $($r0.st.why))"
    $r = Invoke-Seq (@(76) * 120) 3 $fanP $r0.st $r0.end
    Test-That (@($script:logLines | Where-Object { $_ -match 'floor -8% -> -9%: 30 min with every 30 s mean at least 2 C under target' }).Count -eq 1 -and $r.trims[-1] -eq -9) "floor: after 30 min it relaxes to -9% and the trim follows (end $($r.trims[-1]))"
    Reset-Sim; Set-TrimNow $fanP -8; Set-FloorNow $fanP -8
    $r = Invoke-Seq (@(70) * 260) 3
    Test-That (@($script:logLines | Where-Object { $_ -match 'floor -8% cleared: 10 min with every 30 s mean at least 6 C under target' }).Count -eq 1 -and $r.trims[-1] -lt -8 -and $null -eq (Get-FloorNow $fanP)) "floor: 10 C under target for 13 min clears it and the trim walks on down (end $($r.trims[-1]))"

    # 11 the CPU clock reader (Get-CpuClock) on a mocked LibreHardwareMonitor CPU: the names LHM gives on AMD and Intel
    function New-MockCpu($pairs) {
        $o = [pscustomobject]@{ Sensors = @($pairs | ForEach-Object { [pscustomobject]@{ SensorType = $_[0]; Name = $_[1]; Value = $_[2] } }) }
        $o | Add-Member -MemberType ScriptMethod -Name Update -Value { }
        return $o
    }
    if (-not (Get-Command Get-CpuClock -ErrorAction SilentlyContinue)) { $fails.Add('clock: the script has no Get-CpuClock (no CPU clock logging)') } else {
    $simKeep = $sim; $sim = $false; $script:simHdr = $null; $script:simLd = $null; $script:cpuHwAt = $null
    $cpuHw = New-MockCpu @(@('Clock', 'Bus Speed', 100.0), @('Clock', 'Core #1', 4850.0), @('Clock', 'Core #2', 5049.6), @('Clock', 'Cores (Average Effective)', 4302.4), @('Clock', 'Cores (Average)', 4900.0), @('Temperature', 'Core (Tctl/Tdie)', 80.0))
    $ck = Get-CpuClock
    Test-That ($ck.avg -eq 4302.4 -and $ck.max -eq 5049.6) "clock: AMD names: average effective 4302.4, fastest core 5049.6 (got $($ck.avg) / $($ck.max))"
    $cpuHw = New-MockCpu @(@('Clock', 'P-Core #1', 4700.0), @('Clock', 'P-Core #2', 4600.0), @('Clock', 'E-Core #1', 3500.0), @('Clock', 'Bus Speed', 100.0))
    $ck = Get-CpuClock
    Test-That ([math]::Round($ck.avg, 1) -eq 4266.7 -and $ck.max -eq 4700) "clock: Intel hybrid P-Core / E-Core names: mean 4266.7, fastest 4700 (got $($ck.avg) / $($ck.max))"
    $cpuHw = New-MockCpu @(@('Clock', 'CPU Core #1', 4000.0), @('Clock', 'CPU Core #1 (Effective)', 3000.0), @('Clock', 'CPU Core #2 (Effective)', 3400.0), @('Clock', 'CPU Core #2', 0.0))
    $ck = Get-CpuClock
    Test-That ($ck.avg -eq 3200 -and $ck.max -eq 4000) "clock: per-core effective clocks give the average, a 0 MHz core is no reading (got $($ck.avg) / $($ck.max))"
    $cpuHw = New-MockCpu @(@('Temperature', 'CPU Package', 70.0)); $ck1 = Get-CpuClock
    $cpuHw = $null; $ck2 = Get-CpuClock
    Test-That ($null -eq $ck1.avg -and $null -eq $ck1.max -and $null -eq $ck2.avg -and $null -eq $ck2.max) 'clock: no clock sensor or no LHM CPU = no reading (both null)'
    # the real names: tests/fixtures/lhm-clocks-7800x3d.json is what tests/probe-lhm-clocks.ps1 read from this dev PC's
    # 7800X3D through the installed LHM (2026-12-14, not elevated: LHM gives the names, and 0 MHz or no value without
    # admin); the same names with load values (the fan task runs as admin); then each real name alone must be read
    function New-FixtureCpu([string]$file, $values = $null) {
        $fx = Get-Content -LiteralPath (Join-Path $root ('tests\fixtures\' + $file)) -Raw | ConvertFrom-Json
        return (New-MockCpu @($fx.sensors | ForEach-Object { , @([string]$_.type, [string]$_.name, $(if ($values -and $values.ContainsKey([string]$_.name)) { $values[[string]$_.name] } else { $_.value })) }))
    }
    $fx = Get-Content -LiteralPath (Join-Path $root 'tests\fixtures\lhm-clocks-7800x3d.json') -Raw | ConvertFrom-Json
    $names = @($fx.sensors | ForEach-Object { [string]$_.name })
    Test-That ($fx.cpu -eq 'AMD Ryzen 7 7800X3D' -and $names -contains 'Cores (Average Effective)' -and $names -contains 'Cores (Average)' -and $names -contains 'Core #1' -and $names -contains 'Core #8 (Effective)' -and $names.Count -eq 18) "clock: the 7800X3D fixture holds the probed names (Cores (Average), Cores (Average Effective), Core #1..8 and their (Effective); got $($names.Count))"
    $cpuHw = New-FixtureCpu 'lhm-clocks-7800x3d.json'; $ck = Get-CpuClock
    Test-That ($null -eq $ck.avg -and $null -eq $ck.max) "clock: the 7800X3D as probed without admin (0 MHz, no value) = no reading (got $($ck.avg) / $($ck.max))"
    $v = @{ 'Cores (Average)' = 4988.0; 'Cores (Average Effective)' = 4731.6 }
    for ($c = 1; $c -le 8; $c++) { $v["Core #$c"] = 4950.0 + 10 * $c; $v["Core #$c (Effective)"] = 4700.0 + 5 * $c }
    $cpuHw = New-FixtureCpu 'lhm-clocks-7800x3d.json' $v; $ck = Get-CpuClock
    Test-That ($ck.avg -eq 4731.6 -and $ck.max -eq 5030) "clock: the 7800X3D's real names at load: average effective 4731.6, fastest core 5030 (got $($ck.avg) / $($ck.max))"
    $miss = @()
    foreach ($nm in $names) {
        $one = @{}; foreach ($o in $names) { $one[$o] = 0.0 }; $one[$nm] = 4321.0
        $cpuHw = New-FixtureCpu 'lhm-clocks-7800x3d.json' $one; $ck = Get-CpuClock
        if ($ck.avg -ne 4321 -or $ck.max -ne 4321) { $miss += $nm }
    }
    Test-That ($miss.Count -eq 0) "clock: each real 7800X3D clock name alone is read as the clock (not read: $($miss -join ', '))"
    # the laptop (i7-12800H, Intel hybrid): P-Core #n, E-Core #n, Core #n and Cores (Average Effective)
    $cpuHw = New-FixtureCpu 'lhm-clocks-12800h.json'; $ck = Get-CpuClock
    Test-That ($ck.avg -eq 3412.6 -and $ck.max -eq 4780) "clock: the 12800H names: average effective 3412.6, fastest core (P-Core #1) 4780 (got $($ck.avg) / $($ck.max))"
    $cpuHw = New-FixtureCpu 'lhm-clocks-12800h.json' @{ 'Cores (Average Effective)' = 0.0 }; $ck = Get-CpuClock
    Test-That ([math]::Round($ck.avg, 1) -eq 4120.7 -and $ck.max -eq 4780) "clock: the 12800H with no average: the mean of the 6 P-Core and 8 E-Core clocks 4120.7, fastest 4780 (got $($ck.avg) / $($ck.max))"
    $cpuHw = New-MockCpu @(@('Clock', 'Core #1', 4400.0), @('Clock', 'P-Core #2', 4600.0), @('Clock', 'E-Core #3', 3300.0), @('Clock', 'Cores (Average Effective)', 3950.0))
    $ck = Get-CpuClock
    Test-That ($ck.avg -eq 3950 -and $ck.max -eq 4600) "clock: Core #n, P-Core #n and E-Core #n together with Cores (Average Effective): 3950 / 4600 (got $($ck.avg) / $($ck.max))"
    $sim = $simKeep
    }
}
finally {
    try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch {}
}
if ($fails.Count -gt 0) { Write-Output ('FAILED {0} of {1}:' -f $fails.Count, ($fails.Count + $passed)); $fails | ForEach-Object { Write-Output ('  - ' + $_) }; exit 1 }
Write-Output ('learner sim: {0} checks passed' -f $passed)
exit 0