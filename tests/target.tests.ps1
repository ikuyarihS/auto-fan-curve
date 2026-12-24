# v1.2.5 CPU target tests. 1 to 4: a changed target and the learner (the real Invoke-Headers and Step-Learn of
# fan-curve.ps1, loaded from its source, poll by poll at 3 s against a thermal model; then the real script on a temp
# config). 5: the dashboard's "Keep CPU under" control (FanCurveApp.exe --target-test). No hardware, no admin, no window,
# never the live install or its task. Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/target.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
param([string]$Script = '', [switch]$NoApp)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if (-not $Script) { $Script = Join-Path $root 'fan-curve.ps1' }
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
. (Join-Path $root 'tests\shared.ps1')
$perr = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
if ($perr -and $perr.Count -gt 0) { Write-Output ('setup error: {0} does not parse: {1}' -f $Script, $perr[0].Message); exit 2 }
foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
foreach ($as in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.AssignmentStatementAst] -and $a.Left.Extent.Text -match '^\$script:learn\w+$' -and $a.Right.Extent.Text -match '^[0-9.]+$' }, $false)) { . ([scriptblock]::Create($as.Extent.Text)) }
$invC = [System.Globalization.CultureInfo]::InvariantCulture
$sim = $true; $Config = 'target-sim'; $DryRun = $false; $cfg = [pscustomobject]@{ avgSamples = 4 }
$t0 = [datetime]'2026-12-23T08:00:00'
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-target-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding($false)
$script:learnPath = Join-Path $work 'fan-learn.json'
$script:logLines = New-Object System.Collections.Generic.List[string]
function Write-Log([string]$msg) { $script:logLines.Add(('{0} {1}' -f $script:simNow.ToString('HH:mm:ss'), $msg)) }
# what the poll does around the control loop (config, sensors, status files) is left out
function Update-HeaderConfig { }
function Update-HeaderRpm { }
function Get-TempMap($cpu, $gpu) { return @{ map = @{ cpu = $cpu } } }
function Update-Health($cpu, $lap) { }
function Write-HeaderStatus($tm) { }
function Test-HeaderAllowed($h) { return $true }
function Test-DryWrite { return $false }
function Set-HeaderPct($h, [int]$p) { }

$fanP = 'CPU Optional Fan'
# a radiator fan on a steep curve (100% from 69 C, as on the PC of the live test), Balanced with a -20% learn bound
function Reset-Pc([double]$target) {
    $script:simNow = $t0; $script:logLines.Clear(); $script:perHeader = $true; $script:simHdr = $null; $script:simLd = $null; $script:hdrProfileBad = $false
    $script:fan = @{ name = 'sim' }; $script:ctl = @{ pin = $null; learning = $true; pins = @{}; pinRpm = $null; resetLearnAt = '' }; $script:learnCfg = $true
    $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; resetAt = '' }; $script:learnDirty = $false; $script:learnSavedAt = $t0
    $script:ceil = $false; $script:ceilWhy = ''; $script:ceilC = 85.0; $script:gpuCeilC = 87.0; $script:ceilRelC = 5.0; $script:cpuSeen = $false; $script:cpuNullRun = 0; $script:gpuNullRun = 0
    $script:ceilCpuOver = 0; $script:ceilGpuOver = 0; $script:ceilReleased = $false; $script:ceilCpuLast = $null; $script:ceilGpuLast = $null
    $script:ceilCpuHist = New-Object System.Collections.Generic.List[object]; $script:ceilGpuHist = New-Object System.Collections.Generic.List[object]
    $script:cpuWNow = $null; $script:gpuLoadNow = $null
    $script:profiles = @{ Balanced = (ConvertTo-Profile 'Balanced' ([pscustomobject]@{ cpuTargetC = $target; learnDownPct = 20 })); Quiet = (ConvertTo-Profile 'Quiet' ([pscustomobject]@{ cpuTargetC = 85; learnDownPct = 20 })) }
    $script:profName = 'Balanced'; $script:prof = $script:profiles['Balanced']
    $set = @{ source = @('cpu'); curve = @(@(40, 35), @(60, 70), @(69, 100)); minPct = 35.0; maxPct = 100.0; hysteresisC = 3.0; emaAlpha = 0.3; stepDownPct = 2.0; enabled = $true; pumpFixedPct = $null }
    $script:hdrs = @(@{ name = $fanP; role = 'radiator'; pump = $false; written = $true; rpm = 1400; ctl = @{}; seen = $true; below = $true; zeroRun = 0; lastPct = 100; set = $set; st = @{ ema = $null; pct = $null; why = '' }; lr = $null })
    $script:tc = $null; $script:td = $null; $script:maxPct = 0; $script:maxT = 0.0
}
function Set-Target([double]$v, [string]$p = 'Balanced') { $script:profiles[$p].cpuTargetC = $v }
function Get-T { $t = $script:learn.trims[$script:profName]; if ($t -and $t.ContainsKey($fanP)) { return [double]$t[$fanP] }; return 0.0 }
# die = coolant + P x 0.45 C/W (4 s), coolant = 33 C + P x (0.10 + 0.20 x (1 - fan)^2) C/W (90 s), as in learner.sim.tests.ps1
function Get-R { $x = 1.0 - [double]$script:hdrs[0].lastPct / 100.0; return 0.10 + 0.20 * $x * $x }
function Get-WattsFor([double]$tFull) { return ($tFull - 33.0) / 0.55 }   # the power whose steady temp at 100% fan is $tFull
# one stretch of $sec seconds; $o.fix = a fixed reading instead of the model. Returns the fan percent and temp per poll
function Invoke-Pc([double]$sec, [double]$watts, $fix = $null) {
    $pct = New-Object System.Collections.Generic.List[double]; $tmp = New-Object System.Collections.Generic.List[double]; $tr = New-Object System.Collections.Generic.List[double]
    if ($null -eq $script:tc) { $script:tc = 33.0 + $watts * 0.10; $script:td = $script:tc + $watts * 0.45 }
    for ($i = 0; $i -lt [int]($sec / 3); $i++) {
        $script:simNow = $script:simNow.AddSeconds(3)
        for ($k = 0; $k -lt 3; $k++) { $script:tc += (33.0 + $watts * (Get-R) - $script:tc) * (1.0 - [math]::Exp(-1.0 / 90.0)); $script:td += ($script:tc + $watts * 0.45 - $script:td) * (1.0 - [math]::Exp(-1.0 / 4.0)) }
        $rd = $(if ($null -ne $fix) { [double]$fix } else { [math]::Round($script:td, 1) })
        Update-Ceiling $rd $null
        Invoke-Headers $rd $null $false
        $pct.Add([double]$script:hdrs[0].lastPct); $tmp.Add($rd); $tr.Add((Get-T))
    }
    return @{ pct = $pct; t = $tmp; trim = $tr }
}
function Get-FloorOf { return (Get-Floor $fanP) }

try {
    # ---- 1 a steady load, 80 -> 70 -> 75 (the live test of 2026-12-23): 70.3 C at full speed ----
    $w = Get-WattsFor 70.3
    Reset-Pc 80
    $a = Invoke-Pc 3600 $w
    Test-That ($a.trim[-1] -lt -5 -and $a.pct[-1] -le 95) "steady: under 80 C the fan runs slower than its curve (trim $($a.trim[-1])%, fan $($a.pct[-1])%)"
    Set-Target 70
    $b = Invoke-Pc 1200 $w
    Test-That ($b.trim[-1] -ge 0 -and $b.pct[-1] -eq 100 -and (Get-FloorOf) -eq 0) "steady: at 70 the trim is back at 0 or more, floor 0%, fan 100% (trim $($b.trim[-1]), floor $(Get-FloorOf), fan $($b.pct[-1])%)"
    Set-Target 75
    $c = Invoke-Pc 1800 $w
    Write-Output ('steady 80 -> 70 -> 75: fan {0}% at 70; after the raise {1}% at 30 s, {2}% at 60 s, {3}% at 120 s, {4}% at 30 min; temp {5} -> {6} C' -f $b.pct[-1], $c.pct[9], $c.pct[19], $c.pct[39], $c.pct[-1], $b.t[-1], $c.t[-1])
    Test-That ($c.pct[39] -le $b.pct[-1] - 10) "steady: 2 min after 70 -> 75 the fan is at least 10% slower ($($b.pct[-1])% -> $($c.pct[39])%)"
    Test-That (($c.t | Measure-Object -Maximum).Maximum -le 75 -and @($script:logLines | Where-Object { $_ -match 'step back|back to 0' -and $_ -ge $t0.AddSeconds(4800).ToString('HH:mm:ss') }).Count -eq 0) "steady: the CPU stays under 75 C the whole 30 min after it, no step back (max $(($c.t | Measure-Object -Maximum).Maximum) C)"
    Test-That (@($script:logLines | Where-Object { $_ -match 'target cpu 70 -> 75 C: the floor 0% of the old target is dropped' }).Count -eq 1) 'steady: the log says the target changed and its floor is dropped'

    # ---- 2 a load too hot for the new target ----
    # 2a 77 C at full speed: over 75 from the start, the fan never slows down
    $w = Get-WattsFor 77; Reset-Pc 80; $null = Invoke-Pc 1800 $w; Set-Target 70; $b = Invoke-Pc 900 $w; Set-Target 75
    $c = Invoke-Pc 1200 $w
    Write-Output ('too hot (77 C at 100%): fan min {0}%, trim {1}% after 70 -> 75' -f ($c.pct | Measure-Object -Minimum).Minimum, $c.trim[-1])
    Test-That (($c.pct | Measure-Object -Minimum).Minimum -eq 100 -and ($c.trim | Measure-Object -Minimum).Minimum -ge 0) "too hot: 77 C at full speed keeps 100% after 70 -> 75 (min $(($c.pct | Measure-Object -Minimum).Minimum)%, trim min $(($c.trim | Measure-Object -Minimum).Minimum))"
    # 2b a fan whose speed buys a lot (60% there, 3 C between 60% and 40%): it slows down to the new target, then the load
    # goes up: the 30 s guard steps back, sets a new floor, and the temp ends at the target
    Reset-Pc 70; $script:hdrs[0].set.curve = @(@(40, 60), @(90, 60)); $null = Invoke-Pc 1200 66; Set-Target 73
    $q = Invoke-Pc 300 66; $c = Invoke-Pc 2100 68
    $mx = ($c.t | Measure-Object -Maximum).Maximum; $end = ($c.t | Select-Object -Last 200 | Measure-Object -Average).Average
    Write-Output ('hot once slowed (target 73): max {0} C, last 10 min {1:N1} C, trim low {2}%, end {3}%, floor {4}%' -f $mx, $end, ($q.trim | Measure-Object -Minimum).Minimum, $c.trim[-1], (Get-FloorOf))
    Test-That (($q.trim | Measure-Object -Minimum).Minimum -le -5 -and $mx -gt 73 -and $mx -lt 74.5 -and $end -le 73.1 -and $null -ne (Get-FloorOf) -and $c.trim[-1] -gt ($q.trim | Measure-Object -Minimum).Minimum) "hot once slowed: over the new target by under 1.5 C (max $mx), stepped back, under it in the end ($($end.ToString('0.0', $invC)) C, floor $(Get-FloorOf))"
    # 2c the load jumps right after the raise: 3 C over held = trim 0 within 24 s; and the hard ceiling on 2 polls
    $w = Get-WattsFor 70.3; Reset-Pc 80; $null = Invoke-Pc 1800 $w; Set-Target 70; $null = Invoke-Pc 900 $w; Set-Target 75
    $c = Invoke-Pc 90 $w; $was = $c.trim[-1]
    $d = Invoke-Pc 60 $w 78.2
    $lag = -1; for ($i = 0; $i -lt $d.trim.Count; $i++) { if ($d.trim[$i] -ge 0) { $lag = 3 * $i; break } }
    Test-That ($was -le -5 -and $lag -ge 0 -and $lag -le 24 -and (Get-FloorOf) -eq 0) "guard: 3.2 C over held from 90 s after the raise: trim $was% back to 0 in $lag s, floor 0 under the new target"
    Test-That ($d.trim[-1] -ge 0) 'guard: the fast walk ends with the step back'
    Reset-Pc 70; $null = Invoke-Pc 900 (Get-WattsFor 70.3); Set-Target 75; $null = Invoke-Pc 45 (Get-WattsFor 70.3); $d = Invoke-Pc 6 (Get-WattsFor 70.3) 86
    Test-That ($d.pct[1] -eq 100 -and $script:ceil) "ceiling: 86 C on 2 polls 45 s after a raise: 100% ($($d.pct -join ','))"
    # 2d a small overshoot of the new target: the 30 s step back works right after the raise
    Reset-Pc 70; $null = Invoke-Pc 900 (Get-WattsFor 70.3); Set-Target 75; $c = Invoke-Pc 90 (Get-WattsFor 70.3); $was = $c.trim[-1]; $d = Invoke-Pc 45 0 75.8
    Test-That ($was -lt 0 -and $d.trim[-1] -gt $was -and @($script:logLines | Where-Object { $_ -match 'over target for 30 s .*step back' }).Count -ge 1) "guard: 0.8 C over for 30 s steps the trim back ($was% -> $($d.trim[-1])%)"

    # ---- 3 which floor holds: only one learned against the target in force ----
    Reset-Pc 80; $null = Invoke-Pc 60 0 77.5; Set-Trim $fanP -8; Set-Floor $fanP -8.0
    Set-Target 78; $null = Invoke-Pc 3 0 76
    Test-That ($null -eq (Get-FloorOf) -and (Get-T) -eq -8) "down: 80 -> 78 drops the floor, the trim stays while the temp is under it (floor $(Get-FloorOf), trim $(Get-T))"
    Set-Floor $fanP -8.0; $null = Invoke-Pc 600 0 76
    Test-That ((Get-FloorOf) -eq -8) 'unchanged: a floor holds while its target stays'
    $script:profName = 'Quiet'; $script:prof = $script:profiles['Quiet']; $null = Invoke-Pc 60 0 76; $script:profName = 'Balanced'; $script:prof = $script:profiles['Balanced']; $null = Invoke-Pc 3 0 76
    Test-That ((Get-FloorOf) -eq -8) 'a profile switch and back is not a changed target: the floor holds'
    # kept over a restart with the same target; the target edited while the task was off counts as changed
    Save-LearnFile; $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; resetAt = '' }; Read-LearnFile; $script:hdrs[0].lr = $null; $null = Invoke-Pc 3 0 76
    Test-That ((Get-FloorOf) -eq -8) 'restart: the floor and its target come back from fan-learn.json'
    Save-LearnFile; Set-Target 82; $script:learn = @{ trims = @{}; sens = @{}; tau = @{}; floors = @{}; resetAt = '' }; Read-LearnFile; $script:hdrs[0].lr = $null; $r = Invoke-Pc 120 0 76
    Test-That ($null -eq (Get-FloorOf) -and $r.trim[-1] -lt -12) "restart with a target raised meanwhile: the old floor is gone, the trim walks down (trim $($r.trim[-1]))"
    # a 1.2.4 file has floors but no targets: dropped once, its trims kept
    [System.IO.File]::WriteAllText($script:learnPath, '{"version":1,"resetAt":"","trims":{"Balanced":{"CPU Optional Fan":-3}},"sens":{},"tau":{},"floors":{"Balanced":{"CPU Optional Fan":0}}}', $utf8)
    Read-LearnFile
    Test-That ($null -eq (Get-FloorOf) -and (Get-T) -eq -3) "1.2.4 file: its floor is dropped, its trim read (floor $(Get-FloorOf), trim $(Get-T))"
    # raise, lower, raise in short order, and a positive trim learned at the low target
    Reset-Pc 70; $null = Invoke-Pc 300 0 70.4; Set-Trim $fanP 10; Set-Target 75; $r = Invoke-Pc 120 0 70.4
    Test-That ($r.trim[-1] -le 0) "a +10% trim of the old target is gone within 2 min ($($r.trim[-1])%)"
    Set-Target 70; $r = Invoke-Pc 60 0 70.4; Set-Target 75; $r2 = Invoke-Pc 120 0 70.4
    Test-That ($r.trim[-1] -gt $r.trim[0] -and $r2.trim[-1] -lt $r.trim[-1] - 8) "75 -> 70 -> 75 in a minute: stepping back while it is over 70, then down again ($($r.trim[0])% -> $($r.trim[-1])% -> $($r2.trim[-1])%)"

    # ---- 3b a profile switch while a raise is walking, both directions (steady 72.5 C at full speed) ----
    $w = Get-WattsFor 72.5
    function Set-Prof([string]$p) { $script:profName = $p; $script:prof = $script:profiles[$p] }
    function Reset-Two { Reset-Pc 75
        $script:profiles['Balanced'] = ConvertTo-Profile 'Balanced' ([pscustomobject]@{ cpuTargetC = 75; learnDownPct = 35; radiator = [pscustomobject]@{ offsetPct = -30 } })
        $script:profiles['Game'] = ConvertTo-Profile 'Game' ([pscustomobject]@{ cpuTargetC = 75; learnDownPct = 20 }); Set-Prof 'Game' }
    # Game raised, 60 s later Balanced (its target unchanged): as without the raise
    $sw2 = @{}; foreach ($up in $false, $true) {
        Reset-Two; $null = Invoke-Pc 300 $w; if ($up) { Set-Target 76 'Game' }; $null = Invoke-Pc 60 $w; Set-Prof 'Balanced'; $r = Invoke-Pc 1200 $w
        $sw2[$up] = @{ trim = ($r.trim | Measure-Object -Minimum).Minimum; pct = ($r.pct | Measure-Object -Minimum).Minimum; over = 3 * @($r.t | Where-Object { $_ -gt 75 }).Count }
        Write-Output ('Game{0}, then Balanced: trim lowest {1}, fan lowest {2}%, {3} s over 75 C' -f $(if ($up) { ' raised 75 -> 76' } else { '' }), $sw2[$up].trim, $sw2[$up].pct, $sw2[$up].over)
    }
    Test-That ($sw2[$true].trim -ge -1 -and $sw2[$true].pct -ge 69 -and $sw2[$true].over -eq 0 -and $sw2[$true].trim -eq $sw2[$false].trim -and $sw2[$true].pct -eq $sw2[$false].pct) "switch: a raise in Game does not slow Balanced (trim lowest $($sw2[$true].trim), fan lowest $($sw2[$true].pct)%, $($sw2[$true].over) s over 75 C)"
    # Balanced raised, then Game with the floor -5 and its target unchanged: the floor holds
    Reset-Two; $null = Invoke-Pc 30 0 70; Set-Trim $fanP -5; Set-Floor $fanP -5.0; Set-Prof 'Balanced'; $null = Invoke-Pc 60 0 70; Set-Target 76; $null = Invoke-Pc 60 0 70; $walk = Get-T
    Set-Prof 'Game'; $r = Invoke-Pc 280 0 70
    Test-That ($walk -le -2 -and ($r.trim | Measure-Object -Minimum).Minimum -eq -5 -and (Get-FloorOf) -eq -5) "switch: a raise in Balanced (trim $walk) does not walk Game under its floor -5 (trim lowest $(($r.trim | Measure-Object -Minimum).Minimum), floor $(Get-FloorOf))"
    # back in the raised profile, also after longer than the walk may last: the walk goes on, and only for what is left of it
    $null = Invoke-Pc 120 0 70; Set-Prof 'Balanced'; $r = Invoke-Pc 120 0 70; $r2 = Invoke-Pc 300 0 70
    Test-That ((Get-FloorOf) -eq $null -and $r.trim[-1] -le $walk - 8 -and $script:hdrs[0].lr.fastFrom -eq $null) "switch: Balanced again 400 s later: its walk goes on ($walk% -> $($r.trim[-1])%) and ends"
    # raised while the other profile runs: it walks once it is active; lowered back meanwhile: it does not
    Reset-Two; $null = Invoke-Pc 60 0 70; Set-Prof 'Balanced'; $null = Invoke-Pc 60 0 70; Set-Prof 'Game'; $null = Invoke-Pc 60 0 70; Set-Target 78; $null = Invoke-Pc 60 0 70; Set-Prof 'Balanced'; $r = Invoke-Pc 90 0 70
    Test-That ($r.trim[-1] -le $r.trim[0] - 8) "switch: a target raised while the other profile runs still slows the fan once it is active ($($r.trim[0])% -> $($r.trim[-1])%)"
    Set-Prof 'Game'; $null = Invoke-Pc 30 0 70; Set-Target 76; Set-Prof 'Balanced'; $a0 = Get-T; $r = Invoke-Pc 90 0 70
    Test-That ($r.trim[-1] -ge $a0 - 5 -and @($script:logLines | Select-Object -Last 8 | Where-Object { $_ -match 'under the raised target' }).Count -eq 0) "switch: lowered while the other profile runs: the old walk does not go on ($a0% -> $($r.trim[-1])%)"

    # ---- 4 the real script, hot reload on a temp config: 80 -> 70 -> 75 at 70.4 C; the laptop (one rpm curve) ----
    $env:FANCURVE_TEST_BATTERY = '0'
    function Invoke-Script([string[]]$argv) {
        $so = Join-Path $work ([guid]::NewGuid().ToString('N') + '.out')
        $q = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"{0}"' -f $Script)) + @($argv | ForEach-Object { '"{0}"' -f $_ })
        $p = Start-Process -FilePath 'powershell.exe' -ArgumentList $q -RedirectStandardOutput $so -WindowStyle Hidden -PassThru; $null = $p.Handle
        if (-not $p.WaitForExit(110000)) { try { $p.Kill() } catch {}; $script:fails.Add('run timed out') }
        return [System.IO.File]::ReadAllText($so)
    }
    function New-Case([string]$name, $over) {
        $d = Join-Path $work $name; New-Item -ItemType Directory -Path $d | Out-Null
        $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
        foreach ($k in $over.Keys) { $c | Add-Member -NotePropertyName $k -NotePropertyValue $over[$k] -Force }
        [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), ($c | ConvertTo-Json -Depth 10), $utf8); return $d
    }
    $hd = @(@{ match = $fanP; role = 'radiator'; curve = @(@(40, 35), @(60, 70), @(69, 100)) })
    $d = New-Case 'real' @{ headers = $hd; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 80; learnDownPct = 20 } } }
    $fx = [ordered]@{ headers = @(@{ name = 'System Fan #1'; rpm = @(1310) }, @{ name = $fanP; rpm = @(1400) }); temps = @(1..140 | ForEach-Object { [ordered]@{ cpu = 70.4; gpu = 50; board = 40 } })
        edits = @(@{ poll = 60; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 70; learnDownPct = 20 } } }, @{ poll = 90; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 75; learnDownPct = 20 } } }) }
    [System.IO.File]::WriteAllText((Join-Path $d 'fx.json'), ($fx | ConvertTo-Json -Depth 10), $utf8)
    $log = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimHeaders', (Join-Path $d 'fx.json'), '-SimStepSec', '3')
    $i = $log.IndexOf('edited before poll 90'); $sets = @([regex]::Matches($log.Substring([math]::Max(0, $i)), ('(\d\d:\d\d:\d\d) headers: ' + [regex]::Escape($fanP) + ' -> (\d+)%')))
    $atEdit = [regex]::Match($log, '(\d\d:\d\d:\d\d) sim: config headers edited before poll 90').Groups[1].Value
    $in2 = @($sets | Where-Object { $atEdit -and ([datetime]::ParseExact($_.Groups[1].Value, 'HH:mm:ss', $null) - [datetime]::ParseExact($atEdit, 'HH:mm:ss', $null)).TotalSeconds -le 120 } | ForEach-Object { [int]$_.Groups[2].Value })
    Test-That ($i -ge 0 -and $in2.Count -ge 1 -and $in2[-1] -le 90) "real script: hot reload 70 -> 75, the fan within 2 min: $($in2 -join ', ')%"
    $lj = Get-Content -LiteralPath (Join-Path $d 'fan-learn.json') -Raw | ConvertFrom-Json
    Test-That ([double]$lj.targets.Balanced.$fanP.cpu -eq 75 -and $null -eq $lj.floors.Balanced.$fanP) 'real script: fan-learn.json keeps the target the trim belongs to, the 70 C floor is gone'
    $d = New-Case 'lap' @{ profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 75; learnDownPct = 20 } } }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), '{"version":1,"resetAt":"","trims":{"Balanced":{"fan":0}},"sens":{},"tau":{},"floors":{"Balanced":{"fan":0}},"targets":{"Balanced":{"fan":{"cpu":70}}}}', $utf8)
    [System.IO.File]::WriteAllText((Join-Path $d 'load.json'), '{"load":[],"control":[]}', $utf8)
    $log = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimTemps', ((@('70.4') * 50) -join ','), '-SimLoad', (Join-Path $d 'load.json'))
    $rp = @([regex]::Matches($log, 'dry-run: would set (\d+) rpm') | ForEach-Object { [int]$_.Groups[1].Value })
    Test-That ($rp.Count -ge 2 -and $rp[-1] -le $rp[0] - 200) "laptop: a raise from 70 to 75 slows the one fan within 2.5 min ($($rp -join ' -> ') rpm)"

    # ---- 5 the app's control ----
    if (-not $NoApp) {
        $exe = Get-AppExe $root
        if (-not $exe) { $fails.Add('app: FanCurveApp.exe is not there and could not be built') } else {
            $so = Join-Path $work 'app.out'
            $p = Start-Process -FilePath $exe.FullName -ArgumentList '--target-test' -RedirectStandardOutput $so -WindowStyle Hidden -PassThru; $null = $p.Handle
            if (-not $p.WaitForExit(110000)) { try { $p.Kill() } catch {}; $fails.Add('app: --target-test timed out') }
            $ao = @([System.IO.File]::ReadAllLines($so)); $bad = @($ao | Where-Object { $_ -like 'FAIL*' })
            foreach ($l in $bad) { $fails.Add('app: ' + $l) }
            Test-That ($p.ExitCode -eq 0 -and $ao[-1] -match '^target-test: \d+ checks passed$') "app: --target-test passes (exit $($p.ExitCode), $($ao[-1]))"
            Write-Output $ao[-1]
        }
    }
}
finally { try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch {} }
if ($fails.Count -gt 0) { Write-Output ('FAILED {0} of {1}:' -f $fails.Count, ($fails.Count + $passed)); $fails | ForEach-Object { Write-Output ('  - ' + $_) }; exit 1 }
Write-Output ('target: {0} checks passed' -f $passed)
exit 0
