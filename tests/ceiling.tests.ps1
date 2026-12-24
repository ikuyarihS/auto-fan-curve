# v1.2.4 hard ceiling tests: one raw spike over the limit is ridden out, 2 polls in a row or the average at or over it fire
# the ceiling, and on release the fan drops straight back to its curve (the rpm or percent it would run without the
# ceiling, the same poll by poll as a run whose ceiling never fires) instead of ramping down from full speed. Both
# backends: the laptop single rpm curve (-SimTemps, the razer path) and the desktop per-header percent (-SimHeaders, the
# lhm path). fan-curve.ps1 on a temp folder copy: no hardware, no admin, never the live install. Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/ceiling.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
param([string]$Script = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if (-not $Script) { $Script = Join-Path $root 'fan-curve.ps1' }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-ceil-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
$env:FANCURVE_TEST_BATTERY = '0'
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
function Invoke-Script([string[]]$argv) {
    $so = Join-Path $work ([guid]::NewGuid().ToString('N') + '.out')
    $q = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"{0}"' -f $Script)) + @($argv | ForEach-Object { '"{0}"' -f $_ })
    $p = Start-Process -FilePath 'powershell.exe' -ArgumentList $q -RedirectStandardOutput $so -WindowStyle Hidden -PassThru; $null = $p.Handle
    if (-not $p.WaitForExit(90000)) { try { $p.Kill(); $p.WaitForExit(10000) | Out-Null } catch {}; $script:fails.Add('run timed out: ' + ($argv -join ' ')) }
    try { return [System.IO.File]::ReadAllText($so) } catch { return '' }
}
function New-Case([string]$name, [hashtable]$cfgOver = @{}) {
    $d = Join-Path $work $name; New-Item -ItemType Directory -Path $d | Out-Null
    $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
    foreach ($k in $cfgOver.Keys) { $c | Add-Member -NotePropertyName $k -NotePropertyValue $cfgOver[$k] -Force }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), ($c | ConvertTo-Json -Depth 10), $utf8)
    return $d
}
$noLearn = @(@{ poll = 0; json = @{ learning = $false } })
# the laptop: one -SimTemps run (learning off); per poll the CPU token and the rpm the poll sets or holds, the ceiling lines
function Invoke-Lap([string]$name, [string]$temps, [hashtable]$cfgOver = @{}) {
    $d = New-Case $name $cfgOver
    $sl = Join-Path $d 'load.json'; [System.IO.File]::WriteAllText($sl, (@{ load = @(); control = $noLearn } | ConvertTo-Json -Depth 8), $utf8)
    $out = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimTemps', $temps, '-SimLoad', $sl)
    # one line per poll under -SimTemps: "cpu=.. gpu=.. avg=.. -> N rpm" or "target=N unchanged"; a ceiling line comes
    # before the poll line of the poll it fires or releases on
    $polls = New-Object System.Collections.Generic.List[object]; $fire = -1; $rel = -1; $fireWhy = ''
    foreach ($ln in ($out -split "`r?`n")) {
        if ($ln -match ' ceiling: released') { if ($rel -lt 0) { $rel = $polls.Count }; continue }
        if ($ln -match ' ceiling: (.+?): every driven fan at full speed') { if ($fire -lt 0) { $fire = $polls.Count; $fireWhy = $Matches[1] }; continue }
        $m = [regex]::Match($ln, ' cpu=(\S*) gpu=\S* avg=\S+ (?:-> (\d+) rpm|target=(\d+) )[^|]*\| (.*)$')
        if ($m.Success) {
            $rp = $(if ($m.Groups[2].Success) { [int]$m.Groups[2].Value } else { [int]$m.Groups[3].Value })
            $rm = [regex]::Match($m.Groups[4].Value, 'ramp=(.*?) final=')
            $polls.Add([pscustomobject]@{ cpu = $m.Groups[1].Value; rpm = $rp; ramp = $rm.Groups[1].Value })
        }
    }
    $auto = $null; try { $auto = Get-Content -LiteralPath (Join-Path $d 'fan-auto.json') -Raw | ConvertFrom-Json } catch {}
    return @{ log = $out; polls = $polls; fire = $fire; rel = $rel; fireWhy = $fireWhy; auto = $auto }
}
# the desktop: one -SimHeaders run (the owner's radiator, case fan and pump; learning off); per poll the percent of each
# written header (the mock logs a set on a change only: carried forward, polls 3 s apart on the simulated clock)
function Invoke-Pc([string]$name, $cpuSeq, $gpuSeq = $null, [hashtable]$cfgOver = @{}) {
    $d = New-Case $name $cfgOver
    $t = @(for ($i = 0; $i -lt @($cpuSeq).Count; $i++) { [ordered]@{ cpu = @($cpuSeq)[$i]; gpu = $(if ($gpuSeq) { @($gpuSeq)[$i] } else { 50 }); board = 40 } })
    $f = [ordered]@{ headers = @(@{ name = 'System Fan #1'; rpm = @(1310) }, @{ name = 'System Fan #4 / Pump'; rpm = @(3190) }, @{ name = 'CPU Optional Fan'; rpm = @(1400) }); temps = $t; control = $noLearn }
    $fx = Join-Path $d 'fixture.json'; [System.IO.File]::WriteAllText($fx, ($f | ConvertTo-Json -Depth 10), $utf8)
    $out = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimHeaders', $fx)
    $n = @($cpuSeq).Count; $t0 = $null; $fire = -1; $rel = -1
    $pct = @{ 'CPU Optional Fan' = @($null) * $n; 'System Fan #1' = @($null) * $n }
    foreach ($ln in ($out -split "`r?`n")) {
        $m = [regex]::Match($ln, '^\S+ (\d\d:\d\d:\d\d) (.*)$'); if (-not $m.Success) { continue }
        $ts = [datetime]::ParseExact($m.Groups[1].Value, 'HH:mm:ss', $null); $tx = $m.Groups[2].Value
        $ms = [regex]::Match($tx, '^mock: set (CPU Optional Fan|System Fan #1) (\d+)%')
        if (-not $ms.Success -and $tx -notmatch '^ceiling: ') { continue }
        if ($null -eq $t0) { $t0 = $ts }
        $pi = [int][math]::Round(($ts - $t0).TotalSeconds / 3)
        if ($tx -match '^ceiling: released') { if ($rel -lt 0) { $rel = $pi } }
        elseif ($tx -match '^ceiling: ') { if ($fire -lt 0) { $fire = $pi } }
        elseif ($pi -lt $n) { for ($k = $pi; $k -lt $n; $k++) { $pct[$ms.Groups[1].Value][$k] = [int]$ms.Groups[2].Value } }
    }
    return @{ log = $out; pct = $pct; fire = $fire; rel = $rel }
}

try {
    # ---- the laptop (razer: one rpm curve 2600..5000) ----
    # 1 the owner's log (2026-12-17 11:25): CPU 67 C, one 3 s reading of 91 C, back to 68 C: no ceiling, the fan follows
    # the curve and never reaches maxRpm (1.2.3 fired here and ramped down from 5000 for about 3.5 min)
    $r = Invoke-Lap 'lap-spike' '67:53,67:53,67:53,67:53,91:54,68:53,62:50,62:50,62:50'
    $mx = ($r.polls | ForEach-Object { $_.rpm } | Measure-Object -Maximum).Maximum
    Test-That ($r.polls.Count -eq 9 -and $r.log -notmatch 'ceiling:' -and $mx -lt 5000) "lap-spike: one 91 C poll between 67 and 68 C fires no ceiling (polls $($r.polls.Count), max $mx rpm, ceiling lines $([regex]::Matches($r.log, 'ceiling:').Count))"
    # 2 a real overheat: 2 polls in a row at or over 85 C fire it on the second poll (6 s at 3 s polls): maxRpm
    $r = Invoke-Lap 'lap-two' '67,67,67,90,90,90,90'
    Test-That ($r.fire -eq 4 -and $r.fireWhy -eq 'CPU 90.0 C at or over 85 C for 2 polls in a row' -and $r.polls[4].rpm -eq 5000 -and $r.polls[4].ramp -eq 'ceiling' -and $r.polls[3].rpm -lt 5000) "lap-two: CPU 90 C on 2 polls in a row -> the ceiling on the second (poll $($r.fire), '$($r.fireWhy)'), 5000 rpm (rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    # exactly at the limit counts (at or over), the same as 1.2.3
    $r = Invoke-Lap 'lap-at' '60,85,85'
    Test-That ($r.fire -eq 2 -and $r.polls[2].rpm -eq 5000) "lap-at: CPU 85.0 C on 2 polls (the limit itself) fires it (poll $($r.fire))"
    # 3 the average: 84 C held, then one 96 C reading: the last 4 polls average 87 C, at or over 85 C: it fires at once
    $r = Invoke-Lap 'lap-avg' '84,84,84,84,96'
    Test-That ($r.fire -eq 4 -and $r.fireWhy -eq 'CPU average 87.0 C at or over 85 C' -and $r.polls[4].rpm -eq 5000) "lap-avg: average 87 C over avgSamples 4 fires on the spike poll (poll $($r.fire), '$($r.fireWhy)')"
    # 4 the GPU limit (87 C) the same way: one poll no, two polls yes
    $r1 = Invoke-Lap 'lap-gpu1' '60:50,60:50,60:50,60:50,60:95,60:50,60:50'
    $r2 = Invoke-Lap 'lap-gpu2' '60:50,60:50,60:90,60:90,60:90'
    Test-That ($r1.log -notmatch 'ceiling:' -and $r2.fire -eq 3 -and $r2.fireWhy -eq 'GPU 90.0 C at or over 87 C for 2 polls in a row' -and $r2.polls[3].rpm -eq 5000) "lap-gpu: one GPU 95 C poll no ceiling, GPU 90 C on 2 polls fires it (poll $($r2.fire), '$($r2.fireWhy)')"
    # 5 the sensor-loss rules are unchanged: no CPU temp for 2 polls after it was seen
    $r = Invoke-Lap 'lap-loss' '60:50,60:50,-:50,-:50'
    Test-That ($r.log -match 'ceiling: sensor loss: no CPU temp for 2 polls' -and $r.polls[-1].rpm -eq 5000) "lap-loss: no CPU temp on 2 polls still fires the ceiling"
    # 6 release: the fan drops straight back to the rpm it runs without the ceiling (the same run with hardCeilingC 95,
    # where the ceiling never fires), poll by poll from the release on; normal ramp-down from there (boost off and a slow
    # average so the curve stays well under maxRpm)
    $seq = '60,60,60,60,60,60,60,60,88,88,88,72,68,64,62,60,60,60,60,60,60,60,60,60,60,60'
    $lc = @{ boostEnabled = $false; avgSamples = 8 }
    $rc = Invoke-Lap 'lap-rel' $seq $lc
    $lc2 = @{ boostEnabled = $false; avgSamples = 8; hardCeilingC = 95 }
    $rn = Invoke-Lap 'lap-rel-off' $seq $lc2
    $ok = ($rc.polls.Count -eq 26 -and $rn.polls.Count -eq 26 -and $rc.fire -eq 9 -and $rc.rel -eq 11)
    $diff = @(); for ($i = [math]::Max(0, $rc.rel); $i -lt 26 -and $ok; $i++) { if ($rc.polls[$i].rpm -ne $rn.polls[$i].rpm) { $diff += $i } }
    $relRpm = $(if ($rc.rel -ge 0 -and $rc.rel -lt $rc.polls.Count) { $rc.polls[$rc.rel].rpm } else { -1 })
    Test-That ($ok -and $diff.Count -eq 0 -and $rc.polls[9].rpm -eq 5000 -and $rc.polls[10].rpm -eq 5000 -and $relRpm -lt 4500 -and $rc.polls[$rc.rel].ramp -match '^ceiling released: 5000 -> \d+') "lap-rel: fired on poll 9, released on poll 11 straight to $relRpm rpm, then poll by poll the rpm of the run without the ceiling (fire $($rc.fire), release $($rc.rel), differing polls $($diff -join ','); with $(($rc.polls | ForEach-Object { $_.rpm }) -join ','); without $(($rn.polls | ForEach-Object { $_.rpm }) -join ','))"
    # the ramp-down after the release is the normal one: a step of rampDownStep at a time, never below the curve
    $downs = @($rc.polls | Select-Object -Skip ($rc.rel + 1) | Where-Object { $_.ramp -match '^down' })
    Test-That ($downs.Count -ge 1 -and @($downs | Where-Object { $_.ramp -notmatch '^down -100$' }).Count -eq 0) "lap-rel: after the release only normal ramp-down steps of 100 rpm (got $(@($downs | ForEach-Object { $_.ramp }) -join '; '))"
    # 1.2.3 for contrast: the fan sat at 5000 on the release poll; now never maxRpm on the polls after the release
    Test-That (@($rc.polls | Select-Object -Skip $rc.rel | Where-Object { $_.rpm -eq 5000 }).Count -eq 0) 'lap-rel: no poll at maxRpm after the release'

    # ---- the desktop (lhm per-header percent) ----
    # 7 one CPU 88 C poll: no ceiling, no fan at 100%
    $r = Invoke-Pc 'pc-spike' @(60, 60, 60, 60, 88, 60, 60, 60)
    $mx = (@($r.pct['CPU Optional Fan'] + $r.pct['System Fan #1']) | Where-Object { $null -ne $_ } | Measure-Object -Maximum).Maximum
    Test-That ($r.log -notmatch 'ceiling:' -and $mx -lt 100 -and $mx -gt 0) "pc-spike: one 88 C poll fires no ceiling, no fan at 100% (max $mx%)"
    # 8 two polls in a row: the ceiling on the second, every driven fan at 100%; released at 70 C, each fan's percent is
    # poll by poll the one of the same run with hardCeilingC 95 (no easing down 2% a poll from 100%)
    $cs = @(60, 60, 60, 60, 88, 88, 88, 70, 66, 64, 62, 60, 60, 60, 60, 60, 60, 60)
    $rc = Invoke-Pc 'pc-rel' $cs
    $rn = Invoke-Pc 'pc-rel-off' $cs $null @{ hardCeilingC = 95 }
    $hd = @()
    foreach ($fn in 'CPU Optional Fan', 'System Fan #1') { for ($i = [math]::Max(0, $rc.rel); $i -lt $cs.Count; $i++) { if ($rc.pct[$fn][$i] -ne $rn.pct[$fn][$i]) { $hd += ('{0}@{1}' -f $fn, $i) } } }
    $radC = $rc.pct['CPU Optional Fan']; $radN = $rn.pct['CPU Optional Fan']
    Test-That ($rc.fire -eq 5 -and $radC[4] -lt 100 -and $radC[5] -eq 100 -and $radC[6] -eq 100 -and $rc.pct['System Fan #1'][5] -eq 100 -and $rc.rel -eq 7) "pc-rel: CPU 88 C on 2 polls -> 100% on the second (fire poll $($rc.fire), radiator $($radC -join ','))"
    Test-That ($rc.rel -eq 7 -and $hd.Count -eq 0 -and $radC[7] -lt 90 -and $rc.log -notmatch 'error') "pc-rel: released on poll 7 straight to $($radC[7])%, then poll by poll the run without the ceiling (differing $($hd -join ','); with $($radC -join ','); without $($radN -join ','))"
    # 9 the GPU limit per header: 2 polls at 90 C fire it, one does not
    $r1 = Invoke-Pc 'pc-gpu1' @(60, 60, 60, 60, 60, 60) @(50, 50, 50, 95, 50, 50)
    $r2 = Invoke-Pc 'pc-gpu2' @(60, 60, 60, 60, 60) @(50, 50, 90, 90, 90)
    Test-That ($r1.log -notmatch 'ceiling:' -and $r2.fire -eq 3 -and $r2.log -match 'ceiling: GPU 90\.0 C at or over 87 C for 2 polls in a row' -and $r2.pct['System Fan #1'][3] -eq 100) "pc-gpu: one GPU 95 C poll no ceiling; GPU 90 C on 2 polls -> 100% (fire poll $($r2.fire))"
    # 10 release after a sensor-loss ceiling (gate on 1.2.4 deb8a99): one poll with no CPU and no GPU temp fires the ceiling
    # ("sensor loss: no temperature"); on the next poll with temps it releases and the fan drops straight back to the rpm
    # of the same run with no lost poll (about 3000 rpm), never "hold" at 5000 then a ramp-down from maxRpm. The no-temp
    # poll has no "avg=" poll line: parsed polls 0..3 are before it, poll 4 is the release poll
    $rc = Invoke-Lap 'lap-loss-rel' '60:50,60:50,60:50,60:50,-:-,60:50,60:50,60:50,60:50,60:50,60:50,60:50,60:50'
    $rn = Invoke-Lap 'lap-loss-rel-off' '60:50,60:50,60:50,60:50,60:50,60:50,60:50,60:50,60:50,60:50,60:50,60:50'
    $diff = @(); for ($i = 4; $i -lt 12 -and $rc.polls.Count -eq 12 -and $rn.polls.Count -eq 12; $i++) { if ($rc.polls[$i].rpm -ne $rn.polls[$i].rpm) { $diff += $i } }
    $relRpm = $(if ($rc.polls.Count -gt 4) { $rc.polls[4].rpm } else { -1 })
    Test-That ($rc.polls.Count -eq 12 -and $rc.fireWhy -eq 'sensor loss: no temperature' -and $rc.log -match 'cpu=- gpu=- -> 5000 rpm' -and $rc.rel -eq 4 -and $relRpm -lt 4500 -and $relRpm -eq $rc.polls[3].rpm -and $rc.polls[4].ramp -match '^ceiling released: 5000 -> \d+' -and $diff.Count -eq 0 -and @($rc.polls | Select-Object -Skip 4 | Where-Object { $_.rpm -eq 5000 -or $_.ramp -match '^(hold|down)' }).Count -eq 0) "lap-loss-rel: no-temp poll fires the ceiling ('$($rc.fireWhy)'), release poll $($rc.rel) straight to $relRpm rpm, then the run without the lost poll (differing $($diff -join ','); with $(($rc.polls | ForEach-Object { '{0}({1})' -f $_.rpm, $_.ramp }) -join ','); without $(($rn.polls | ForEach-Object { $_.rpm }) -join ','))"
    # 11 a null reading neither counts as over the limit nor resets the run: 90, null, 90 fires on the second 90 (the 4-poll
    # average is 80 C there, under 85 C, so only the run can fire it); the same for the GPU limit
    $r = Invoke-Lap 'lap-null-run' '60:50,60:50,60:50,60:50,90:50,-:50,90:50,60:50'
    Test-That ($r.fire -eq 6 -and $r.fireWhy -eq 'CPU 90.0 C at or over 85 C for 2 polls in a row' -and $r.polls[6].rpm -eq 5000 -and $r.polls[5].rpm -lt 5000) "lap-null-run: CPU 90, null, 90 fires on the second 90 (poll $($r.fire), '$($r.fireWhy)', rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    $r = Invoke-Lap 'lap-null-gpu' '60:50,60:50,60:50,60:50,60:90,60:-,60:90,60:50'
    Test-That ($r.fire -eq 6 -and $r.fireWhy -eq 'GPU 90.0 C at or over 87 C for 2 polls in a row' -and $r.polls[6].rpm -eq 5000) "lap-null-gpu: GPU 90, null, 90 fires on the second 90 (poll $($r.fire), '$($r.fireWhy)')"
    # a null is not over: 90, null, then under the limit fires nothing
    $r = Invoke-Lap 'lap-null-not-over' '60:50,60:50,60:50,60:50,90:50,-:50,60:50,60:50'
    Test-That ($r.log -notmatch 'ceiling:' -and $r.polls.Count -eq 8) "lap-null-not-over: CPU 90, null, 60 fires no ceiling (ceiling lines $([regex]::Matches($r.log, 'ceiling:').Count))"
    # 12 the desktop twin of 10: one poll with no CPU and no GPU temp fires the ceiling (100%); on release each header drops
    # straight back to the percent of the same run with no lost poll, never easing down from its max
    $cs = @(60, 60, 60, 60, $null, 60, 60, 60, 60, 60, 60, 60)
    $gs = @(50, 50, 50, 50, $null, 50, 50, 50, 50, 50, 50, 50)
    $rc = Invoke-Pc 'pc-loss-rel' $cs $gs
    $rn = Invoke-Pc 'pc-loss-rel-off' @(60, 60, 60, 60, 60, 60, 60, 60, 60, 60, 60, 60) $null
    $hd = @()
    foreach ($fn in 'CPU Optional Fan', 'System Fan #1') { for ($i = 5; $i -lt $cs.Count; $i++) { if ($rc.pct[$fn][$i] -ne $rn.pct[$fn][$i]) { $hd += ('{0}@{1}' -f $fn, $i) } } }
    $radC = $rc.pct['CPU Optional Fan']
    Test-That ($rc.fire -eq 4 -and $radC[4] -eq 100 -and $rc.rel -eq 5 -and $radC[5] -lt 90 -and $hd.Count -eq 0) "pc-loss-rel: no-temp poll -> 100% (fire poll $($rc.fire)), released on poll $($rc.rel) straight to $($radC[5])%, then the run without the lost poll (differing $($hd -join ','); with $($radC -join ','); without $($rn.pct['CPU Optional Fan'] -join ','))"
    # 13 the desktop twin of 11: CPU 88, null, 88 fires on the second 88
    $r = Invoke-Pc 'pc-null-run' @(60, 60, 60, 60, 88, $null, 88, 60)
    Test-That ($r.fire -eq 6 -and $r.log -match 'ceiling: CPU 88\.0 C at or over 85 C for 2 polls in a row' -and $r.pct['System Fan #1'][6] -eq 100) "pc-null-run: CPU 88, null, 88 fires on the second 88 (fire poll $($r.fire))"
    # 14 one null reading while a real overheat holds the ceiling (gate on round 2): the null counts as the sensor's last
    # real reading of the episode, not as under the release line, so full speed holds through it (1.2.3 held 5000 there)
    $lapSeq = '60:50,60:50,60:50,60:50,86:50,86:50,-:50,86:50,86:50,86:50,-:50,86:50,86:50'
    $r = Invoke-Lap 'lap-null-hold' $lapSeq
    $low = @($r.polls | Select-Object -Skip 5 | Where-Object { $_.rpm -ne 5000 })
    Test-That ($r.polls.Count -eq 13 -and $r.fire -eq 5 -and $r.rel -lt 0 -and $low.Count -eq 0 -and $r.log -notmatch 'ceiling: released') "lap-null-hold: CPU 86 C held with 2 null polls keeps 5000 rpm from poll 5 on, no release (fire $($r.fire), release $($r.rel), rpm $(($r.polls | ForEach-Object { '{0}({1})' -f $_.rpm, $_.ramp }) -join ','))"
    $r = Invoke-Lap 'lap-null-hold-gpu' '60:50,60:50,60:50,60:50,60:90,60:90,60:-,60:90,60:90'
    $low = @($r.polls | Select-Object -Skip 5 | Where-Object { $_.rpm -ne 5000 })
    Test-That ($r.polls.Count -eq 9 -and $r.fire -eq 5 -and $r.rel -lt 0 -and $low.Count -eq 0) "lap-null-hold-gpu: GPU 90 C held with a null poll keeps 5000 rpm, no release (fire $($r.fire), release $($r.rel), rpm $(($r.polls | ForEach-Object { '{0}({1})' -f $_.rpm, $_.ramp }) -join ','))"
    # the null does not stick: a real reading under the release line after it still releases (86, 86, null, 60)
    # v1.2.5: the release is the one of the run that read the CPU on that poll too, never slower
    $r = Invoke-Lap 'lap-null-then-low' '60:50,60:50,60:50,60:50,86:50,86:50,-:50,60:50,60:50'; $rr = Invoke-Lap 'lap-null-then-low-read' '60:50,60:50,60:50,60:50,86:50,86:50,86:50,60:50,60:50'
    Test-That ($r.fire -eq 5 -and $r.rel -eq 7 -and $r.polls[6].rpm -eq 5000 -and $r.polls[7].ramp -ne 'ceiling' -and $r.polls.Count -eq $rr.polls.Count -and $rr.rel -eq 7 -and @(for ($i = 0; $i -lt $r.polls.Count; $i++) { if ($r.polls[$i].rpm -lt $rr.polls[$i].rpm) { $i } }).Count -eq 0) "lap-null-then-low: CPU 86, 86, null, 60 holds through the null and releases on the 60, no slower than with the CPU read there (fire $($r.fire), release $($r.rel), rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','), read $(($rr.polls | ForEach-Object { $_.rpm }) -join ','))"
    # a GPU never read (always null) does not block the release: CPU 90 C twice, then 60 C releases
    $r = Invoke-Lap 'lap-gpu-never' '60:-,60:-,60:-,60:-,90:-,90:-,60:-,60:-,60:-'
    Test-That ($r.fire -eq 5 -and $r.rel -eq 6 -and $r.polls[6].rpm -lt 5000 -and $r.polls[6].ramp -match '^ceiling released: 5000 -> \d+') "lap-gpu-never: no GPU temp ever, the ceiling fired by the CPU still releases (fire $($r.fire), release $($r.rel), rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    # 15 the desktop twins of 14: every driven header stays at 100% through the null polls, no release
    $cs = @(60, 60, 60, 60, 86, 86, $null, 86, 86, 86, $null, 86, 86)
    $r = Invoke-Pc 'pc-null-hold' $cs
    $low = @(); foreach ($fn in 'CPU Optional Fan', 'System Fan #1') { for ($i = 5; $i -lt $cs.Count; $i++) { if ($r.pct[$fn][$i] -ne 100) { $low += ('{0}@{1}={2}' -f $fn, $i, $r.pct[$fn][$i]) } } }
    Test-That ($r.fire -eq 5 -and $r.rel -lt 0 -and $low.Count -eq 0 -and $r.log -notmatch 'ceiling: released') "pc-null-hold: CPU 86 C held with 2 null polls keeps every header at 100%, no release (fire $($r.fire), release $($r.rel), under 100: $($low -join ','); System Fan #1 $($r.pct['System Fan #1'] -join ','))"
    $cs = @(60, 60, 60, 60, 60, 60, 60, 60, 60)
    $r = Invoke-Pc 'pc-null-hold-gpu' $cs @(50, 50, 50, 50, 90, 90, $null, 90, 90)
    $low = @(); foreach ($fn in 'CPU Optional Fan', 'System Fan #1') { for ($i = 5; $i -lt $cs.Count; $i++) { if ($r.pct[$fn][$i] -ne 100) { $low += ('{0}@{1}={2}' -f $fn, $i, $r.pct[$fn][$i]) } } }
    Test-That ($r.fire -eq 5 -and $r.rel -lt 0 -and $low.Count -eq 0 -and $r.log -notmatch 'ceiling: released') "pc-null-hold-gpu: GPU 90 C held with a null poll keeps every header at 100%, no release (fire $($r.fire), release $($r.rel), under 100: $($low -join ','))"
    # 16 a temp lost for good while the ceiling holds (gate on round 3): only one poll with no reading counts as the last
    # reading; with no GPU reading for 2 polls in a row a GPU that never was at its limit does not hold the ceiling
    $r = Invoke-Lap 'lap-gpu-lost' ('60:50,60:50,60:50,60:50,86:84,86:84' + (',50:-' * 6))
    Test-That ($r.fire -eq 5 -and $r.rel -eq 7 -and $r.polls[6].rpm -eq 5000 -and $r.polls[7].ramp -ne 'ceiling' -and $r.polls[-1].rpm -eq 4900) "lap-gpu-lost: CPU fires, GPU last 84 C then lost, CPU 50 C: held through the first lost poll, released on the second, then the curve at the GPU's last 84 C, 4900 rpm (v1.2.5; 1.2.4 slowed down for the CPU alone) (fire $($r.fire), release $($r.rel), rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    $r = Invoke-Lap 'lap-gpu-lost-fired' ('60:50,60:50,60:50,60:50,60:90,60:90' + (',50:-' * 6))
    Test-That ($r.fire -eq 5 -and $r.rel -lt 0 -and @($r.polls | Select-Object -Skip 5 | Where-Object { $_.rpm -ne 5000 }).Count -eq 0) "lap-gpu-lost-fired: GPU 90 C fires it, then the GPU is lost: it holds (v1.2.5; 1.2.4 released it) (fire $($r.fire), release $($r.rel), rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    Test-That ($r.auto.ceiling.active -eq $true -and $r.auto.ceiling.why -match '^no GPU temp since \d\d:\d\d:\d\d, last read 90\.0 C \(limit 87 C\): held until it reads under 82 C$' -and [regex]::Matches($r.log, 'ceiling: still on, no GPU temp since').Count -eq 1) "lap-gpu-lost-fired: fan-auto.json and the log (once) say why the fan is at full speed ('$($r.auto.ceiling.why)')"
    $cs = @(60, 60, 60, 60, 86, 86) + @(50) * 6; $gs = @(50, 50, 50, 50, 84, 84) + @($null) * 6
    $r = Invoke-Pc 'pc-gpu-lost' $cs $gs
    Test-That ($r.fire -eq 5 -and $r.rel -eq 7 -and $r.pct['System Fan #1'][6] -eq 100 -and $r.log -match 'ceiling: released') "pc-gpu-lost: CPU fires, GPU last 84 C then lost: released on the second lost poll (its fans go on at the GPU's last 84 C) (fire $($r.fire), release $($r.rel), System Fan #1 $($r.pct['System Fan #1'] -join ','))"
    # 17 v1.2.5: a temp that was over its limit holds the ceiling until a real reading of it is under the release line
    # GPU: the line is 82 C: 84 C read again still holds, 81 C releases; CPU readings under theirs all along change nothing
    $r = Invoke-Lap 'lap-gpu-back' '60:50,60:50,60:50,60:50,60:92,60:92,60:-,60:-,60:-,60:-,60:-,60:84,60:-,60:-,60:-,60:81,60:81'
    Test-That ($r.fire -eq 5 -and $r.rel -eq 15 -and @($r.polls[5..14] | Where-Object { $_.rpm -ne 5000 }).Count -eq 0) "lap-gpu-back: GPU 92 C, lost, 84 C, lost, 81 C: released on the 81 only (release $($r.rel), rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    # the CPU fired it, the GPU went over its limit while it held (one reading), then the GPU is lost and the CPU cools down
    $r = Invoke-Lap 'lap-gpu-second' '60:50,60:50,60:50,60:50,90:50,90:92,60:-,60:-,60:-,60:-,60:-,60:-'
    Test-That ($r.rel -lt 0 -and $r.polls[-1].rpm -eq 5000) "lap-gpu-second: a GPU read at 92 C while the CPU held the ceiling holds it once lost (release $($r.rel))"
    # one reading of 92 C, then lost before the second: the average fires it, and it holds
    $r = Invoke-Lap 'lap-gpu-one' ('60:50,60:50,60:92' + (',60:-' * 9))
    Test-That ($r.fire -ge 3 -and $r.fire -le 5 -and $r.rel -lt 0 -and $r.polls[-1].rpm -eq 5000) "lap-gpu-one: GPU 92 C once, then lost: fired by the average, held (fire $($r.fire), release $($r.rel))"
    # the CPU: 90 C, lost for good: held, and said in the log although the ceiling was on already; a real 60 C releases
    $r = Invoke-Lap 'lap-cpu-lost' '60:50,60:50,60:50,60:50,90:50,90:50,-:50,-:50,-:50,-:50,-:50,60:50,60:50'
    Test-That ($r.fire -eq 5 -and $r.rel -eq 11 -and @($r.polls[5..10] | Where-Object { $_.rpm -ne 5000 }).Count -eq 0 -and $r.log -match 'ceiling: still on, sensor loss: no CPU temp') "lap-cpu-lost: CPU 90 C, lost, 60 C: held until the 60, logged (release $($r.rel), rpm $(($r.polls | ForEach-Object { $_.rpm }) -join ','))"
    # both lost with the GPU over its limit; the CPU comes back cool: the GPU still holds it
    $r = Invoke-Lap 'lap-both-lost' '60:50,60:50,60:50,60:50,60:92,60:92,-:-,-:-,-:-,60:-,60:-,60:-,60:-,60:-,60:-'
    Test-That ($r.rel -lt 0 -and $r.polls[-1].rpm -eq 5000) "lap-both-lost: no temp at all, then only the CPU at 60 C again: the GPU last read at 92 C holds it (release $($r.rel))"
    $r = Invoke-Pc 'pc-gpu-lost-fired' (@(60) * 14) (@(50, 50, 50, 50, 92, 92) + @($null) * 6 + @(60, 60))
    Test-That ($r.fire -eq 5 -and $r.rel -eq 12 -and @(($r.pct['System Fan #1'][5..11] + $r.pct['CPU Optional Fan'][5..11]) | Where-Object { $_ -ne 100 }).Count -eq 0) "pc-gpu-lost-fired: per header the same: 100% until the GPU reads 60 C (release $($r.rel), System Fan #1 $($r.pct['System Fan #1'] -join ','))"
} finally {
    try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Stop } catch {}
}
if ($fails.Count -gt 0) { foreach ($f in $fails) { Write-Output "FAIL $f" }; Write-Output ("ceiling tests: {0} passed, {1} FAILED" -f $passed, $fails.Count); exit 1 }
Write-Output ("ceiling tests: {0} passed" -f $passed)
exit 0
