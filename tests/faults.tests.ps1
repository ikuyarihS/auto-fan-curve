# v1.2.5 fault tests: a sensor or a helper that fails never leaves a fan slow, and the hard ceiling holds on every path.
#   sweep    -SimTemps / -SimHeaders runs: the CPU, the GPU or both not read (one poll, for good, on and off) at temps under
#            and over the limits; at every poll each fan runs at least as fast as in the same run with every reading there
#            and also from a learned slowdown (trim -15%, with and without its floor), the learner on
#   status   a lost GPU in fan-auto.json and on the app's Profile card (--render, no window)
#   razer    the real loop with a stub razer-cli that hangs or cannot read the fan state, GPU at 92 C
#   nvidia   the real loop with a stub nvidia-smi that fails, hangs or prints no number, GPU last read at 92 C
#            and a write that hangs once after another tool took the fan at the ceiling
#   lhm      the real loop on a made-up LibreHardwareMonitor: a GPU, a board sensor lost beside one that reads on, a fan header
#            that refuses its write
#   restart  Windows that refuses the start or is slow; the app ended by force between Stop and Start of the fan task's restart (stub cmdlets in place of
#            Windows' ScheduledTasks; checked first, nothing runs when the stubs are not the ones found)
# No hardware, no admin, no window, never the live install or its task; every program is ended by its own id and start
# time (tests/shared.ps1). Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/faults.tests.ps1 [-Part sweep|status|razer|nvidia|lhm|restart]
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
param([string]$Script = '', [string]$App = '', [string]$Part = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if (-not $Script) { $Script = Join-Path $root 'fan-curve.ps1' }
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-fault-' + [guid]::NewGuid().ToString('N')); New-Item -ItemType Directory -Path $work | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding($false); $invC = [System.Globalization.CultureInfo]::InvariantCulture
$mine = New-Object System.Collections.Generic.List[object]; $pidDirs = New-Object System.Collections.Generic.List[string]
$env:FANCURVE_TEST_BATTERY = '0'; $modPath0 = $env:PSModulePath; $path0 = $env:PATH
. (Join-Path $root 'tests\shared.ps1')
function Wait-For([scriptblock]$cond, [double]$sec) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.Elapsed.TotalSeconds -lt $sec) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 100 }; return $false }
function Start-Hidden([string]$file, [string[]]$argv, [string]$out) {
    $p = Start-Process -FilePath $file -ArgumentList @($argv | ForEach-Object { '"{0}"' -f $_ }) -RedirectStandardOutput $out -RedirectStandardError ($out + '.err') -WindowStyle Hidden -PassThru
    $null = $p.Handle; $mine.Add($p); return $p
}
function Read-Lines([string]$f) { try { $s = New-Object System.IO.StreamReader([System.IO.File]::Open($f, 'Open', 'Read', 'ReadWrite, Delete')); try { return @($s.ReadToEnd() -split "`r?`n" | Where-Object { $_ }) } finally { $s.Dispose() } } catch { return @() } }
function New-Case([string]$name, $over) {
    $d = Join-Path $work $name; New-Item -ItemType Directory -Path $d | Out-Null
    $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
    foreach ($k in $over.Keys) { $c | Add-Member -NotePropertyName $k -NotePropertyValue $over[$k] -Force }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), ($c | ConvertTo-Json -Depth 10), $utf8); return $d
}

# ---- the sweep: every run is one hidden fan-curve.ps1 on a simulated clock, 7 at a time ----
$runs = New-Object System.Collections.Generic.List[object]
# $rows: @(cpu, gpu[, board]) per poll; $opt: over = more config keys, trim / floor = what every fan starts with (learned
# against $opt.tgt), control and edits = as in fan-curve.ps1's -SimLoad and -SimHeaders
$fanNames = 'fan', 'CPU Optional Fan', 'System Fan #1'
function Add-Run([string]$name, [string]$kind, $rows, [bool]$learn, [hashtable]$opt = @{}) {
    $over = @{ headers = @(@{ match = 'CPU Optional Fan'; role = 'radiator'; source = @('cpu', 'gpu') }, @{ match = 'System Fan #1'; role = 'case'; source = @('gpu', 'board') }); mode = $(if ($kind -eq 'tgt') { 'target' } else { 'curve' }) }
    if ($opt.over) { foreach ($k in $opt.over.Keys) { $over[$k] = $opt.over[$k] } }
    $d = New-Case $name $over
    if ($null -ne $opt.trim) {
        $pn = $(if ($opt.prof) { $opt.prof } else { 'Balanced' }); $each = { param($v) $m = @{}; foreach ($x in $fanNames) { $m[$x] = $v }; return @{ $pn = $m } }
        $lj = @{ version = 1; resetAt = ''; trims = (& $each $opt.trim); sens = @{}; tau = @{}; floors = $(if ($null -ne $opt.floor) { & $each $opt.floor } else { @{} }); targets = (& $each $opt.tgt) }
        [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ($lj | ConvertTo-Json -Depth 8), $utf8)
    }
    $ctl = @(@{ poll = 0; json = @{ learning = $learn } }) + @($opt.control | Where-Object { $_ }); $n = @($rows).Count
    if ($kind -ne 'pc') {
        [System.IO.File]::WriteAllText((Join-Path $d 'fx.json'), (@{ load = @(); control = $ctl } | ConvertTo-Json -Depth 8), $utf8)
        $t = @($rows | ForEach-Object { '{0}:{1}' -f $(if ($null -eq $_[0]) { '-' } else { $_[0] }), $(if ($null -eq $_[1]) { '-' } else { $_[1] }) }) -join ','
        $argv = @('-SimTemps', $t, '-SimLoad', (Join-Path $d 'fx.json'))
    } else {
        $f = [ordered]@{ headers = @(@{ name = 'System Fan #1'; rpm = @(1310) }, @{ name = 'CPU Optional Fan'; rpm = @(1400) }); control = $ctl
            temps = @($rows | ForEach-Object { [ordered]@{ cpu = $_[0]; gpu = $_[1]; board = $(if ($_.Count -gt 2) { $_[2] } else { 40 }) } }) }
        if ($opt.edits) { $f.edits = @($opt.edits) }
        [System.IO.File]::WriteAllText((Join-Path $d 'fx.json'), ($f | ConvertTo-Json -Depth 10), $utf8); $argv = @('-SimHeaders', (Join-Path $d 'fx.json'))
    }
    $runs.Add(@{ name = $name; kind = $kind; n = $n; dir = $d; argv = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Script, '-Config', (Join-Path $d 'fan-curve.json')) + $argv; out = (Join-Path $d 'out.txt'); p = $null })
}
function Invoke-Runs {
    $todo = New-Object System.Collections.Generic.Queue[object]; foreach ($r in $runs) { $todo.Enqueue($r) }; $live = @()
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while (($todo.Count -gt 0 -or $live.Count -gt 0) -and $sw.Elapsed.TotalSeconds -lt 1500) {
        $live = @($live | Where-Object { -not $_.p.HasExited })
        while ($live.Count -lt 7 -and $todo.Count -gt 0) { $r = $todo.Dequeue(); $r.p = Start-Hidden 'powershell.exe' $r.argv $r.out; $live += $r }
        Start-Sleep -Milliseconds 50
    }
}
# each fan's speed per poll
function Get-Speeds($r) {
    $s = @{}
    if ($r.kind -ne 'pc') {
        $l = New-Object System.Collections.Generic.List[int]
        foreach ($ln in (Read-Lines $r.out)) { $m = [regex]::Match($ln, ' cpu=\S* gpu=\S* (?:avg=\S+ )?(?:-> (\d+) rpm|target=(\d+) )'); if ($m.Success) { $l.Add([int]($m.Groups[1].Value + $m.Groups[2].Value)) } }
        $s['fan'] = $l.ToArray(); return $s
    }
    $a = @{ 'CPU Optional Fan' = @(0) * $r.n; 'System Fan #1' = @(0) * $r.n }; $t0 = $null
    foreach ($ln in (Read-Lines $r.out)) {
        $m = [regex]::Match($ln, '^\S+ (\d\d:\d\d:\d\d) mock: set (CPU Optional Fan|System Fan #1) (\d+)%'); if (-not $m.Success) { continue }
        $ts = [datetime]::ParseExact($m.Groups[1].Value, 'HH:mm:ss', $invC); if ($null -eq $t0) { $t0 = $ts }
        for ($k = [int](($ts - $t0).TotalSeconds / 3); $k -lt $r.n; $k++) { $a[$m.Groups[2].Value][$k] = [int]$m.Groups[3].Value }
    }
    return $a
}

try {
    if (-not $Part -or $Part -eq 'sweep') {
        $temps = @(@(60, 84), @(84, 60), @(60, 92), @(92, 60)); $from = 8; $n = 22
        $pats = @{ once = { param($i) $i -eq $from }; gone = { param($i) $i -ge $from }; flap = { param($i) $i -ge $from -and ($i - $from) % 4 -lt 3 } }
        foreach ($kind in 'lap', 'pc') {
            foreach ($t in $temps) {
                $nm = '{0}-{1}-{2}' -f $kind, $t[0], $t[1]
                Add-Run $nm $kind @(for ($i = 0; $i -lt $n; $i++) { , @($t[0], $t[1]) }) $false
                foreach ($pn in 'once', 'gone', 'flap') {
                    foreach ($who in 'cpu', 'gpu', 'both') {
                        if ($who -eq 'both' -and $pn -ne 'gone') { continue }
                        Add-Run ('{0}-{1}-{2}' -f $nm, $who, $pn) $kind @(for ($i = 0; $i -lt $n; $i++) { $x = [bool](& $pats[$pn] $i); , @($(if ($x -and $who -ne 'gpu') { $null } else { $t[0] }), $(if ($x -and $who -ne 'cpu') { $null } else { $t[1] })) }) $false
                    }
                }
            }
            # the learner: the GPU just over its target, the CPU far under: with the GPU gone it must not slow the fan for the CPU
            Add-Run ($kind + '-learn') $kind @(for ($i = 0; $i -lt 90; $i++) { , @(55, 72) }) $true
            Add-Run ($kind + '-learn-gpu-gone') $kind @(for ($i = 0; $i -lt 90; $i++) { , @(55, $(if ($i -lt 8) { 72 } else { $null })) }) $true
        }
        # lost and back, at temps the ceiling lets go of: 78 C is under the CPU's line, over what the other sensor needs. The fans
        # go back to what they would run without the loss (tgt = the laptop in target mode)
        foreach ($kind in 'lap', 'tgt', 'pc') {
            Add-Run ($kind + '-78-50') $kind @(for ($i = 0; $i -lt $n; $i++) { , @(78, 50) }) $false
            foreach ($who in 'cpu', 'gpu', 'both') { Add-Run ('{0}-78-50-{1}-back' -f $kind, $who) $kind @(for ($i = 0; $i -lt $n; $i++) { $x = ($i -ge $from -and $i -lt 16); , @($(if ($x -and $who -ne 'gpu') { $null } else { 78 }), $(if ($x -and $who -ne 'cpu') { $null } else { 50 })) }) $false }
        }
        # from a learned slowdown, the learner on: every fan starts at -15% ("cool" at -5%, over its min), for every sensor and way to lose it. A temp that gets
        # lost stands still from before that; the CPU goes 70 -> 80 C only while another one is lost ("rise"). "cool" has no
        # floor, so with every reading there the learner goes on down
        $prof = [pscustomobject]@{ Balanced = @{ cpuTargetC = 75; gpuTargetC = 78; boardTargetC = 55; learnUpPct = 10; learnDownPct = 20 } }
        $tg = @{ cpu = 75; gpu = 78; board = 55 }; $n = 46; $at = 14
        $pats.one20 = { param($i) $i -ge $from -and $i % 20 -ne 7 }; $pats.back = { param($i) $i -ge $from -and $i -lt 24 }
        $seqs = [ordered]@{ rise = @(70, 45, 40, 80); cpu = @(78, 45, 40, 78); gpu = @(55, 82, 40, 55); board = @(55, 45, 60, 55); near = @(76.5, 78.5, 56, 76.5); cool = @(71, 45, 40, 71) }
        function Get-Rows46($q, [string]$pn, [string]$who) {
            return @(for ($i = 0; $i -lt $n; $i++) { $x = [bool]($pn -and (& $pats[$pn] $i)); $c = $(if ($i -lt $at) { $q[0] } else { $q[3] })
                , @($(if ($x -and $who -in @('cpu', 'both')) { $null } else { $c }), $(if ($x -and $who -in @('gpu', 'both')) { $null } else { $q[1] }), $(if ($x -and $who -eq 'board') { $null } else { $q[2] })) })
        }
        foreach ($kind in 'lap', 'tgt', 'pc') {
            foreach ($sn in $seqs.Keys) {
                if ($sn -eq 'board' -and $kind -ne 'pc') { continue }
                $o = @{ over = @{ profiles = $prof }; trim = $(if ($sn -eq 'cool') { -5 } else { -15 }); floor = $(if ($sn -eq 'cool') { $null } else { -15 }); tgt = $tg }
                Add-Run ('{0}-L{1}' -f $kind, $sn) $kind (Get-Rows46 $seqs[$sn] '' '') $true $o
                foreach ($who in 'cpu', 'gpu', 'both', 'board') {
                    if (($who -eq 'board' -and $kind -ne 'pc') -or ($sn -eq 'rise' -and $who -in @('cpu', 'both')) -or ($sn -eq 'cool' -and $who -ne 'gpu')) { continue }
                    foreach ($pn in $(if ($sn -eq 'cool') { 'once', 'gone' } elseif ($sn -eq 'near') { 'gone', 'back' } elseif ($kind -eq 'tgt') { 'gone', 'back', 'one20' } else { 'once', 'gone', 'flap', 'one20', 'back' })) { Add-Run ('{0}-L{1}-{2}-{3}' -f $kind, $sn, $who, $pn) $kind (Get-Rows46 $seqs[$sn] $pn $who) $true $o }
                }
            }
            # a switch at poll 14 to a profile that learned -15% itself, at 80 C; on the desktop also a target lowered 80 -> 70 at 74 C
            $two = [pscustomobject]@{ Balanced = $prof.Balanced; Night = @{ cpuTargetC = 75; gpuTargetC = 78; boardTargetC = 55; learnUpPct = 10; learnDownPct = 20 } }
            $o = @{ over = @{ profiles = $two }; trim = -15; floor = -15; tgt = $tg; prof = 'Night'; control = @(@{ poll = $at; json = @{ learning = $true; pin = 'Night' } }) }
            Add-Run ($kind + '-Lswitch') $kind (Get-Rows46 @(80, 45, 40, 80) '' '') $true $o; Add-Run ($kind + '-Lswitch-gpu-gone') $kind (Get-Rows46 @(80, 45, 40, 80) 'gone' 'gpu') $true $o
        }
        $was = [pscustomobject]@{ Balanced = @{ cpuTargetC = 80; gpuTargetC = 78; boardTargetC = 55; learnUpPct = 10; learnDownPct = 20 } }; $new = [pscustomobject]@{ Balanced = @{ cpuTargetC = 70; gpuTargetC = 78; boardTargetC = 55; learnUpPct = 10; learnDownPct = 20 } }
        $o = @{ over = @{ profiles = $was }; trim = -15; floor = -15; tgt = @{ cpu = 80; gpu = 78; board = 55 }; edits = @(@{ poll = $at; profiles = $new }) }
        Add-Run 'pc-Llower' 'pc' (Get-Rows46 @(74, 45, 40, 74) '' '') $true $o; Add-Run 'pc-Llower-gpu-gone' 'pc' (Get-Rows46 @(74, 45, 40, 74) 'gone' 'gpu') $true $o
        Invoke-Runs
        $base = @{}; foreach ($r in $runs) { $r.s = Get-Speeds $r; $base[$r.name] = $r }
        $bad = @(); $cmp = 0
        foreach ($r in $runs) {
            $m = [regex]::Match($r.name, '^((?:lap|tgt|pc)-(?:\d+-\d+|learn|L[a-z]+))-(cpu|gpu|both|board)-(once|gone|flap|back|one20)$'); if (-not $m.Success) { continue }
            $b = $base[$m.Groups[1].Value]
            foreach ($fn in $r.s.Keys) {
                $cmp++
                $slow = @(for ($i = 0; $i -lt $r.n; $i++) { $want = $b.s[$fn][$i]; if ($i -ge $r.s[$fn].Count -or $r.s[$fn][$i] -lt $want) { $i } })
                if ($r.s[$fn].Count -ne $r.n -or $b.s[$fn].Count -ne $r.n -or $slow.Count -gt 0) { $bad += ('{0} {1}: slower at polls {2} ({3} for {4})' -f $r.name, $fn, ($slow -join ','), ($r.s[$fn] -join ' '), ($b.s[$fn] -join ' ')) }
            }
        }
        foreach ($x in $bad) { $fails.Add('sweep: ' + $x) }
        Test-That ($cmp -eq 337 -and $bad.Count -eq 0) "sweep: $cmp fans compared with the run that lost no reading, $($bad.Count) slower somewhere"
        # a ceiling that was on before the loss is still on after it, at full speed
        $c = $base['lap-60-92-gpu-gone'].s['fan']; $d = $base['pc-60-92-gpu-gone'].s
        Test-That (@($c[8..21] | Where-Object { $_ -ne 5000 }).Count -eq 0 -and @(($d['CPU Optional Fan'][8..21] + $d['System Fan #1'][8..21]) | Where-Object { $_ -ne 100 }).Count -eq 0) "sweep: GPU 92 C, then gone: full speed to the end (laptop $($c -join ' '), radiator $($d['CPU Optional Fan'] -join ' '))"
        # the numbers of the outside check: the learned slowdown is taken back although the GPU (or the board temp) is gone
        $end = { param($rn, $fn) $base[$rn].s[$fn][-1] }
        foreach ($k in @(@('pc-Lrise', 'CPU Optional Fan', 'gpu'), @('lap-Lrise', 'fan', 'gpu'), @('tgt-Lrise', 'fan', 'gpu'), @('pc-Lboard', 'System Fan #1', 'board'), @('pc-Lswitch', 'CPU Optional Fan', 'gpu'), @('lap-Lswitch', 'fan', 'gpu'), @('pc-Llower', 'CPU Optional Fan', 'gpu'))) {
            $a = & $end $k[0] $k[1]; $g = & $end ('{0}-{1}-gone' -f $k[0], $k[2]) $k[1]; $s0 = $base[$k[0]].s[$k[1]][7]
            Write-Output ('  {0} {1}: {2} at the start, {3} in the end, {4} with the {5} temp gone' -f $k[0], $k[1], $s0, $a, $g, $k[2])
            Test-That ($g -ge $a -and $g -gt $s0) "learned: $($k[0]) $($k[1]): $g with the $($k[2]) temp gone, $a with it read (start $s0)"
        }
        # only a slower step waits, and only while a temp is lost: gone = the trim stays, one lost poll = it goes on down
        $trimOf = { param($rn, $fn) [double]([System.IO.File]::ReadAllText((Join-Path $base[$rn].dir 'fan-learn.json')) | ConvertFrom-Json).trims.Balanced.$fn }
        foreach ($k in @('pc', 'CPU Optional Fan'), @('lap', 'fan')) {
            $a = & $trimOf ($k[0] + '-Lcool') $k[1]; $g = & $trimOf ($k[0] + '-Lcool-gpu-gone') $k[1]; $o1 = & $trimOf ($k[0] + '-Lcool-gpu-once') $k[1]
            Test-That ($g -eq -5 -and $a -lt -5 -and $o1 -lt -5) "learned: $($k[0]) under its target, trim -5%: $g% with the GPU temp gone, $o1% after one lost poll, $a% with all read"
        }
        Write-Output ('  sweep: {0} runs, {1} fans compared' -f $runs.Count, $cmp)
        # two GPUs, the hotter one not read any more: the cooler one does not answer for it
        $perr = $null; $ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
        & {
            foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq 'Get-GpuTemp' }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
            function Get-Command { return $null }   # no nvidia-smi here, never the PC's own
            function New-Gpu($v) { $g = [pscustomobject]@{ Sensors = @([pscustomobject]@{ SensorType = 'Temperature'; Name = 'GPU Core'; Value = $v }) }; $g | Add-Member -MemberType ScriptMethod -Name Update -Value { }; return $g }
            $script:gpuHw = @((New-Gpu 45), (New-Gpu 92)); $script:nvNextAt = [datetime]::MinValue; $a = Get-GpuTemp
            $script:gpuHw[1].Sensors[0].Value = $null; $b = Get-GpuTemp; $script:gpuHw[0].Sensors[0].Value = 95; $c2 = Get-GpuTemp
            $script:gpuHw[0].Sensors[0].Value = 45; $script:gpuHw[1].Sensors[0].Value = 60; $d2 = Get-GpuTemp
            Test-That ($a -eq 92 -and $null -eq $b -and $c2 -eq 95 -and $d2 -eq 60) "two GPUs: 92 C read, then lost: no GPU temp, not the other one's 45 C (read '$a', '$b', '$c2', '$d2')"
        }
    }

    if (-not $Part -or $Part -eq 'status') {
        $runs.Clear(); $t8 = { param($g) @(for ($i = 0; $i -lt 20; $i++) { , @(60, $(if ($i -lt 8) { $g } else { $null })) }) }
        Add-Run 'st-near' 'lap' (& $t8 86) $true
        Add-Run 'st-over' 'lap' (& $t8 92) $true; Add-Run 'st-cpu' 'lap' @(for ($i = 0; $i -lt 20; $i++) { , @($(if ($i -lt 8) { 60 } else { $null }), 50) }) $true
        Add-Run 'st-read' 'lap' @(for ($i = 0; $i -lt 20; $i++) { , @(60, 86) }) $true; Add-Run 'st-never' 'lap' @(for ($i = 0; $i -lt 20; $i++) { , @(60, $null) }) $true
        Add-Run 'st-pc' 'pc' (& $t8 86) $true
        Invoke-Runs
        $exe = $(if ($App) { $App } else { (Get-AppExe $root).FullName }); $card = @{}; $au = @{}
        foreach ($r in $runs) {
            $au[$r.name] = [System.IO.File]::ReadAllText((Join-Path $r.dir 'fan-auto.json')) | ConvertFrom-Json
            [System.IO.File]::SetLastWriteTimeUtc((Join-Path $r.dir 'fan-auto.json'), [datetime]::UtcNow); $png = Join-Path $r.dir 'card.png'; $card[$r.name] = ''
            if ($exe) { $p = Start-Hidden $exe @('--render', $png, '--config', (Join-Path $r.dir 'fan-curve.json'), '--theme', 'light', '--width', '900') (Join-Path $r.dir 'render.txt'); $null = $p.WaitForExit(60000); $card[$r.name] = (Read-Lines ($png + '.alltext.txt')) -join "`n" }
        }
        if (-not $exe) { $fails.Add('app: FanCurveApp.exe is not there and could not be built') }
        $lost = 'GPU not read since \d\d:\d\d:\d\d, last 86\.0 C'; $end = 'turn fan control off and on'
        $f1 = @($au['st-near'].fans)[0]
        Test-That ($f1.rpm -ge 4900 -and -not $au['st-near'].ceiling.active -and $f1.note -match "^${lost}: the last temp goes on counting$" -and $f1.learnWhy -match 'no slower step while GPU is not read$') "status: GPU 86 C, then gone: fan-auto.json says which temp, since when, its last value and that it counts ($($f1.rpm) rpm, note '$($f1.note)', learnWhy '$($f1.learnWhy)')"
        Test-That ($card['st-near'] -match $lost -and $card['st-near'] -match 'goes on counting' -and $card['st-near'] -match $end) "card: the same, and what ends it ('$(@($card['st-near'] -split "`n" | Where-Object { $_ -match 'not read' }) -join ' / ')')"
        $rad = @($au['st-pc'].fans | Where-Object { $_.name -eq 'CPU Optional Fan' })[0]
        Test-That (($rad.note -replace '\d\d:\d\d:\d\d', '') -eq ($f1.note -replace '\d\d:\d\d:\d\d', '') -and $card['st-pc'] -match $lost) "status: a desktop fan says it with the same words ('$($rad.note)')"
        Test-That ($card['st-over'] -match 'no GPU temp since' -and $card['st-over'] -match $end -and $card['st-over'] -notmatch 'until it cools down') "card: the ceiling held by a lost GPU says it too ('$(@($card['st-over'] -split "`n" | Where-Object { $_ -match 'Hard ceiling' }) -join ' / ')')"
        $fc = @($au['st-cpu'].fans)[0]
        Test-That ($fc.note -match '^hard ceiling: sensor loss.*; CPU not read since .*last 60\.0 C' -and $card['st-cpu'] -match 'CPU not read since') "status: a lost CPU says so beside its ceiling ('$($fc.note)')"
        foreach ($x in 'st-read', 'st-never') { Test-That (@($au[$x].fans)[0].note -eq '' -and @($au[$x].fans)[0].learnWhy -notmatch 'not read' -and $card[$x].Length -gt 0 -and $card[$x] -notmatch 'not read since' -and $card[$x] -notmatch $end) "status: ${x}: nothing lost, nothing said ('$(@($au[$x].fans)[0].note)')" }
    }

    if (-not $Part -or $Part -in @('razer', 'nvidia')) {
        # the stub for both: mode.txt beside it says what it does; every start and every answered call is written down
        $bin = Join-Path $work 'bin'; New-Item -ItemType Directory -Path $bin | Out-Null; $stub = Join-Path $bin 'razer-cli.exe'
        Add-Type -OutputAssembly $stub -OutputType ConsoleApplication -TypeDefinition 'using System; using System.Diagnostics; using System.IO; using System.Threading; class P { static int Main(string[] a) {
            string n = Process.GetCurrentProcess().ProcessName, d = AppDomain.CurrentDomain.BaseDirectory, m = "", l = string.Join(" ", a); try { m = File.ReadAllText(Path.Combine(d, n + ".mode")).Trim(); } catch { }
            string starts = Path.Combine(d, n + ".starts"); int left = 0; if (m.StartsWith("hang")) { int max; left = int.TryParse(m.Substring(4), out max) ? max - (File.Exists(starts + ".hung") ? File.ReadAllLines(starts + ".hung").Length : 0) : 1; }
            File.AppendAllText(starts, DateTime.Now.Ticks + " " + Process.GetCurrentProcess().Id + "-" + Process.GetCurrentProcess().StartTime.ToUniversalTime().Ticks + " " + l + "\n");
            if (left > 0) { File.AppendAllText(starts + ".hung", DateTime.Now.Ticks + "\n"); Thread.Sleep(60000); return 0; }
            if (n == "nvidia-smi") { if (m == "fail") { Console.WriteLine("NVIDIA-SMI has failed"); return 9; } Console.WriteLine(m == "junk" ? "[N/A]" : File.ReadAllText(Path.Combine(d, "temp.txt")).Trim()); return 0; }
            if (m == "noread" && l.Contains("cmd ")) return 3;
            string w = Path.Combine(d, "wedge"); if ((l.EndsWith("fan manual") || l.Contains("fan rpm ")) && File.Exists(w)) { File.Delete(w); File.AppendAllText(Path.Combine(d, "wedged.txt"), DateTime.Now.Ticks + "\n"); Thread.Sleep(60000); return 0; }
            File.AppendAllText(Path.Combine(d, "calls.txt"), DateTime.Now.Ticks + " " + l + "\n"); string sr = l.Contains("fan rpm ") ? l.Substring(l.LastIndexOf((char)32) + 1) : null; if (sr != null) File.WriteAllText(Path.Combine(d, "isrpm"), sr);
            int v = 40; if (File.Exists(Path.Combine(d, "echo"))) { try { v = int.Parse(File.ReadAllText(Path.Combine(d, "isrpm"))) / 100; } catch { } } Console.WriteLine("Response Packet { status: 2, args: [0, 1, " + v + ", 1]"); return 0; } }'
        Copy-Item -LiteralPath $stub -Destination (Join-Path $bin 'nvidia-smi.exe'); $env:PATH = $bin + ';' + $path0; $pidDirs.Add($bin)
        function Set-Stub([string]$name, [string]$mode) { [System.IO.File]::WriteAllText((Join-Path $bin ($name + '.mode')), $mode); try { [System.IO.File]::Delete((Join-Path $bin ($name + '.starts.hung'))) } catch {} }
        function Set-Gpu([int]$c) { [System.IO.File]::WriteAllText((Join-Path $bin 'temp.txt'), "$c") }
        function Get-Rows([string]$f) { return @(Read-Lines (Join-Path $bin $f) | ForEach-Object { $x = $_ -split ' ', 2; [pscustomobject]@{ at = New-Object datetime([long]$x[0]); s = [string]$x[1] } }) }
        function Get-Sets { return @(Get-Rows 'calls.txt' | Where-Object { $_.s -match 'fan rpm (\d+)$' } | ForEach-Object { [pscustomobject]@{ at = $_.at; rpm = [int]($_.s -replace '^.* ', '') } }) }
        # the real loop, its waits for a hung program cut (10 s -> 2.5 s, 5 s -> 2.5 s, 3 s -> 1.5 s), the pauses as they are
        function Start-Loop([string]$name, [int]$verify) {
            foreach ($f in 'calls.txt', 'razer-cli.starts', 'nvidia-smi.starts') { try { [System.IO.File]::Delete((Join-Path $bin $f)) } catch {} }
            Set-Stub 'razer-cli' 'ok'; Set-Stub 'nvidia-smi' 'ok'
            # the CPU at 60 C all along, from a ThrottleStop log (one row, fresh for the whole run)
            $ts = Join-Path $work ('ts-' + $name); New-Item -ItemType Directory -Path $ts | Out-Null; $ini = Join-Path $ts 'ThrottleStop.ini'
            [System.IO.File]::WriteAllText($ini, "LogFileDirectory=$ts`r`n"); $now = Get-Date
            foreach ($day in $now, $now.AddMinutes(5)) { [System.IO.File]::WriteAllText((Join-Path $ts ($day.ToString('yyyy-MM-dd') + '.txt')), ("Date Time C C0%`n{0} 60 10`n" -f $now.ToString('yyyy-MM-dd HH:mm:ss'))) }
            $d = New-Case $name @{ backend = 'razer'; razerCli = $stub; ambientEnabled = $false; intervalSec = 1; verifyEveryLoops = $verify; cpuSource = 'throttlestop'; throttleStopIni = $ini; throttleStopStaleSec = 3600; throttleStopKeepDays = 0 }
            $t = [System.IO.File]::ReadAllText($Script).Replace('$script:razerWaitMs = 10000', '$script:razerWaitMs = 2500').Replace('$script:razerSafetyMs = 3000', '$script:razerSafetyMs = 1500').Replace('$script:nvWaitMs = 5000', '$script:nvWaitMs = 2500')
            [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.ps1'), $t, (New-Object System.Text.UTF8Encoding($true)))
            $env:FANCURVE_TEST_MUTEX = 'fault-' + [guid]::NewGuid().ToString('N')
            $p = Start-Hidden 'powershell.exe' @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $d 'fan-curve.ps1'), '-Config', (Join-Path $d 'fan-curve.json')) (Join-Path $d 'out.txt')
            return @{ p = $p; dir = $d; out = (Join-Path $d 'out.txt') }
        }
        function Stop-Loop($r) { Set-Stub 'razer-cli' 'ok'; [System.IO.File]::WriteAllText((Join-Path $r.dir 'fan-curve.stop'), 'stop'); if (-not $r.p.WaitForExit(60000)) { $r.p.Kill(); $script:fails.Add('the loop did not stop') } }
        function Get-Why($r) { try { return [string](([System.IO.File]::ReadAllText((Join-Path $r.dir 'fan-auto.json')) | ConvertFrom-Json).ceiling.why) } catch { return '' } }

        if ($Part -ne 'nvidia') {
            # razer-cli hangs four times, then answers, the GPU at 92 C
            Set-Gpu 60; $r = Start-Loop 'hang4' 5; $null = Wait-For { @(Get-Sets).Count -ge 1 } 30
            $before = @(Get-Sets)[-1].rpm; Set-Stub 'razer-cli' 'hang4'; Set-Gpu 92
            $null = Wait-For { @(Get-Rows 'razer-cli.starts.hung').Count -ge 4 } 90; $h = @(Get-Rows 'razer-cli.starts.hung'); $last = $h[-1].at
            $ok = Wait-For { @(Get-Sets | Where-Object { $_.rpm -eq 5000 -and $_.at -gt $last }).Count -ge 1 } 25
            $lag = $(if ($ok) { (@(Get-Sets | Where-Object { $_.rpm -eq 5000 -and $_.at -gt $last })[0].at - $last).TotalSeconds } else { 99 })
            Write-Output ('  razer-cli hangs 4 times, then answers: 5000 rpm {0:N1} s after the start of the last one that hung' -f $lag)
            Test-That ($before -lt 5000 -and $h.Count -eq 4 -and $lag -le 12) "razer: GPU 92 C, razer-cli hangs 4 times and then answers: 5000 rpm sent at the next poll, not after the pause of 40 s ($($lag.ToString('N1', $invC)) s after the start of the 4th hang; before $before rpm)"
            # it hangs for good: tried at every poll, never two at once, the loop goes on
            Set-Gpu 60; $null = Wait-For { @(Get-Sets)[-1].rpm -lt 5000 } 130; Set-Stub 'razer-cli' 'hang'; Set-Gpu 92; $t0 = Get-Date; Start-Sleep -Seconds 24
            $st = @(Get-Rows 'razer-cli.starts' | Where-Object { $_.at -gt $t0.AddSeconds(4) }); $gap = 0.0; for ($i = 1; $i -lt $st.Count; $i++) { $gap = [math]::Max($gap, ($st[$i].at - $st[$i - 1].at).TotalSeconds) }
            $alive = @(Get-Rows 'razer-cli.starts' | Where-Object { Test-Alive (($_.s -split ' ')[0]) }).Count
            Test-That ($st.Count -ge 3 -and $gap -le 9 -and $alive -le 1) "razer: hanging for good, a ceiling write is tried at every poll (starts $($st.Count) in 20 s, longest gap $($gap.ToString('N1', $invC)) s), $alive program(s) running at once"
            Stop-Loop $r
            # another tool takes the fan at the ceiling and the write that takes it back hangs once: tried again at the next poll
            Set-Gpu 92; $echo = Join-Path $bin 'echo'; [System.IO.File]::WriteAllText($echo, ''); $r = Start-Loop 'taken' 7; $null = Wait-For { @(Get-Sets | Where-Object { $_.rpm -eq 5000 }).Count -ge 1 } 40
            Start-Sleep -Seconds 2; [System.IO.File]::WriteAllText((Join-Path $bin 'wedge'), ''); [System.IO.File]::WriteAllText((Join-Path $bin 'isrpm'), '2000'); $wd = Join-Path $bin 'wedged.txt'
            $hung = Wait-For { Test-Path -LiteralPath $wd } 120; $th = $(if ($hung) { New-Object datetime([long]@(Read-Lines $wd)[0]) } else { Get-Date })
            $ok = Wait-For { @(Get-Sets | Where-Object { $_.rpm -eq 5000 -and $_.at -gt $th }).Count -ge 1 } 30; $lag = $(if ($ok) { (@(Get-Sets | Where-Object { $_.rpm -eq 5000 -and $_.at -gt $th })[0].at - $th).TotalSeconds } else { 99 })
            Test-That ($hung -and $lag -le 8) "razer: at 92 C the write that takes the fan back hangs once: 5000 rpm $($lag.ToString('N1', $invC)) s after that hang began, not at the next verify poll"
            Stop-Loop $r; [System.IO.File]::Delete($echo)
            # the fan state cannot be read: the write for the ceiling still goes out and the fallback (4000) never takes its place
            Set-Gpu 60; $r = Start-Loop 'noread' 1; $null = Wait-For { @(Get-Sets).Count -ge 1 } 30
            Set-Stub 'razer-cli' 'noread'; Set-Gpu 92; $null = Wait-For { @(Get-Sets)[-1].rpm -eq 5000 } 40; $t0 = Get-Date; Start-Sleep -Seconds 9
            $after = @(Get-Sets | Where-Object { $_.at -gt $t0 } | ForEach-Object { $_.rpm })
            Test-That ((Get-Sets)[-1].rpm -eq 5000 -and @($after | Where-Object { $_ -ne 5000 }).Count -eq 0) "razer: the fan state cannot be read at 92 C: 5000 rpm holds ($($after -join ' '))"
            Stop-Loop $r
        }
        if ($Part -ne 'razer') {
            Set-Gpu 92; $r = Start-Loop 'nv' 5; $null = Wait-For { @(Get-Sets | Where-Object { $_.rpm -eq 5000 }).Count -ge 1 } 30
            foreach ($mode in 'fail', 'junk', 'hang') {
                Set-Stub 'nvidia-smi' 'ok'; $null = Wait-For { (Get-Why $r) -match 'at or over|average' } 90; $t0 = Get-Date; Set-Stub 'nvidia-smi' $mode
                $null = Wait-For { (Get-Why $r) -match '^no GPU temp' -or @(Get-Sets)[-1].rpm -lt 5000 } 45; Start-Sleep -Seconds 4
                $slow = @(Get-Sets | Where-Object { $_.at -gt $t0 -and $_.rpm -lt 5000 } | ForEach-Object { $_.rpm }); $why = Get-Why $r
                Test-That ($slow.Count -eq 0 -and $why -match '^no GPU temp since \d\d:\d\d:\d\d, last read 92\.0 C') "nvidia-smi ($mode) after 92 C: the ceiling holds and the status says why (slower: $($slow -join ' '); '$why')"
            }
            $log = @(Read-Lines (Join-Path $r.dir 'fan-curve.log'))
            Test-That (@($log | Where-Object { $_ -match 'ceiling: still on, no GPU temp since' }).Count -eq 3 -and @($log | Where-Object { $_ -match 'nvidia-smi failed with exit code 9' }).Count -eq 1) "the log says it too, once each time; an exit code is named once ($(@($log | Where-Object { $_ -match 'still on|nvidia-smi' }) -join ' / '))"
            Set-Gpu 60; Set-Stub 'nvidia-smi' 'ok'
            Test-That (Wait-For { @(Get-Sets)[-1].rpm -lt 5000 } 130) 'a real reading of 60 C releases it'
            Stop-Loop $r
        }
        $env:PATH = $path0
    }

    if (-not $Part -or $Part -eq 'lhm') {
        # the real loop against a LibreHardwareMonitorLib.dll of our own (two GPUs, a board with two fan headers and two temps, all
        # read from scene.txt beside it) and the real functions against made-up GPUs: no hardware
        $lib = Join-Path $work 'lhm'; New-Item -ItemType Directory -Path $lib | Out-Null; $dll = Join-Path $lib 'LibreHardwareMonitorLib.dll'
        Add-Type -OutputAssembly $dll -TypeDefinition 'using System; using System.IO; using System.Collections.Generic; namespace LibreHardwareMonitor.Hardware {
            public static class W { public static string D = Path.GetDirectoryName(typeof(W).Assembly.Location);
                public static Dictionary<string, string> Read() { for (int i = 0; ; i++) try { var d = new Dictionary<string, string>(); foreach (var l in File.ReadAllLines(Path.Combine(D, "scene.txt"))) { int k = l.IndexOf((char)61); if (k > 0) d[l.Substring(0, k)] = l.Substring(k + 1); } return d; } catch { if (i > 50) throw; System.Threading.Thread.Sleep(10); } }
                public static void Log(string s) { File.AppendAllText(Path.Combine(D, "sets.txt"), s + "\n"); } }
            public class Ctl { public string Name, ControlMode = "Undefined"; public float SoftwareValue;
                public void SetSoftware(float v) { string b; if (W.Read().TryGetValue("bad", out b) && b == Name) throw new Exception("the board refused the write"); ControlMode = "Software"; SoftwareValue = v; W.Log(Name + "|" + (int)v); }
                public void SetDefault() { ControlMode = "Default"; W.Log(Name + "|default"); } }
            public class Sensor { public string Name, SensorType, Key; public int Index; public float? Value; public Ctl Control; }
            public class Hw { public string Name, HardwareType; public Sensor[] Sensors = new Sensor[0]; public Hw[] SubHardware = new Hw[0];
                public void Update() { var d = W.Read(); foreach (var s in Sensors) { string v; if (s.Key != null) s.Value = d.TryGetValue(s.Key, out v) && v != "-" ? (float?)float.Parse(v, System.Globalization.CultureInfo.InvariantCulture) : null; } } }
            public class Computer { public bool IsCpuEnabled { get; set; } public bool IsGpuEnabled { get; set; } public bool IsMotherboardEnabled { get; set; } public bool IsControllerEnabled { get; set; } public Hw[] Hardware;
                static Sensor S(string n, string t, string k, int i) { return new Sensor { Name = n, SensorType = t, Key = k, Index = i }; }
                static Sensor C(string n, int i) { return new Sensor { Name = n, SensorType = "Control", Index = i, Value = 40, Control = new Ctl { Name = n } }; }
                public void Open() { Hardware = new[] { new Hw { Name = "CPU", HardwareType = "Cpu", Sensors = new[] { S("CPU Package", "Temperature", "cpu", 0) } }, new Hw { Name = "Radeon", HardwareType = "GpuAmd", Sensors = new[] { S("GPU Core", "Temperature", "gpu0", 0) } },
                    new Hw { Name = "GeForce", HardwareType = "GpuNvidia", Sensors = new[] { S("GPU Core", "Temperature", "gpu1", 0) } },
                    new Hw { Name = "Board", HardwareType = "Motherboard", SubHardware = new[] { new Hw { Name = "Chip", HardwareType = "SuperIO", Sensors = new[] { S("Fan A", "Fan", "rpm", 0), S("Fan B", "Fan", "rpm", 1), C("Fan A", 0), C("Fan B", 1), S("VRM MOS", "Temperature", "vrm", 0), S("System", "Temperature", "sys", 1) } } } } };
                    foreach (var h in Hardware) { h.Update(); foreach (var x in h.SubHardware) x.Update(); } }
                public void Close() { } } }'
        $nvb = Join-Path $work 'nvb'; New-Item -ItemType Directory -Path $nvb | Out-Null
        Add-Type -OutputAssembly (Join-Path $nvb 'nvidia-smi.exe') -OutputType ConsoleApplication -TypeDefinition 'class P { static int Main() { System.Console.WriteLine(System.IO.File.ReadAllText(System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory, "nv.txt"))); return 0; } }'
        [System.IO.File]::WriteAllText((Join-Path $nvb 'nv.txt'), '50'); $env:PATH = $nvb + ';' + $path0
        function Set-Scene($r, [hashtable]$kv) {
            foreach ($k in $kv.Keys) { $r.scene[$k] = $kv[$k] }; $f = Join-Path $r.lib 'scene.txt'; $txt = (@($r.scene.Keys | ForEach-Object { '{0}={1}' -f $_, $r.scene[$_] }) -join "`n")
            for ($i = 0; $i -lt 50; $i++) { try { [System.IO.File]::WriteAllText($f, $txt); return } catch { Start-Sleep -Milliseconds 20 } }
        }
        function Get-Fan($r, [string]$n) { return @(Read-Lines (Join-Path $r.lib 'sets.txt') | Where-Object { $_ -like "$n|*" } | ForEach-Object { ($_ -split '\|')[1] }) }
        function Start-Board([string]$name, [hashtable]$scene, $src, [hashtable]$more = @{}) {
            $o = @{ backend = 'lhm'; ambientEnabled = $false; intervalSec = 1; verifyEveryLoops = 5; cpuSource = 'lhm'; hwinfoEnabled = $false; learning = $false
                headers = @(@('Fan A', 'Fan B') | ForEach-Object { @{ match = $_; role = 'case'; enabled = $true; source = @($src); curve = @(@(30, 30), @(80, 90)); minPct = 20; maxPct = 100; hysteresisC = 2; emaAlpha = 1; stepDownPct = 20 } }) }
            foreach ($k in $more.Keys) { $o[$k] = $more[$k] }
            $l2 = Join-Path $work ('lib-' + $name); New-Item -ItemType Directory -Path $l2 | Out-Null; Copy-Item -LiteralPath $dll -Destination $l2; $o.lhmDll = Join-Path $l2 'LibreHardwareMonitorLib.dll'
            $d = New-Case ('b-' + $name) $o; Copy-Item -LiteralPath $Script -Destination (Join-Path $d 'fan-curve.ps1')
            $r = @{ dir = $d; lib = $l2; scene = @{ rpm = 1000; cpu = 50; gpu0 = 45; gpu1 = 45; vrm = 35; sys = 40 } }; Set-Scene $r $scene
            $env:FANCURVE_TEST_MUTEX = 'fault-' + [guid]::NewGuid().ToString('N'); $env:FANCURVE_PAWNIO_STUB = 'installed'
            $r.p = Start-Hidden 'powershell.exe' @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $d 'fan-curve.ps1'), '-Config', (Join-Path $d 'fan-curve.json')) (Join-Path $d 'out.txt')
            if (-not (Wait-For { @(Get-Fan $r 'Fan B').Count -ge 1 } 60)) { $script:fails.Add("lhm ${name}: the loop did not start") }
            return $r
        }
        function Wait-Polls($r, [int]$n) { for ($i = 0; $i -lt $n; $i++) { $f = Join-Path $r.dir 'fan-status.json'; $t = [System.IO.File]::GetLastWriteTimeUtc($f); $null = Wait-For { [System.IO.File]::GetLastWriteTimeUtc($f) -ne $t } 15 } }
        function Stop-Board($r) { [System.IO.File]::WriteAllText((Join-Path $r.dir 'fan-curve.stop'), 'stop'); if (-not $r.p.WaitForExit(40000)) { $r.p.Kill(); $script:fails.Add('lhm: the loop did not stop') } }

        # (A) GPU A (Radeon) at 92 C, then not read; GPU B (GeForce) reads 50 C in LibreHardwareMonitor and in nvidia-smi
        $r = Start-Board 'gpus' @{} @('cpu', 'gpu'); Set-Scene $r @{ gpu0 = 92; gpu1 = 50 }; $on = Wait-For { @(Get-Fan $r 'Fan B')[-1] -eq '100' } 90
        Set-Scene $r @{ gpu0 = '-' }; Wait-Polls $r 7; $a = @(Get-Fan $r 'Fan A')[-1]; $b = @(Get-Fan $r 'Fan B')[-1]
        Test-That ($on -and $a -eq '100' -and $b -eq '100') "two GPUs: A 92 C, then gone, B and nvidia-smi at 50 C: full speed holds ($a%, $b%)"
        # A really reads 60 C: released. (B) A gone at 60 C, B fires at 92 C and then really reads 50 C: released, the fans at A's 60 C
        Set-Scene $r @{ gpu0 = 60 }; $rel = Wait-For { @(Get-Fan $r 'Fan B')[-1] -ne '100' } 90; Wait-Polls $r 6; $at60 = @(Get-Fan $r 'Fan B')[-1]
        Set-Scene $r @{ gpu0 = '-'; gpu1 = 92 }; $on = Wait-For { @(Get-Fan $r 'Fan B')[-1] -eq '100' } 90; Set-Scene $r @{ gpu1 = 50 }; $off = Wait-For { @(Get-Fan $r 'Fan B')[-1] -ne '100' } 90; Wait-Polls $r 6
        $b = @(Get-Fan $r 'Fan B')[-1]; $au = [System.IO.File]::ReadAllText((Join-Path $r.dir 'fan-auto.json')) | ConvertFrom-Json
        Test-That ($rel -and $on -and $off -and [int]$b -eq [int]$at60 -and -not $au.ceiling.active -and @($au.fans)[0].note -match 'GPU not read since .*last 60\.0 C') "two GPUs: A gone at 60 C, B fires at 92 C and really cools to 50 C: released, the fans at A's last temp (released $rel, fired $on, released $off; $b%, with A read $at60%; '$(@($au.fans)[0].note)')"
        Stop-Board $r

        # (F) the System sensor at 70 C is not read any more, the VRM one (35 C) is; then System is back at 50 C
        $r = Start-Board 'board' @{ sys = 70 } 'board'; Wait-Polls $r 3; $v0 = [int]@(Get-Fan $r 'Fan A')[-1]; Set-Scene $r @{ sys = '-' }; Wait-Polls $r 6; $v1 = [int]@(Get-Fan $r 'Fan A')[-1]; Set-Scene $r @{ sys = 50 }; Wait-Polls $r 12; $v2 = [int]@(Get-Fan $r 'Fan A')[-1]
        Test-That ($v0 -eq 78 -and $v1 -ge $v0 -and $v2 -lt $v0) "board sensor at 70 C gone, the next one reads 35 C: not slower ($v0% -> $v1%), a real 50 C slows it ($v2%)"
        Stop-Board $r

        # (C) Fan A refuses every write from the overheat on; then it takes them again
        $r = Start-Board 'refuses' @{} 'cpu'; Set-Scene $r @{ bad = 'Fan A'; cpu = 95 }; $on = Wait-For { @(Get-Fan $r 'Fan B')[-1] -eq '100' } 90; Wait-Polls $r 6; $b = @(Get-Fan $r 'Fan B')[-1]
        $st = [System.IO.File]::ReadAllText((Join-Path $r.dir 'fan-status.json')) | ConvertFrom-Json; $note = [string]@($st.headers | Where-Object { $_.name -eq 'Fan A' })[0].note
        Set-Scene $r @{ bad = '' }; $back = Wait-For { @(Get-Fan $r 'Fan A')[-1] -eq '100' } 90; $log = @(Read-Lines (Join-Path $r.dir 'fan-curve.log'))
        Test-That ($on -and $b -eq '100' -and $back -and $note -match 'refused the write.*tried again' -and @($log | Where-Object { $_ -match 'Fan A: error' }).Count -eq 1) "a header that refuses its write at 95 C: the other one at $b%, itself 100% at the next poll it takes one ($back; note '$note')"
        Stop-Board $r
        Test-That (@(Get-Fan $r 'Fan A')[-1] -eq 'default' -and @(Get-Fan $r 'Fan B')[-1] -eq 'default') 'on exit both are back at the board default'
        # one rpm for all (razerCli in the config turns per-header control off): each control on its own there too, also on the way out
        $r = Start-Board 'single' @{} 'cpu' @{ razerCli = 'none' }; Set-Scene $r @{ bad = 'Fan A'; cpu = 95 }; $on = Wait-For { @(Get-Fan $r 'Fan B')[-1] -eq '100' } 90; Wait-For { $false } 6 | Out-Null; $b = @(Get-Fan $r 'Fan B')[-1]; $one = -not (Test-Path (Join-Path $r.dir 'fan-status.json'))
        Test-That ($one -and $on -and $b -eq '100') "one curve for all fans, Fan A refuses at 95 C: Fan B at $b%"
        Stop-Board $r
        $env:PATH = $path0; $env:FANCURVE_PAWNIO_STUB = $null

        # two NVIDIA GPUs: nvidia-smi answers for the lost one only when it names a temp for each, then the hottest line counts
        $perr = $null; $ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
        & {
            foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -in @('Get-GpuTemp', 'Get-HungWait', 'Get-TempMap', 'Get-TempKey') }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
            function Write-Log($m) { }
            function Get-Command { return [pscustomobject]@{ Source = 'nvidia-smi.exe' } }   # never the PC's own
            function Invoke-Program { return @{ code = 0; out = $script:smi; err = '' } }
            function New-Gpu([string]$t, $v) { $g = [pscustomobject]@{ Name = $t; HardwareType = $t; Sensors = @([pscustomobject]@{ SensorType = 'Temperature'; Name = 'GPU Core'; Index = 0; Value = $v }) }; $g | Add-Member -MemberType ScriptMethod -Name Update -Value { }; return $g }
            $script:nvWaitMs = 5000; $script:nvHung = 0; $script:nvNextAt = [datetime]::MinValue; $script:nvBad = ''; $script:gpuSeenC = $null; $script:gpuCore = $null
            $script:gpuHw = @((New-Gpu 'GpuNvidia' 45), (New-Gpu 'GpuNvidia' 92)); $null = Get-GpuTemp; $script:gpuHw[1].Sensors[0].Value = $null; $got = @()
            foreach ($o in "45`r`n92`r`n", "45`r`n[N/A]`r`n", '45', "45`r`n60`r`n", '[N/A]') { $script:smi = $o; $v = Get-GpuTemp; $got += $(if ($null -eq $v) { '-' } else { $v }) }
            Test-That (($got -join ' ') -eq '92 - - 60 -') "two NVIDIA GPUs, the 92 C one gone from LibreHardwareMonitor: nvidia-smi's '45, 92', '45, [N/A]', '45', '45, 60', '[N/A]' give 92, none, none, 60, none (got $($got -join ' '))"
            # the only GPU, not read there: its nvidia-smi line is read as before; the temp keys of two GPUs never change places
            $script:gpuSeenC = $null; $script:gpuHw = @((New-Gpu 'GpuNvidia' $null)); $script:smi = '61'; $one = Get-GpuTemp
            $script:tempOf = $null; $script:simHdr = $null; $cpuHw = $null; $script:hdrBoardHw = @(); $script:gpuHw = @((New-Gpu 'GpuNvidia' 80), (New-Gpu 'GpuNvidia' 40)); $m1 = (Get-TempMap 50 80).map['gpu.gpucore']; $script:gpuHw[0].Sensors[0].Value = $null; $m2 = (Get-TempMap 50 $null).map['gpu.gpucore']
            Test-That ($one -eq 61 -and $m1 -eq 80 -and $null -eq $m2) "one GPU: nvidia-smi's $one C is read; gpu.gpucore stays with its GPU ($m1, then '$m2')"
        }
    }

    if (-not $Part -or $Part -eq 'restart') {
        $exe = $(if ($App) { $App } else { (Get-AppExe $root).FullName })
        $mods = Join-Path $work 'mods'; New-Item -ItemType Directory -Path (Join-Path $mods 'ScheduledTasks') | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $mods 'ScheduledTasks\ScheduledTasks.psm1'), @'
function Add-Row($s) { [IO.File]::AppendAllText((Join-Path $env:AFC_STUB 'log.txt'), "$PID-$([Diagnostics.Process]::GetCurrentProcess().StartTime.ToUniversalTime().Ticks) $s`n") }
function Set-Landed { $f = Join-Path $env:AFC_STUB 'lands'; if ((Test-Path $f) -and [DateTime]::Now.Ticks -ge [long][IO.File]::ReadAllText($f)) { [IO.File]::Delete($f); [IO.File]::WriteAllText((Join-Path $env:AFC_STUB 'state.txt'), 'Ready') } }
function Get-ScheduledTask { param($TaskName, $ErrorAction) $g = Join-Path $env:AFC_STUB 'slowget'; if (Test-Path $g) { $ms = [int][IO.File]::ReadAllText($g); [IO.File]::Delete($g); [Threading.Thread]::Sleep($ms) }; Set-Landed; [pscustomobject]@{ State = [IO.File]::ReadAllText((Join-Path $env:AFC_STUB 'state.txt')) } }
function Stop-ScheduledTask { param($TaskName) $s = Join-Path $env:AFC_STUB 'stoplate'; if (Test-Path $s) { [IO.File]::WriteAllText((Join-Path $env:AFC_STUB 'lands'), "$([DateTime]::Now.AddSeconds([int][IO.File]::ReadAllText($s)).Ticks)"); Add-Row 'stop'; return }; [IO.File]::WriteAllText((Join-Path $env:AFC_STUB 'state.txt'), 'Ready'); Add-Row 'stop'; if (Test-Path (Join-Path $env:AFC_STUB 'stophangs')) { [Threading.Thread]::Sleep(200000) } }
function Start-ScheduledTask { param($TaskName) Set-Landed; $f = Join-Path $env:AFC_STUB 'startfails'; if (Test-Path $f) { $n = [int][IO.File]::ReadAllText($f); if ($n -gt 0) { [IO.File]::WriteAllText($f, "$($n - 1)"); Add-Row 'start refused'; throw 'refused' } }; [IO.File]::WriteAllText((Join-Path $env:AFC_STUB 'state.txt'), 'Running'); Add-Row 'start' }
Export-ModuleMember -Function Get-ScheduledTask, Stop-ScheduledTask, Start-ScheduledTask
'@, $utf8)
        $env:PSModulePath = $mods + ';' + $modPath0
        $src = [string](& powershell.exe -NoProfile -NonInteractive -Command "'Get','Stop','Start' | ForEach-Object { (Get-Command `$_-ScheduledTask).Module.ModuleBase } | Select-Object -Unique")
        if (-not $exe) { $fails.Add('app: FanCurveApp.exe is not there and could not be built') }
        elseif ($src.Trim() -ne (Join-Path $mods 'ScheduledTasks')) { $fails.Add("restart: the stub cmdlets are not the ones found ($src): nothing run") }
        else {
            function New-Task([string]$name, [string]$state) { $d = Join-Path $work ('t-' + $name); New-Item -ItemType Directory -Path $d | Out-Null; [System.IO.File]::WriteAllText((Join-Path $d 'state.txt'), $state); return $d }
            function Get-Acts([string]$d) { return @(Read-Lines (Join-Path $d 'log.txt') | ForEach-Object { $_ -replace '^\S+ ', '' }) }
            function Get-Pids([string]$d) { return @(Read-Lines (Join-Path $d 'log.txt') | ForEach-Object { $_ -replace ' .*$', '' } | Select-Object -Unique) }
            $verbs = @{ cli = @('--task', 'restart'); running = @('--process-test', 'restart-if-running') }
            function Start-App([string]$d, [string]$verb) { $env:AFC_STUB = $d; $env:FANCURVE_TEST_MUTEX = 'fault-' + [guid]::NewGuid().ToString('N'); $v = $verbs[$verb]; if ($verb -eq 'running') { $v += $d }; return (Start-Hidden $exe $v (Join-Path $d 'out.txt')) }
            function Stop-App($p) { try { $p.Kill() } catch {}; $p.WaitForExit() }   # by force; one that ended by itself fails its check below
            # a Stop that never answers (it did stop the task), the app ended meanwhile: checked last, it takes 40 to 60 s
            $dh = New-Task 'stophangs' 'Running'; [System.IO.File]::WriteAllText((Join-Path $dh 'stophangs'), ''); $swh = [Diagnostics.Stopwatch]::StartNew(); $ph = Start-App $dh 'cli'
            $null = Wait-For { @(Get-Acts $dh).Count -ge 1 } 20; Stop-App $ph
            # three at once: Start refused 12 times; a Stop that takes effect 9 s later; Windows answers the first question after 23 s
            $many = @(foreach ($c in @('refused12', 'startfails', '12'), @('late', 'stoplate', '9'), @('slow', 'slowget', '23000')) { $d = New-Task $c[0] 'Running'; [System.IO.File]::WriteAllText((Join-Path $d $c[1]), $c[2]); @{ d = $d; p = (Start-App $d 'running') } })
            foreach ($x in $many) { $null = $x.p.WaitForExit(90000); $x.acts = (Get-Acts $x.d) -join ','; $x.state = [System.IO.File]::ReadAllText((Join-Path $x.d 'state.txt')); $x.out = [string](Get-Content (Join-Path $x.d 'out.txt') -Raw) }
            Test-That ($many[0].acts -eq ('stop,' + ('start refused,' * 12) + 'start') -and $many[0].state -eq 'Running') "restart: a Start refused 12 times is tried until it is taken ($($many[0].acts), $($many[0].state))"
            Test-That ($many[1].acts -eq 'stop,start' -and $many[1].state -eq 'Running' -and -not (Test-Path (Join-Path $many[1].d 'lands'))) "restart: a Stop that takes effect 9 s late: the Start comes after it, the task runs in the end ($($many[1].acts), $($many[1].state))"
            Test-That ($many[2].acts -eq '' -and $many[2].state -eq 'Running' -and $many[2].out -match 'took too long') "restart: Windows answers after 23 s: too late to stop it safely, the task is left running and the app says so ($($many[2].state), '$($many[2].out.Trim())')"
            foreach ($verb in 'cli', 'running') {
                $d = New-Task $verb 'Running'; $p = Start-App $d $verb
                # the old script still holds its lock, so the restart waits between Stop and Start: the app is ended there
                $lock = New-Object System.Threading.Mutex($false, ('Global\FanCurveTest-' + $env:FANCURVE_TEST_MUTEX))
                $stopped = Wait-For { @(Get-Acts $d) -contains 'stop' } 20; Stop-App $p; $mid = [System.IO.File]::ReadAllText((Join-Path $d 'state.txt'))
                Start-Sleep -Milliseconds 700; $lock.Dispose()
                $back = Wait-For { @(Get-Acts $d) -contains 'start' } 25
                Test-That ($stopped -and $mid -eq 'Ready' -and $back -and (Wait-For { @(Get-Pids $d | Where-Object { Test-Alive $_ }).Count -eq 0 } 10)) "restart ($verb): the app ended by force between Stop and Start: the task is started again, nothing left running (stopped $stopped, state then $mid, log $((Get-Acts $d) -join ', '))"
            }
            # the app stays: started once; a Start refused twice is tried again; a task that is off stays off
            $d = New-Task 'plain' 'Running'; $p = Start-App $d 'running'; $null = $p.WaitForExit(60000)
            Test-That (((Get-Acts $d) -join ',') -eq 'stop,start') "restart: stop, then start, once ($((Get-Acts $d) -join ', '))"
            $d = New-Task 'refused' 'Running'; [System.IO.File]::WriteAllText((Join-Path $d 'startfails'), '2'); $p = Start-App $d 'running'; $null = $p.WaitForExit(60000)
            Test-That (((Get-Acts $d) -join ',') -eq 'stop,start refused,start refused,start') "restart: a Start refused twice is tried again ($((Get-Acts $d) -join ', '))"
            foreach ($s in 'Ready', 'Disabled') {
                $d = New-Task ('off' + $s) $s; $p = Start-App $d 'running'; $null = $p.WaitForExit(60000)
                Test-That (@(Get-Acts $d).Count -eq 0 -and (Get-Content (Join-Path $d 'out.txt') -Raw) -match 'skipped') "restart: a task that is off ($s) stays off"
            }
            # turned off while a restart without its app is still under way: the turn off comes last
            $d = New-Task 'off-after' 'Running'; $p = Start-App $d 'cli'; $lock = New-Object System.Threading.Mutex($false, ('Global\FanCurveTest-' + $env:FANCURVE_TEST_MUTEX))
            $null = Wait-For { @(Get-Acts $d) -contains 'stop' } 20; Stop-App $p
            $p = Start-Hidden $exe @('--task', 'stop') (Join-Path $d 'out2.txt'); Start-Sleep -Milliseconds 1500; $lock.Dispose(); $null = $p.WaitForExit(90000)
            Test-That (((Get-Acts $d) -join ',') -eq 'stop,start,stop' -and [System.IO.File]::ReadAllText((Join-Path $d 'state.txt')) -eq 'Ready') "restart: turned off while it is still under way: off in the end ($((Get-Acts $d) -join ', '))"
            $null = Wait-For { @(Get-Pids $dh | Where-Object { Test-Alive $_ }).Count -eq 0 } (75 - $swh.Elapsed.TotalSeconds)
            Test-That (((Get-Acts $dh) -join ',') -eq 'stop,start' -and @(Get-Pids $dh | Where-Object { Test-Alive $_ }).Count -eq 0) "restart: a Stop that hangs: the task is started all the same and the program ends itself (log $((Get-Acts $dh) -join ', '), $($swh.Elapsed.TotalSeconds.ToString('N0')) s)"
        }
    }
}
finally {
    foreach ($p in $mine) { try { if (-not $p.HasExited) { $p.Kill() } } catch {} }
    # a stub or a restart still there: only the one that wrote the mark
    foreach ($f in @(Get-ChildItem -LiteralPath $work -Recurse -Include '*.starts', 'log.txt' -ErrorAction SilentlyContinue)) {
        foreach ($l in (Read-Lines $f.FullName)) { Stop-Marked ($l -split ' ')[$(if ($f.Name -eq 'log.txt') { 0 } else { 1 })] }
    }
    $env:PSModulePath = $modPath0; $env:PATH = $path0; $env:FANCURVE_TEST_MUTEX = $null; $env:AFC_STUB = $null
    Start-Sleep -Milliseconds 300; try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch {}
}
if ($fails.Count -gt 0) { Write-Output ('FAILED {0} of {1}:' -f $fails.Count, ($fails.Count + $passed)); $fails | ForEach-Object { Write-Output ('  - ' + $_) }; exit 1 }
Write-Output ('faults: {0} checks passed' -f $passed)
exit 0
