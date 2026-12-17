# Per-header control tests (v1.1.0): fan-curve.ps1 -SimHeaders with mocked board headers and temps, no hardware, no
# admin, nothing written outside a temp folder. Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/per-header.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$script = Join-Path $root 'fan-curve.ps1'
$fx = Join-Path $root 'tests\fixtures'
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-tests-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
# the battery mock (fan-curve.ps1 Test-Battery, the app's HasBattery): every run below is a desktop unless a case says
# laptop; the script and app runs inherit it
$env:FANCURVE_TEST_BATTERY = '0'
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
# one fan-curve.ps1 run, stdout returned; killed after 60 s (a script that ignores the sim switches would loop forever)
function Invoke-Script([string[]]$argv) {
    $so = Join-Path $work ([guid]::NewGuid().ToString('N') + '.out')
    $q = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"{0}"' -f $script)) + @($argv | ForEach-Object { '"{0}"' -f $_ })
    $p = Start-Process -FilePath 'powershell.exe' -ArgumentList $q -RedirectStandardOutput $so -WindowStyle Hidden -PassThru
    if (-not $p.WaitForExit(60000)) { try { $p.Kill(); $p.WaitForExit(10000) | Out-Null } catch {}; $script:fails.Add('run timed out: ' + ($argv -join ' ')) }
    try { return [System.IO.File]::ReadAllText($so) } catch { return '' }
}function Invoke-Sim([string]$name, [string]$fixture, [hashtable]$cfgOver = @{}, [string[]]$extra = @(), [string]$seedHw = '') {
    $d = Join-Path $work $name; New-Item -ItemType Directory -Path $d | Out-Null
    # a hardware.json left by an earlier run (the next start reads it)
    if ($seedHw) { Copy-Item -LiteralPath $seedHw -Destination (Join-Path $d 'hardware.json') }
    $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
    foreach ($k in $cfgOver.Keys) { $c | Add-Member -NotePropertyName $k -NotePropertyValue $cfgOver[$k] -Force }
    $cp = Join-Path $d 'fan-curve.json'
    [System.IO.File]::WriteAllText($cp, ($c | ConvertTo-Json -Depth 10), (New-Object System.Text.UTF8Encoding($false)))
    $cfgText0 = [System.IO.File]::ReadAllText($cp)
    $out = Invoke-Script (@('-Config', $cp, '-SimHeaders', (Join-Path $fx $fixture)) + $extra)
    $st = $null; $hw = $null; $cf = $null
    if (Test-Path (Join-Path $d 'fan-status.json')) { $st = Get-Content -LiteralPath (Join-Path $d 'fan-status.json') -Raw | ConvertFrom-Json }
    if (Test-Path (Join-Path $d 'hardware.json')) { try { $hw = Get-Content -LiteralPath (Join-Path $d 'hardware.json') -Raw | ConvertFrom-Json } catch { $hw = $null } }
    $cf = Get-Content -LiteralPath $cp -Raw | ConvertFrom-Json
    return @{ log = $out; status = $st; hw = $hw; cfg = $cf; dir = $d; cfgText0 = $cfgText0; cfgText1 = [System.IO.File]::ReadAllText($cp) }
}
function Get-Row($st, [string]$n) { return @($st.headers | Where-Object { $_.name -eq $n })[0] }
function Get-Sets([string]$log, [string]$n) { return @([regex]::Matches($log, ('mock: set ' + [regex]::Escape($n) + ' (\d+)%')) | ForEach-Object { [int]$_.Groups[1].Value }) }

try {
    # 1 this PC (ITE IT8689E): detection, generated config, pump and empty headers never written, restore on exit
    $r = Invoke-Sim 'pc' 'it8689e-idle-load.json'
    $g = @($r.cfg.headers)
    Test-That ($g.Count -eq 6) "pc: 6 headers generated into fan-curve.json (got $($g.Count))"
    $rad = $g | Where-Object { $_.match -eq 'CPU Optional Fan' }; $case = $g | Where-Object { $_.match -eq 'System Fan #1' }; $pump = $g | Where-Object { $_.match -eq 'System Fan #4 / Pump' }
    Test-That ($rad.role -eq 'radiator' -and (@($rad.source) -join ',') -eq 'cpu') "pc: CPU Optional Fan generated as radiator on cpu (got $($rad.role) $(@($rad.source) -join ','))"
    Test-That ($case.role -eq 'case' -and (@($case.source) -join ',') -eq 'gpu,board') "pc: System Fan #1 generated as case on gpu,board (got $($case.role) $(@($case.source) -join ','))"
    Test-That ($pump.role -eq 'pump' -and $pump.enabled -eq $false -and $null -eq $pump.curve) "pc: pump generated read-only (role pump, enabled false, no curve)"
    Test-That (@($g | Where-Object { $_.role -eq 'empty' }).Count -eq 3) 'pc: 3 empty headers (CPU Fan, System Fan #2, #3)'
    Test-That ([int]$rad.minPct -eq 35 -and [int]$rad.maxPct -eq 100) 'pc: radiator floor 35%, max 100%'
    foreach ($n in 'System Fan #4 / Pump', 'CPU Fan', 'System Fan #2', 'System Fan #3') { Test-That ((Get-Sets $r.log $n).Count -eq 0) "pc: $n never written" }
    Test-That ($r.log -notmatch 'mock: default System Fan #4') 'pc: the pump never gets SetDefault either'
    $radSets = Get-Sets $r.log 'CPU Optional Fan'
    Test-That ($radSets.Count -ge 2 -and $radSets[0] -eq 39) "pc: radiator first write 39% at CPU 65 C (curve 40@35 .. 70@40; got $($radSets -join ','))"
    # v1.2.0 hard ceiling (hardCeilingC, default 85 C): CPU 88 C runs every driven fan at 100%, whatever the curve;
    # released at 80 C (5 C under). v1.2.4: it fires on the second 88 C poll in a row (the first follows the curve, 44%),
    # and on release the fan drops straight back to its curve (51%, the percent it runs without the ceiling), then eases
    # down stepDownPct a poll as usual (1.2.3: 39,100,98,96, easing from 100%)
    Test-That (($radSets -join ',') -eq '39,44,100,51,49' -and $r.log -match 'ceiling: CPU 88\.0 C at or over 85 C for 2 polls in a row' -and $r.log -match 'ceiling: released') "pc: CPU 88 C on 2 polls -> radiator 100% on the second (hard ceiling 85 C), released at 60 C straight back to its curve 51%, then eases down 2% a poll (got $($radSets -join ','))"
    # with the ceiling raised past 88 C the 1.1 behaviour holds: the radiator ramps through the EMA, no jump to 100
    $rEma = Invoke-Sim 'pc-ema' 'it8689e-idle-load.json' @{ hardCeilingC = 95 }
    $emaSets = Get-Sets $rEma.log 'CPU Optional Fan'
    Test-That (($emaSets | Measure-Object -Maximum).Maximum -lt 100 -and ($emaSets | Measure-Object -Maximum).Maximum -gt 50 -and $rEma.log -notmatch 'ceiling:') "pc: hardCeilingC 95 -> radiator ramps on the 88 C polls through the EMA, not a jump to 100 (got $($emaSets -join ','))"
    Test-That ($r.log -match 'mock: default CPU Optional Fan' -and $r.log -match 'mock: default System Fan #1') 'pc: exit puts every written header back to the board default'
    $s = $r.status
    Test-That ($null -ne $s -and @($s.headers).Count -eq 6) 'pc: fan-status.json lists all 6 headers'
    $pr = Get-Row $s 'System Fan #4 / Pump'
    Test-That ($pr.role -eq 'pump' -and $pr.mode -eq 'read-only' -and [int]$pr.rpm -eq 3190 -and $null -eq $pr.pct) "pc: status pump row read-only with its rpm and no percent (got $($pr.mode) $($pr.rpm) $($pr.pct))"
    $rr = Get-Row $s 'CPU Optional Fan'
    Test-That ($rr.mode -eq 'software' -and $null -ne $rr.pct -and [double]$rr.sourceTemp -eq 60 -and $null -ne $rr.smoothTemp) 'pc: status radiator row: software, percent, source temp, smoothed temp'
    # v1.1.1: every driven row carries the curve's percent at its source temp and why the percent set differs (additive
    # keys, version stays 1): on the curve = no reason, off it = a reason in words naming both numbers; the pump has none
    $drv = @($s.headers | Where-Object { $null -ne $_.pct })
    $odd = @($drv | Where-Object { $null -eq $_.curvePct -or ($_.held -eq '' -and [int]$_.pct -ne [int]$_.curvePct) -or ($_.held -ne '' -and ([int]$_.pct -eq [int]$_.curvePct -or $_.heldWhy -notmatch (' ' + [int]$_.pct + '%.*curve says ' + [int]$_.curvePct + '%'))) })
    Test-That ([int]$s.version -eq 1 -and $drv.Count -eq 2 -and $odd.Count -eq 0) "pc: status rows carry curvePct, held and heldWhy that agree with pct (got $(($drv | ForEach-Object { '{0}: {1}% curve {2}% {3}: {4}' -f $_.name, $_.pct, $_.curvePct, $_.held, $_.heldWhy }) -join ' | '))"
    Test-That ([int]$rr.curvePct -eq 38) "pc: radiator curvePct is the curve at CPU 60 C (40@35 .. 70@40: 38%; got $($rr.curvePct))"
    Test-That ($pr.held -eq '' -and $pr.heldWhy -eq '' -and $null -eq $pr.curvePct) 'pc: the pump row has no curve value and no reason'
    # the curve the app draws per header: plain [temp, percent] pairs in fan-status.json (not PowerShell's {value, Count})
    $stRaw = [System.IO.File]::ReadAllText((Join-Path $r.dir 'fan-status.json'))
    Test-That ($stRaw -notmatch '"Count"' -and @($rr.curve).Count -eq 5 -and @($rr.curve[0]).Count -eq 2 -and [double]$rr.curve[0][0] -eq 40 -and [double]$rr.curve[3][1] -eq 70 -and [double]$rr.curve[4][0] -eq 90 -and [double]$rr.curve[4][1] -eq 100) "pc: status curve is plain [temp, percent] pairs (got $(($rr.curve | ConvertTo-Json -Compress)))"
    Test-That (@($s.temps | Where-Object { $_.key -eq 'board.vrmmos' }).Count -eq 1 -and @($s.temps | Where-Object { $_.key -eq 'cpu' }).Count -eq 1) 'pc: status temps list every temp (cpu, board.vrmmos)'
    Test-That ($null -ne $r.hw -and @($r.hw.headers | Where-Object { $_.role -eq 'pump' }).Count -eq 1) 'pc: hardware.json written with the pump detected'
    Test-That (-not (Test-Path (Join-Path $r.dir 'fan-curve.json.lock'))) 'pc: no config lock file left behind'
    # v1.1.1 cpuPowerW (the app's CPU power card): additive, null when no sensor gives it, the package watts at 0.1 when one does
    Test-That (@($r.status.PSObject.Properties.Name) -contains 'cpuPowerW' -and $null -eq $r.status.cpuPowerW -and [int]$r.status.version -eq 1) "pc: no CPU power sensor -> fan-status.json cpuPowerW null, version still 1 (got '$($r.status.cpuPowerW)')"
    $rpw = Invoke-Sim 'cpu-power' 'cpu-power.json'
    Test-That ($null -ne $rpw.status -and [double]$rpw.status.cpuPowerW -eq 79.8) "cpu power: fan-status.json cpuPowerW is the package watts rounded to 0.1 (79.84375 -> 79.8; got '$($rpw.status.cpuPowerW)')"

    # 1b v1.1.1 pumpFixedPct (opt in): the pc run's own headers with the pump at "pumpFixedPct": 100 write 100% every
    # change and put it back to the board default on exit; the same file with an unreadable hardware.json writes no
    # header at all (fail closed); the pc run above (no pumpFixedPct) never wrote the pump
    $pfHdr = @((ConvertTo-Json -InputObject @($r.cfg.headers) -Depth 10 | ConvertFrom-Json) | ForEach-Object { $_ }); ($pfHdr | Where-Object { $_.role -eq 'pump' }) | Add-Member -NotePropertyName pumpFixedPct -NotePropertyValue 100 -Force
    $rpf = Invoke-Sim 'pumpfixed' 'it8689e-idle-load.json' @{ headers = $pfHdr }
    $pfSets = Get-Sets $rpf.log 'System Fan #4 / Pump'; $pfRow = Get-Row $rpf.status 'System Fan #4 / Pump'
    Test-That ($pfSets.Count -ge 1 -and @($pfSets | Where-Object { $_ -ne 100 }).Count -eq 0 -and $rpf.log -match 'System Fan #4 / Pump -> 100% \(pump fixed, pumpFixedPct\)') "pumpFixedPct 100: the pump is written 100% and only 100% (got $($pfSets -join ','))"
    Test-That ($pfRow.mode -eq 'fixed' -and [int]$pfRow.pct -eq 100 -and [int]$pfRow.pumpFixedPct -eq 100 -and $pfRow.held -eq '') "pumpFixedPct 100: status pump row mode fixed at 100% (got $($pfRow.mode) $($pfRow.pct))"
    Test-That ($rpf.log -match 'mock: default System Fan #4 / Pump') 'pumpFixedPct 100: exit puts the pump back to the board default'
    $badHw = Join-Path $work 'bad-hardware.json'; [System.IO.File]::WriteAllText($badHw, '{ not json')
    $rpb = Invoke-Sim 'pumpfixed-badhw' 'it8689e-idle-load.json' @{ headers = $pfHdr } @() $badHw
    Test-That ($rpb.log -notmatch 'mock: set ' -and (Get-Row $rpb.status 'System Fan #4 / Pump').mode -eq 'read-only') 'pumpFixedPct 100 with hardware.json unreadable: nothing written, the pump stays read-only (fail closed)'
    # 1b2 v1.1.1 (gate note 6) -DryRun with pumpFixedPct: nothing written (the fixture's "dryRun": true runs the -DryRun
    # write path on the mocked controls), the status pump row says dry-run with what it would hold, never fixed
    $rpd = Invoke-Sim 'pumpfixed-dry' 'pump-dryrun.json' @{ headers = $pfHdr }
    $pdRow = Get-Row $rpd.status 'System Fan #4 / Pump'
    Test-That ($rpd.log -notmatch 'mock: set ' -and $rpd.log -notmatch 'mock: default ' -and $rpd.log -match 'dry-run: would set System Fan #4 / Pump 100%' -and $rpd.log -match 'System Fan #4 / Pump -> 100% \(pump fixed, pumpFixedPct\) \(dry-run, not written\)') "pumpFixedPct dry-run: nothing written, the would-set logged as dry-run (got $(([regex]::Matches($rpd.log, '(mock: \w+ [^\r\n]+|dry-run: [^\r\n]+)') | Select-Object -First 4 | ForEach-Object { $_.Value }) -join ' | '))"
    Test-That ($pdRow.mode -eq 'dry-run' -and [string]$pdRow.note -match '^pump: dry-run, would hold fixed 100% \(pumpFixedPct\); nothing written$' -and [int]$pdRow.pct -eq 100 -and $pdRow.held -eq '' -and (Get-Row $rpd.status 'CPU Optional Fan').mode -eq 'dry-run') "pumpFixedPct dry-run: status pump row mode dry-run, not fixed; the fans dry-run too (got $($pdRow.mode): $($pdRow.note))"
    # 1b3 v1.1.1 (gate note 7): an exit restore where one SetDefault fails says partly, with the header; a full one says back
    $rpp = Invoke-Sim 'restore-partial' 'restore-partial.json'
    Test-That ($rpp.log -match 'exit: fan headers partly back to the board default \(sim, per header\): 1 failed: CPU Optional Fan' -and $rpp.log -notmatch 'exit: fan headers back to the board default' -and $rpp.log -match 'mock: default System Fan #1') "partial exit restore: the exit line says partly and names the header (got $(([regex]::Matches($rpp.log, 'exit: [^\r\n]+') | ForEach-Object { $_.Value }) -join ' | '))"
    Test-That ($r.log -match 'exit: fan headers back to the board default \(sim, per header\)' -and $r.log -notmatch 'partly back') 'full exit restore: the exit line says back to the board default'
    # 1c v1.1.1 Turn off: the app's stop request (fan-curve.stop) before poll 3 ends the loop there, and the exit restore
    # puts every written header back to the board default; the request file is gone after
    $rst = Invoke-Sim 'stopreq' 'stop-request.json'
    $iStop = $rst.log.IndexOf('stop: Turn off asked the fan task to stop'); $iDef = $rst.log.IndexOf('mock: default CPU Optional Fan')
    Test-That ($iStop -ge 0 -and $iDef -gt $iStop -and $rst.log.IndexOf('mock: default System Fan #1') -gt $iStop -and (Get-Sets $rst.log 'CPU Optional Fan').Count -le 2 -and -not (Test-Path (Join-Path $rst.dir 'fan-curve.stop'))) "stop request: the loop ends at the request and the written headers go back to the board default (stop at $iStop, restore at $iDef)"

    # 2 a pump on a plainly named header: the rpm signature keeps it read-only, and an owner role "case" cannot unlock it
    $r2 = Invoke-Sim 'plainpump' 'plain-name-pump.json'
    Test-That ((Get-Sets $r2.log 'Fan 2').Count -eq 0) 'plain pump: Fan 2 (3150 rpm, others 1200) never written'
    Test-That ((Get-Row $r2.status 'Fan 2').role -eq 'pump') 'plain pump: status role pump'
    Test-That ((Get-Sets $r2.log 'Fan 3').Count -eq 0) 'plain pump: empty Fan 3 never written'
    Test-That ((Get-Sets $r2.log 'Fan 1').Count -ge 1) 'plain pump: Fan 1 is driven'
    $own = @(@{ match = 'Fan 2'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 20), @(90, 20)) }, @{ match = 'Fan 1'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 50), @(90, 50)) })
    $r3 = Invoke-Sim 'plainpump-own' 'plain-name-pump.json' @{ headers = $own }
    Test-That ((Get-Sets $r3.log 'Fan 2').Count -eq 0) 'plain pump: config role case does not unlock a pump signature'
    Test-That ((Get-Sets $r3.log 'Fan 1') -contains 50) 'plain pump: the config curve drives Fan 1 (50%)'
    Test-That (@($r3.cfg.headers).Count -eq 2) 'plain pump: an existing headers array is never overwritten by the generated one'

    # 3 pump guard (first write only after the rpm was seen below pumpRpmMin) and stall to max
    $r4 = Invoke-Sim 'guard' 'guard-stall.json'
    $a = [regex]::Matches($r4.log, 'mock: set Fan A') | Select-Object -First 1
    Test-That ((Get-Sets $r4.log 'Fan A').Count -ge 1) 'guard: Fan A written once it dropped to 1500 rpm'
    Test-That ($r4.log -notmatch '(?s)^.*mock: set Fan A.*poll 0') 'guard: (smoke)'
    $firstA = ($r4.log -split "`n" | Select-String -Pattern 'mock: set Fan A' | Select-Object -First 1).LineNumber
    $firstLow = ($r4.log -split "`n" | Select-String -Pattern 'cpu=60' | Select-Object -First 1).LineNumber
    Test-That ($firstA -gt 0 -and $firstLow -gt 0 -and $firstA -lt $firstLow -and ($r4.log -split "`n" | Select-String -Pattern 'cpu=80' | Measure-Object).Count -ge 2) 'guard: Fan A first written on the poll it reads 1500 rpm, not on the 2600 rpm polls'
    $aLines = @($r4.log -split "`n" | Select-String -Pattern 'cpu=80|mock: set Fan A' | ForEach-Object { $_.Line })
    Test-That ($aLines.Count -ge 2 -and $aLines[0] -match 'cpu=80' -and $aLines[1] -match 'cpu=80') 'guard: no write to Fan A during the two 2600 rpm polls'
    Test-That ((Get-Sets $r4.log 'Fan B').Count -eq 0 -and (Get-Row $r4.status 'Fan B').role -eq 'pump') 'guard: Fan B (2700 rpm while the others drop) latched as a pump, never written'
    $c = Get-Sets $r4.log 'Fan C'
    Test-That ($c.Count -ge 2 -and $c[-1] -eq 100) "guard: Fan C stalled (0 rpm while driven) goes to max 100% (got $($c -join ','))"

    # 4 hot reload: the config edited from outside while the script runs (as an LLM would) is applied, the pump stays read-only
    $r5 = Invoke-Sim 'reload' 'hot-reload.json'
    Test-That ($r5.log -match 'config: headers reloaded') 'reload: the edit was picked up without a restart'
    Test-That ((Get-Sets $r5.log 'CPU Optional Fan') -contains 80) 'reload: the radiator follows the edited curve (80%)'
    Test-That ($r5.log -match 'mock: default System Fan #1') 'reload: a header turned off goes back to the board default'
    Test-That ((Get-Sets $r5.log 'System Fan #4 / Pump').Count -eq 0) 'reload: the pump edited to role case is still never written'
    Test-That ((Get-Row $r5.status 'System Fan #1').mode -eq 'off') 'reload: status shows the header off'

    # 4b hot reload all or nothing: a bad curve point, a file that is not plain JSON (comment, trailing comma) and a
    # duplicate curve temp are each refused whole (the other header's edit in the same file is not applied either), the
    # last good headers keep running, and the next valid edit is applied
    $rb = Invoke-Sim 'reload-bad' 'reload-bad.json'
    $refused = @([regex]::Matches($rb.log, 'config: reload refused[^\r\n]*') | ForEach-Object { $_.Value })
    Test-That ($refused.Count -eq 3) "reload-bad: 3 refusals logged once each (got $($refused.Count))"
    Test-That (($refused -join "`n") -match 'point 2 is not \[temp, percent\]' -and ($refused -join "`n") -match 'must be above point 1') 'reload-bad: the bad point and the duplicate temp are named'
    Test-That (@([regex]::Matches($rb.log, 'config: headers reloaded')).Count -eq 1) 'reload-bad: only the valid edit (poll 5) is applied'
    $rbSets = Get-Sets $rb.log 'CPU Optional Fan'
    Test-That (($rbSets -contains 80) -and -not ($rbSets -contains 90) -and -not ($rbSets -contains 70)) "reload-bad: the radiator never runs a refused curve, then follows the valid one (got $($rbSets -join ','))"
    # System Fan #1 set ignore/off in the refused poll-2 file: turning a header off only tightens, so it applies at once
    $p2 = $rb.log.IndexOf('config: reload refused'); $d1 = $rb.log.IndexOf('mock: default System Fan #1')
    $p3 = $rb.log.IndexOf('sim: config headers edited before poll 3')
    Test-That ($p2 -gt 0 -and $d1 -gt $p2 -and $d1 -lt $p3) 'reload-bad: System Fan #1 off in a refused file goes back to the board at once (tightening applies)'
    Test-That ((Get-Sets $rb.log 'System Fan #1').Count -ge 1) 'reload-bad: System Fan #1 kept running on the last good headers'

    # 4b2 a refused reload still applies what only tightens protection (as the start path does with the same bytes):
    # Fan X named pump beside a bad Fan Y (duplicate temp; numeric role and falling curve) goes read-only at once and is
    # remembered in hardware.json, Fan Z set ignore/off goes to the board, a lower pumpRpmMin holds; Fan Y keeps its
    # last good curve
    $three = @(@{ match = 'Fan X'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 50), @(90, 50)) }, @{ match = 'Fan Y'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 40), @(90, 40)) }, @{ match = 'Fan Z'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 45), @(90, 45)) })
    foreach ($fxn in 'reload-bad-pump', 'reload-bad-tighten') {
        $rp = Invoke-Sim $fxn "$fxn.json" @{ headers = $three }
        $xr = Get-Row $rp.status 'Fan X'
        $xSets = @([regex]::Matches($rp.log, 'mock: set Fan X \d+%[^\n]*\n') | ForEach-Object { $_.Index })
        $refAt = $rp.log.IndexOf('config: reload refused')
        Test-That ($refAt -gt 0 -and $xr.role -eq 'pump' -and $xr.mode -eq 'read-only' -and @($xSets | Where-Object { $_ -gt $refAt }).Count -eq 0) "$fxn`: Fan X named pump in a refused file is read-only at once, never written after (got $($xr.role) $($xr.mode) $($xr.pct))"
        Test-That ((@($rp.hw.headers | Where-Object { $_.name -eq 'Fan X' })[0]).role -eq 'pump') "$fxn`: Fan X remembered as a pump in hardware.json"
        Test-That ((Get-Sets $rp.log 'Fan Y') -contains 40 -and -not ((Get-Sets $rp.log 'Fan Y') | Where-Object { $_ -ne 40 })) "$fxn`: Fan Y keeps its last good curve (40%)"
    }
    Test-That ((Get-Row $rp.status 'Fan Z').mode -eq 'off' -and $rp.log -match 'mock: default Fan Z' -and [double]$rp.status.pumpRpmMin -eq 1450) 'reload-bad-tighten: Fan Z ignore/off goes to the board, pumpRpmMin 1450 holds'

    # 4b3 the same, the pump named by id ("SIM/Fan X") in a second entry after a "Fan X" one: every matching entry counts
    $ri = Invoke-Sim 'reload-bad-idpump' 'reload-bad-idpump.json' @{ headers = $three }
    $xr = Get-Row $ri.status 'Fan X'; $refAt = $ri.log.IndexOf('config: reload refused')
    Test-That ($refAt -gt 0 -and $xr.role -eq 'pump' -and $xr.mode -eq 'read-only' -and @([regex]::Matches($ri.log, 'mock: set Fan X') | Where-Object { $_.Index -gt $refAt }).Count -eq 0) "idpump: Fan X named pump by id in a refused file is read-only at once (got $($xr.role) $($xr.mode))"
    # 4b4 refused bytes that set Fan Z ignore/off, then a valid file that turns it back on, then the same refused bytes
    # again: Fan Z goes back to the board both times
    $ra2 = Invoke-Sim 'reload-bad-again' 'reload-bad-again.json' @{ headers = $three }
    $zr = Get-Row $ra2.status 'Fan Z'; $p4 = $ra2.log.IndexOf('sim: config headers edited before poll 4')
    Test-That ($zr.mode -eq 'off' -and $p4 -gt 0 -and $ra2.log.IndexOf('mock: default Fan Z', $p4) -gt 0) "again: the second refused file turns Fan Z off again (got $($zr.role) $($zr.mode))"
    # 4b5 start with a null element (skipped, no entry) or a non-string role (that entry only runs defaults): the
    # other entries keep their own curves; the app's validator agrees (null valid, numeric role invalid)
    $rn = Invoke-Sim 'start-null' 'three-fans.json' @{ headers = @($three[0], $three[1], $three[2], $null) }
    Test-That ((Get-Sets $rn.log 'Fan X') -contains 50 -and (Get-Sets $rn.log 'Fan Z') -contains 45 -and $rn.log -notmatch 'headers not valid') "start-null: a null element is skipped, every header keeps its curve (X $((Get-Sets $rn.log 'Fan X') -join ','))"
    $rq = Invoke-Sim 'start-numrole' 'three-fans.json' @{ headers = @($three[0], @{ match = 'Fan Y'; role = 7 }, $three[2]) }
    Test-That ((Get-Sets $rq.log 'Fan X') -contains 50 -and (Get-Sets $rq.log 'Fan Z') -contains 45 -and $rq.log -match 'Fan Y: role must be a string') "start-numrole: only Fan Y falls back, X and Z keep their curves"

    # 4c a hot reload that loosens pump protection (pumpRpmMin up, fanRpmMax down) is held until the next start
    $rl2 = Invoke-Sim 'reload-loosen' 'reload-loosen.json'
    Test-That ((Get-Sets $rl2.log 'Fan A').Count -eq 0 -and (Get-Sets $rl2.log 'Fan B').Count -eq 0) 'loosen: Fan A/B (3000+ rpm, held by the pump guard) never written after pumpRpmMin is raised to 4000'
    Test-That ((Get-Sets $rl2.log 'Fan C').Count -ge 1) 'loosen: Fan C (1200 rpm) is driven (the run is live)'
    Test-That ($rl2.log -match 'pumpRpmMin 4000 is looser than 2500' -and $rl2.log -match 'fanRpmMax 1000 is looser than 1800') 'loosen: both looser limits logged as held'
    Test-That ([double]$rl2.status.pumpRpmMin -eq 2500 -and [double]$rl2.status.fanRpmMax -eq 1800) "loosen: status keeps 2500 / 1800 (got $($rl2.status.pumpRpmMin) / $($rl2.status.fanRpmMax))"

    # 4d a pump latched mid-run (guard run above: Fan B) is written to hardware.json as a pump, and on the next start it
    # stays read-only even below pumpRpmMin with a config role "case"; without that hardware.json the same start drives it
    Test-That ((@($r4.hw.headers | Where-Object { $_.name -eq 'Fan B' })[0]).role -eq 'pump') 'latch: hardware.json records Fan B (latched mid-run) as a pump'
    $ownB = @(@{ match = 'Fan A'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 50), @(90, 50)) }, @{ match = 'Fan B'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 40), @(90, 40)) })
    $rs1 = Invoke-Sim 'latch-restart' 'pump-latch-restart.json' @{ headers = $ownB } @() (Join-Path $r4.dir 'hardware.json')
    Test-That ((Get-Sets $rs1.log 'Fan B').Count -eq 0 -and (Get-Row $rs1.status 'Fan B').role -eq 'pump') 'latch: next start, Fan B at 2000 rpm with role case is still never written'
    Test-That ((Get-Sets $rs1.log 'Fan A') -contains 50) 'latch: next start drives Fan A'
    Test-That ((@($rs1.hw.headers | Where-Object { $_.name -eq 'Fan B' })[0]).role -eq 'pump') 'latch: the pump stays in hardware.json'
    $rs0 = Invoke-Sim 'latch-noseed' 'pump-latch-restart.json' @{ headers = $ownB }
    Test-That ((Get-Sets $rs0.log 'Fan B') -contains 40) 'latch: control: without the remembered pump that start would drive Fan B'

    # 5 backend none (monitor-only): headers read and shown, nothing written
    $r6 = Invoke-Sim 'none' 'it8689e-idle-load.json' @{ backend = 'none' }
    Test-That ($r6.log -notmatch 'mock: set') 'none: monitor-only writes no header'
    Test-That ((Get-Row $r6.status 'CPU Optional Fan').mode -eq 'monitor') 'none: status mode monitor'

    # 5b razer backend (Razer Blade laptops): per-header control stays off, the v1.0 single curve runs as before
    $r5 = Invoke-Sim 'razer' 'it8689e-idle-load.json' @{ backend = 'razer' }
    Test-That ($r5.log -match 'headers: off on the razer backend') 'razer: per-header off is logged'
    Test-That ($r5.log -notmatch 'mock: set' -and $r5.log -notmatch 'headers: \d+ detected') 'razer: no header detected or written'
    Test-That ($r5.log -match 'cpu=\S+ gpu=\S+ avg=') 'razer: the single curve still runs'
    Test-That ($null -eq $r5.cfg.headers -and -not (Test-Path (Join-Path $r5.dir 'fan-status.json'))) 'razer: no headers added to the config, no status file'
    # 5c a laptop or a Razer config on a backend other than razer (razer-cli stopped resolving, so the backend fell back
    # to lhm or none): per-header stays off, nothing is detected or written: the config keeps its bytes (no "headers"),
    # no hardware.json (a seeded one keeps its bytes), no fan-status.json; "perHeader": true overrides
    $seed = Join-Path $r.dir 'hardware.json'; $seedText = [System.IO.File]::ReadAllText($seed)
    $lapCases = @(
        @('battery', @{}, '1', 'a battery, Win32_Battery'),
        @('razercli', @{ razerCli = 'C:\no-such-dir\razer-cli.exe' }, '0', 'razerCli in the config'),
        @('razercli-empty-list', @{ razerCli = @() }, '0', 'razerCli in the config'),
        @('pid', @{ pid = '0x028b' }, '0', 'a Razer pid in the config'),
        @('pid-list-zero', @{ pid = @(0) }, '0', 'a Razer pid in the config'),
        @('pid-list-empty-string', @{ pid = @('') }, '0', 'a Razer pid in the config'),
        @('battery-perheader-string', @{ perHeader = 'true' }, '1', 'a battery, Win32_Battery'))
    foreach ($lc in $lapCases) {
        $env:FANCURVE_TEST_BATTERY = $lc[2]
        $rlap = Invoke-Sim ('laptop-' + $lc[0]) 'it8689e-idle-load.json' $lc[1]
        $env:FANCURVE_TEST_BATTERY = '0'
        $rlapHw = Join-Path $rlap.dir 'hardware.json'
        Test-That ($rlap.log -match ('headers: off on a laptop \(' + [regex]::Escape($lc[3]) + '\)')) "laptop $($lc[0]): per-header off is logged with its reason ($($lc[3]))"
        Test-That ($rlap.log -notmatch 'mock: set' -and $rlap.log -notmatch 'headers: \d+ detected') "laptop $($lc[0]): no header detected or written"
        Test-That ($rlap.log -match 'cpu=\S+ gpu=\S+ avg=') "laptop $($lc[0]): the single curve still runs"
        Test-That ($rlap.cfgText1 -ceq $rlap.cfgText0 -and $null -eq $rlap.cfg.headers) "laptop $($lc[0]): the config is not written (no headers key)"
        Test-That (-not (Test-Path $rlapHw) -and -not (Test-Path (Join-Path $rlap.dir 'fan-status.json'))) "laptop $($lc[0]): no hardware.json, no fan-status.json"
    }
    # a hardware.json left by a desktop run on a laptop: never rewritten
    $env:FANCURVE_TEST_BATTERY = '1'
    $rseed = Invoke-Sim 'laptop-seeded' 'it8689e-idle-load.json' @{} @() $seed
    $env:FANCURVE_TEST_BATTERY = '0'
    Test-That ([System.IO.File]::ReadAllText((Join-Path $rseed.dir 'hardware.json')) -ceq $seedText -and $rseed.cfgText1 -ceq $rseed.cfgText0) 'laptop seeded: an existing hardware.json and the config keep their bytes'
    # "perHeader": true: per-header control runs on a laptop and with Razer keys (on a backend other than razer)
    $env:FANCURVE_TEST_BATTERY = '1'
    $rov = Invoke-Sim 'laptop-override' 'it8689e-idle-load.json' @{ perHeader = $true; razerCli = 'C:\no-such-dir\razer-cli.exe' }
    $env:FANCURVE_TEST_BATTERY = '0'
    Test-That ($rov.log -match 'headers: 6 detected' -and (Get-Sets $rov.log 'CPU Optional Fan').Count -ge 1 -and @($rov.cfg.headers).Count -eq 6) 'laptop override: "perHeader": true runs per-header control (6 headers, the radiator driven)'
    # the razer backend stays off even with "perHeader": true (razer-cli drives the laptop's fans as one pair)
    $rrz = Invoke-Sim 'razer-override' 'it8689e-idle-load.json' @{ backend = 'razer'; perHeader = $true }
    Test-That ($rrz.log -match 'headers: off on the razer backend' -and $rrz.log -notmatch 'mock: set' -and $rrz.cfgText1 -ceq $rrz.cfgText0) 'razer: "perHeader": true does not turn per-header on for the razer backend'
    # 5d a header switched off with a non-bool enabled ("false", 0, "no") stays off: at start (the invalid entry keeps
    # only its role and an off switch) and on a hot reload (the refused file still turns it off)
    foreach ($ev in @('false', 0, 'no')) {
        $hs = @(@{ match = 'Fan X'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 20), @(90, 20)) },
            @{ match = 'Fan Z'; role = 'case'; enabled = $ev; source = 'cpu'; curve = @(@(30, 45), @(90, 45)) })
        $rnb = Invoke-Sim ('nonbool-' + $ev) 'three-fans.json' @{ headers = $hs }
        Test-That ((Get-Sets $rnb.log 'Fan Z').Count -eq 0 -and (Get-Row $rnb.status 'Fan Z').mode -eq 'off' -and (Get-Sets $rnb.log 'Fan X').Count -ge 1) "nonbool start: enabled $(ConvertTo-Json $ev -Compress) is off, never written (Fan X still driven)"
    }
    $good3 = @(@{ match = 'Fan X'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 20), @(90, 20)) },
        @{ match = 'Fan Y'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 30), @(90, 30)) },
        @{ match = 'Fan Z'; role = 'case'; enabled = $true; source = 'cpu'; curve = @(@(30, 45), @(90, 45)) })
    $rnr = Invoke-Sim 'nonbool-reload' 'reload-nonbool-off.json' @{ headers = $good3 }
    Test-That ((Get-Sets $rnr.log 'Fan Z') -contains 45 -and (Get-Row $rnr.status 'Fan Z').mode -eq 'off' -and $rnr.log -match 'mock: default Fan Z') 'nonbool reload: enabled 0 in a refused file turns Fan Z off (back to the board)'
    # 6 the legacy single-curve sim (no -SimHeaders) is unchanged: no header line, no status file
    $d7 = Join-Path $work 'legacy'; New-Item -ItemType Directory -Path $d7 | Out-Null
    Copy-Item (Join-Path $root 'fan-curve.example.json') (Join-Path $d7 'fan-curve.json')
    $o7 = Invoke-Script @('-Config', (Join-Path $d7 'fan-curve.json'), '-SimTemps', '60,66,74')
    Test-That ($o7 -match 'cpu=74' -and $o7 -notmatch 'headers:' -and -not (Test-Path (Join-Path $d7 'fan-status.json'))) 'legacy: -SimTemps run has no per-header output'

    # 7 pure functions, dot-sourced from the script's own text (one source)
    $txt = [System.IO.File]::ReadAllText($script)
    $a0 = $txt.IndexOf('# ---- per-header control (v1.1.0) ----'); $a1 = $txt.IndexOf('# ---- temps (LHM also gives the lhm backend its fan controls) ----')
    $lhmPumpRx = '(?i)pump|aio|liquid|coolant|cooler|water'; $cfg = [pscustomobject]@{}; $cfgDir = $work; $cfgPath = Join-Path $work 'x.json'
    # the slice runs the script's top-level learner start (Read-LearnFile logs a missing fan-learn.json since v1.2.2): a
    # no-op logger stands in for the script's Write-Log, which is defined outside the slice
    function Write-Log([string]$msg) { }
    . ([scriptblock]::Create($txt.Substring($a0, $a1 - $a0)))
    Test-That ((Get-PctOnCurve @(@(40, 35), @(70, 40), @(78, 65), @(85, 100)) 81.5) -eq 82.5) 'pure: curve interpolation 81.5 C -> 82.5%'
    Test-That ((Get-HeaderRole 'Fan 2' 3100 @(1200, 0)).role -eq 'pump') 'pure: rpm signature -> pump'
    Test-That ((Get-HeaderRole 'Fan 2' 3100 @(2200)).role -eq 'case') 'pure: fast fan beside a fast fan is not a pump'
    Test-That ((Get-HeaderRole 'Cooler header' 900 @(1000)).role -eq 'pump') 'pure: pump by name'
    $st = @{ ema = $null; pct = $null }; $hc = ConvertTo-HeaderSettings ([pscustomobject]@{ curve = @(@(40, 30), @(80, 100)); minPct = 30; maxPct = 100; hysteresisC = 5; emaAlpha = 1; stepDownPct = 2 }) 'case'
    $p1 = Step-HeaderPct $st 80 $hc; $p2 = Step-HeaderPct $st 78 $hc; $p3 = Step-HeaderPct $st 60 $hc
    Test-That ($p1 -eq 100 -and $p2 -eq 100 -and $p3 -eq 98) "pure: hysteresis holds 100% at 78 C (curve +5 C), then steps down 2% per poll (got $p1 $p2 $p3)"
    Test-That ((Step-HeaderPct @{ ema = $null; pct = $null } $null $hc) -eq 100) 'pure: no source temp -> max'
    # v1.1.1 the held reason (Get-HeaderHeld; fan-status.json curvePct, held, heldWhy): on the curve, a hysteresis hold,
    # easing down, the smoothed temp behind a jump, a stall, no source temp, no percent set
    $sh = @{ ema = $null; pct = $null }; $hh = ConvertTo-HeaderSettings ([pscustomobject]@{ curve = @(@(40, 30), @(80, 100)); minPct = 30; maxPct = 100; hysteresisC = 5; emaAlpha = 1; stepDownPct = 2 }) 'case'
    $q = Step-HeaderPct $sh 60 $hh; $w0 = Get-HeaderHeld $sh 60 $hh $q
    Test-That ($q -eq 65 -and $w0.curvePct -eq 65 -and $w0.held -eq '' -and $w0.heldWhy -eq '') "held: on the curve at 60 C (65%), no reason (got $q, curve $($w0.curvePct), '$($w0.held)')"
    $q = Step-HeaderPct $sh 80 $hh; $q = Step-HeaderPct $sh 78 $hh; $w1 = Get-HeaderHeld $sh 78 $hh $q
    Test-That ($q -eq 100 -and $w1.curvePct -eq 97 -and $w1.held -eq 'hysteresis' -and $w1.heldWhy -match '^held at 100%: hysteresis, curve says 97% \(on the way down the curve is read 5 .C higher\)$') "held: 78 C after 80 C holds 100% on hysteresis, curve says 97% (got $q, curve $($w1.curvePct), $($w1.held): $($w1.heldWhy))"
    $q = Step-HeaderPct $sh 60 $hh; $w2 = Get-HeaderHeld $sh 60 $hh $q
    Test-That ($q -eq 98 -and $w2.curvePct -eq 65 -and $w2.held -eq 'easing' -and $w2.heldWhy -eq 'easing down at 98%: 2% a poll at most, curve says 65%') "held: 60 C after the hold eases down 2% a poll, curve says 65% (got $q, $($w2.held): $($w2.heldWhy))"
    $ss = @{ ema = $null; pct = $null }; $hs = ConvertTo-HeaderSettings ([pscustomobject]@{ curve = @(@(40, 30), @(80, 100)); minPct = 30; maxPct = 100; hysteresisC = 5; emaAlpha = 0.3; stepDownPct = 2 }) 'case'
    $q = Step-HeaderPct $ss 60 $hs; $q = Step-HeaderPct $ss 80 $hs; $w3 = Get-HeaderHeld $ss 80 $hs $q
    Test-That ($q -eq 76 -and $w3.curvePct -eq 100 -and $w3.held -eq 'smoothing' -and $w3.heldWhy -match '^catching up at 76%: follows the smoothed temp 66\.0 .C, curve says 100% at 80\.0 .C$') "held: a jump 60 -> 80 C is followed through the smoothed temp, below the curve (got $q, $($w3.held): $($w3.heldWhy))"
    # v1.1.1 -RestoreAuto reads the task's own exit restore (Get-ExitRestored): newer than the last start = restored
    $ge0 = $txt.IndexOf('function Get-ExitRestored'); $ge1 = $txt.IndexOf("`n}", $ge0) + 2
    . ([scriptblock]::Create($txt.Substring($ge0, $ge1 - $ge0)))
    $logPath = Join-Path $work 'restore.log'
    [System.IO.File]::WriteAllText($logPath, "2026-12-11 10:00:00 start pid=1 cpuSource=lhm hwinfo=off`n2026-12-11 10:00:03 cpu=78.6 gpu=46.4 avg=71.0 -> 2800 rpm`n2026-12-11 10:00:05 stop: Turn off asked the fan task to stop`n2026-12-11 10:00:05 exit: fan headers back to the board default (lhm, per header)`n")
    $er1 = Get-ExitRestored
    [System.IO.File]::AppendAllText($logPath, "2026-12-11 10:05:00 start pid=2 cpuSource=lhm hwinfo=off`n2026-12-11 10:05:03 cpu=60.0 gpu=46.4 avg=60.0 -> 2400 rpm`n")
    $er2 = Get-ExitRestored
    Test-That ($er1.at -eq '2026-12-11 10:00:05' -and $er1.partial -eq $false -and $null -eq $er2) "pure: restore-auto sees the task's exit restore after its last start, not one before a newer start (got '$($er1.at)' '$er2')"
    # v1.1.1 (gate note 7): a partial exit restore (a SetDefault failed) reads as partial with the header names, never as done
    [System.IO.File]::AppendAllText($logPath, "2026-12-11 10:06:00 headers: CPU Optional Fan restore failed: refused`n2026-12-11 10:06:00 exit: fan headers partly back to the board default (lhm, per header): 1 failed: CPU Optional Fan`n")
    $er3 = Get-ExitRestored
    Test-That ($er3.partial -eq $true -and $er3.at -eq '2026-12-11 10:06:00' -and $er3.failed -eq 'CPU Optional Fan') "pure: restore-auto reads a partial exit restore as partial, with the header (got $($er3 | ConvertTo-Json -Compress))"
    # v1.1.1 pumpFixedPct rules (the app's validator holds the same): 60..100 whole, a pump only; 59 never reaches a pump
    $pfE = { param($v, $role) @(Get-HeaderErrors (@([pscustomobject]@{ match = 'P'; role = $role; pumpFixedPct = $v }))) }
    Test-That ((& $pfE 59 'pump').Count -eq 1 -and ((& $pfE 59 'pump') -join '') -match 'pumpFixedPct 59% is outside 60 to 100%' -and (& $pfE 60 'pump').Count -eq 0 -and (& $pfE 100 'pump').Count -eq 0 -and (& $pfE 75.5 'pump').Count -eq 1 -and (& $pfE 100 'case').Count -eq 1) 'pure: pumpFixedPct 59 refused, 60 and 100 valid, 75.5 refused, on a case header refused'
    Test-That ($null -eq (ConvertTo-HeaderSettings ([pscustomobject]@{ role = 'pump'; pumpFixedPct = 59 }) 'pump').pumpFixedPct -and (ConvertTo-HeaderSettings ([pscustomobject]@{ role = 'pump'; pumpFixedPct = 80 }) 'pump').pumpFixedPct -eq 80 -and $null -eq (ConvertTo-HeaderSettings ([pscustomobject]@{ role = 'pump' }) 'pump').pumpFixedPct) 'pure: a pump below 60% is never set (59 -> none), 80 kept, absent = never written'
    $sh.why = 'stalled'; $w4 = Get-HeaderHeld $sh 60 $hh 100
    $w5 = Get-HeaderHeld @{ ema = $null; pct = $null } $null $hh 100; $w6 = Get-HeaderHeld $sh 60 $hh $null
    Test-That ($w4.held -eq 'stalled' -and $w4.heldWhy -eq 'stalled at 0 rpm: run at max 100%, curve says 65%' -and $w5.held -eq 'no-temp' -and $null -eq $w5.curvePct -and $w5.heldWhy -eq 'no source temp: run at max 100%' -and $w6.held -eq '' -and $null -eq $w6.curvePct) "held: stall, no source temp and no percent set (got $($w4.heldWhy) | $($w5.heldWhy) | '$($w6.held)')"
    # duplicate curve temps: refused by the validator (same rule as the app), deduped deterministically if they get through
    $dup = '[{"match":"X","role":"case","curve":[[40,30],[40,50],[80,100]]}]' | ConvertFrom-Json
    Test-That (@(@(Get-HeaderErrors $dup) -match 'must be above point 1').Count -eq 1) 'pure: a duplicate curve temp is an error'
    $hd = ConvertTo-HeaderSettings $dup[0] 'case'
    Test-That ((@($hd.curve | ForEach-Object { '{0}@{1}' -f $_[1], $_[0] }) -join ',') -eq '50@40,100@80') "pure: a duplicate temp keeps the higher percent (got $(@($hd.curve | ForEach-Object { '{0}@{1}' -f $_[1], $_[0] }) -join ','))"
    Test-That (@(Get-HeaderErrors ('[{"match":"X","curve":[[40,30],[80]]},{"match":"Y","minPct":"a"},{"role":"case"}]' | ConvertFrom-Json)).Count -eq 3) 'pure: a short point, a non-number limit and a missing match are 3 errors'
    Test-That (@(Get-HeaderErrors ('[{"match":"X","role":"radiator","source":"cpu","curve":[[40,35],[70,40],[85,100]],"minPct":35,"maxPct":100,"emaAlpha":0.3,"hysteresisC":3,"stepDownPct":2}]' | ConvertFrom-Json)).Count -eq 0) 'pure: a valid header has no error'
    # Get-HeaderSkip with Test-Battery mocked: a failed battery query counts as a laptop; a desktop with no Razer key runs
    function Test-Battery { return $null }
    Test-That ((Get-HeaderSkip) -match 'battery check failed') "pure: a failed battery query keeps per-header off (got '$(Get-HeaderSkip)')"
    function Test-Battery { return $false }
    Test-That ((Get-HeaderSkip) -eq '') 'pure: a desktop (no battery, no Razer key) may run per-header'
    function Test-Battery { return $true }
    $cfg = [pscustomobject]@{ perHeader = $true }
    Test-That ((Get-HeaderSkip) -eq '') 'pure: "perHeader": true overrides a battery'
    $cfg = [pscustomobject]@{ perHeader = 1 }
    Test-That ((Get-HeaderSkip) -match 'battery') 'pure: only a JSON true overrides (perHeader 1 does not)'
    $cfg = [pscustomobject]@{}
    # 7b the write set stays inside the -RestoreAuto set (Test-LhmFanControl, sliced from the script: the same predicate)
    $tl0 = $txt.IndexOf('function Test-LhmFanControl'); $tl1 = $txt.IndexOf("`n}", $tl0) + 2
    . ([scriptblock]::Create($txt.Substring($tl0, $tl1 - $tl0)))
    $hwMb = [pscustomobject]@{ Name = 'ITE IT8689E'; HardwareType = 'SuperIO' }
    function Get-RestoreSet([string[]]$names) { return @($names | Where-Object { Test-LhmFanControl ([pscustomobject]@{ Name = $_ }) $hwMb }) }
    # lhmControls ["CPU Optional Fan"]: per-header writes only that header, and -RestoreAuto resets it
    $ra = Invoke-Sim 'allow' 'it8689e-idle-load.json' @{ lhmControls = @('CPU Optional Fan') }
    Test-That ((Get-Sets $ra.log 'CPU Optional Fan').Count -gt 0) 'allow: the allowed header is driven'
    Test-That ($ra.log -notmatch 'mock: set System Fan #1') 'allow: a header outside lhmControls is never written'
    Test-That ((Get-Row $ra.status 'System Fan #1').mode -eq 'off') 'allow: a header outside lhmControls shows mode off'
    $cfg = $ra.cfg; $script:hdrProfilePath = Join-Path $ra.dir 'hardware.json'; $Calibrate = $false
    $written = @([regex]::Matches($ra.log, 'mock: set (.+?) \d+%') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    $rs = Get-RestoreSet @($ra.hw.headers | ForEach-Object { [string]$_.name })
    Test-That (@($written | Where-Object { $rs -notcontains $_ }).Count -eq 0) "allow: every written header is in the -RestoreAuto set (written: $($written -join ', '); restore: $($rs -join ', '))"
    # a header at 0 rpm at start (hardware.json: empty) that the config names "case" is written once it spins, and
    # -RestoreAuto still resets it; -Calibrate still skips it
    $rl = Invoke-Sim 'late' 'allow-and-late.json' @{ headers = @(
            @{ match = 'CPU Fan'; role = 'radiator'; enabled = $true; source = @('cpu'); curve = @(@(40, 35), @(70, 40), @(85, 100)) },
            @{ match = 'System Fan #1'; role = 'case'; enabled = $true; source = @('gpu', 'board'); curve = @(@(35, 35), @(55, 40), @(75, 100)) },
            @{ match = 'System Fan #2'; role = 'case'; enabled = $true; source = @('gpu', 'board'); curve = @(@(35, 35), @(55, 40), @(75, 100)) }) }
    Test-That ((Get-Sets $rl.log 'System Fan #2').Count -gt 0) 'late: a header empty at start and named case is driven once it spins'
    Test-That ((@($rl.hw.headers | Where-Object { $_.name -eq 'System Fan #2' })[0]).role -eq 'empty') 'late: hardware.json recorded it empty at start'
    $cfg = $rl.cfg; $script:hdrProfilePath = Join-Path $rl.dir 'hardware.json'; $Calibrate = $false
    $written = @([regex]::Matches($rl.log, 'mock: set (.+?) \d+%') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    $rs = Get-RestoreSet @('CPU Fan', 'System Fan #1', 'System Fan #2')
    Test-That (@($written | Where-Object { $rs -notcontains $_ }).Count -eq 0) "late: every written header is in the -RestoreAuto set (written: $($written -join ', '); restore: $($rs -join ', '))"
    $Calibrate = $true
    Test-That ((Get-RestoreSet @('System Fan #2')).Count -eq 0) 'late: -Calibrate still skips a header hardware.json found empty'
    $Calibrate = $false; $cfg = [pscustomobject]@{}
    # 8 the app's validator (when the app is built): the generated headers pass, a falling curve and a bad role fail
    $exe = Get-ChildItem -Path (Join-Path $root 'app\bin') -Recurse -Filter 'FanCurveApp.exe' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($exe) {
        $vo = Join-Path $work 'v.out'
        $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--headers', 'validate', '--config', ('"{0}"' -f (Join-Path $r.dir 'fan-curve.json'))) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
        Test-That ($p.ExitCode -eq 0) "app: --headers validate passes the generated headers (exit $($p.ExitCode): $([System.IO.File]::ReadAllText($vo)))"
        $bad = Get-Content -LiteralPath (Join-Path $r.dir 'fan-curve.json') -Raw | ConvertFrom-Json
        $bad.headers = @(@{ match = 'X'; role = 'radiator'; curve = @(@(40, 60), @(60, 40)) }, @{ match = 'Y'; role = 'blower' })
        $bp = Join-Path $work 'bad.json'; [System.IO.File]::WriteAllText($bp, ($bad | ConvertTo-Json -Depth 10))
        $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--headers', 'validate', '--config', ('"{0}"' -f $bp)) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
        $vt = [System.IO.File]::ReadAllText($vo)
        Test-That ($p.ExitCode -eq 1 -and $vt -match 'must not go down' -and $vt -match 'blower') "app: --headers validate rejects a falling curve and an unknown role (exit $($p.ExitCode))"
        # plain JSON only: a comment and a trailing comma fail both validators (the script's ConvertFrom-Json refuses them)
        $cp2 = Join-Path $work 'comment.json'
        [System.IO.File]::WriteAllText($cp2, ((Get-Content -LiteralPath (Join-Path $r.dir 'fan-curve.json') -Raw) -replace '^\s*\{', "{`n    // tuned by hand`n").TrimEnd().TrimEnd('}').TrimEnd() + ",`n}`n")
        $psOk = $true; try { Get-Content -LiteralPath $cp2 -Raw | ConvertFrom-Json | Out-Null } catch { $psOk = $false }
        Test-That (-not $psOk) 'app: (the comment file is one the script cannot read)'
        foreach ($av in @(@('--headers', 'validate'), @('--validate'))) {
            $p = Start-Process -FilePath $exe.FullName -ArgumentList ($av + @('--config', ('"{0}"' -f $cp2))) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
            Test-That ($p.ExitCode -eq 1) "app: $($av -join ' ') rejects a config with a comment and a trailing comma (exit $($p.ExitCode): $([System.IO.File]::ReadAllText($vo)))"
        }
        $bad.headers = @(@{ match = 'X'; role = 'case'; curve = @(@(40, 30), @(40, 50), @(80, 100)) }, @{ match = 'Z'; role = 'case'; curve = @(@(40, 30), @(80)) })
        [System.IO.File]::WriteAllText($bp, ($bad | ConvertTo-Json -Depth 10))
        $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--headers', 'validate', '--config', ('"{0}"' -f $bp)) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
        $vt = [System.IO.File]::ReadAllText($vo)
        Test-That ($p.ExitCode -eq 1 -and $vt -match 'X: point 2: 40 C must be above point 1' -and $vt -match 'Z: point 2 is not \[temp, percent\]') "app: --headers validate rejects a duplicate temp and a short point (exit $($p.ExitCode): $vt)"
        # the window at 900 px, 100% and 150%, light and dark (pc run's config and status): Settings > Fans and the dashboard
        # cut no text and no control; the dashboard shows one curve per driven header with its source temp and hides the
        # legacy rpm chart and Fan card; temps read by friendly names, never a raw key
        $stp = Join-Path $r.dir 'fan-status.json'
        $sj = [System.IO.File]::ReadAllText($stp) -replace '"at":\s*"[^"]+"', ('"at": "' + (Get-Date).AddMinutes(30).ToString('yyyy-MM-ddTHH:mm:ss') + '"')
        $ix = $sj.LastIndexOf(']'); $sj = $sj.Substring(0, $ix) + ',{"key":"board.pciex16","name":"board.pciex16","value":40},{"key":"board.vsocmos","name":"board.vsocmos","value":42}' + $sj.Substring($ix)
        [System.IO.File]::WriteAllText($stp, $sj)
        foreach ($th in 'light', 'dark') { foreach ($sc in '100', '150') { foreach ($v in @(@('fans', @('--expand', '--section', 'fans')), @('dash', @()))) {
            $png = Join-Path $work ('{0}-{1}-{2}.png' -f $v[0], $th, $sc)
            $p = Start-Process -FilePath $exe.FullName -ArgumentList (@('--render', ('"{0}"' -f $png), '--config', ('"{0}"' -f (Join-Path $r.dir 'fan-curve.json')), '--theme', $th, '--width', '900', '--scale', $sc) + $v[1]) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
            $clipRaw = [System.IO.File]::ReadAllText($png + '.clip.json').Trim()
            Test-That ($p.ExitCode -eq 0 -and $clipRaw -eq '[]') "render $($v[0]) $th ${sc}%: nothing cut (exit $($p.ExitCode); $clipRaw)"
            if ($v[0] -eq 'dash') {
                $fr = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json
                Test-That ($fr.perHeader -and $fr.curvesShown -and -not $fr.legacyChartShown -and -not $fr.legacyFanShown) "render dash $th ${sc}%: per-header curves shown, legacy rpm chart and Fan card hidden"
                Test-That (@($fr.curves).Count -eq 2 -and ($fr.curves -join '|') -match 'CPU Optional Fan: Radiator, follows CPU' -and ($fr.curves -join '|') -match 'System Fan #1: Case fans, follows hotter of GPU and board') "render dash $th ${sc}%: one curve per driven header with its source (got $($fr.curves -join ' | '))"
                Test-That (($fr.temps -join '|') -match 'VRM MOS' -and ($fr.temps -join '|') -match 'PCIe x16' -and ($fr.temps -join '|') -match 'VSoC MOS' -and ($fr.temps -join '|') -notmatch 'board\.') "render dash $th ${sc}%: temps by friendly name (got $($fr.temps -join ' | '))"
            }
        } } }
        # validator parity with the script: a null element is no entry (valid), a non-string role, a non-bool enabled
        # and a non-object element are invalid
        foreach ($cs in @(@('null', (Join-Path $rn.dir 'fan-curve.json'), 0, 'headers 3, errors 0'), @('numrole', (Join-Path $rq.dir 'fan-curve.json'), 1, 'Fan Y: role must be a string'))) {
            $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--headers', 'validate', '--config', ('"{0}"' -f $cs[1])) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
            $vt = [System.IO.File]::ReadAllText($vo)
            Test-That ($p.ExitCode -eq $cs[2] -and $vt -match [regex]::Escape($cs[3])) "app: validate $($cs[0]) agrees with the script (exit $($p.ExitCode): $vt)"
        }
        $bad.headers = @(@{ match = 'X'; role = 'case'; enabled = 'yes' }, 5)
        [System.IO.File]::WriteAllText($bp, ($bad | ConvertTo-Json -Depth 10))
        $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--headers', 'validate', '--config', ('"{0}"' -f $bp)) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
        $vt = [System.IO.File]::ReadAllText($vo)
        Test-That ($p.ExitCode -eq 1 -and $vt -match 'enabled must be true or false' -and $vt -match 'header 2 is not a JSON object') "app: validate rejects a non-bool enabled and a non-object element (exit $($p.ExitCode): $vt)"
        $psE = @(Get-HeaderErrors ($bad.headers | ConvertTo-Json -Depth 10 | ConvertFrom-Json))
        Test-That (($psE -join '|') -match 'enabled must be true or false' -and ($psE -join '|') -match 'not a JSON object') "script: Get-HeaderErrors rejects the same two (got $($psE -join ' | '))"
        # no fan-status.json (a laptop, the razer backend): the legacy rpm chart and Fan card stay, the Fan cue is not cut
        $png = Join-Path $work 'legacy-dash.png'
        $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--render', ('"{0}"' -f $png), '--config', ('"{0}"' -f (Join-Path $d7 'fan-curve.json')), '--theme', 'light', '--width', '900', '--scale', '100', '--stats', '60,66,74,4700') -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
        $fr = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json
        Test-That ($p.ExitCode -eq 0 -and -not $fr.perHeader -and $fr.legacyChartShown -and $fr.legacyFanShown -and [System.IO.File]::ReadAllText($png + '.clip.json').Trim() -eq '[]') 'render legacy dash: rpm chart and Fan card shown, nothing cut'
        # one --render, its exit code; the receipts are read next to the png
        function Invoke-Render([string]$png, [string]$cfgFile, [string[]]$more) {
            $q = Start-Process -FilePath $exe.FullName -ArgumentList (@('--render', ('"{0}"' -f $png), '--config', ('"{0}"' -f $cfgFile)) + $more) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
            return $q.ExitCode
        }
        function Get-Shown([string]$png) { return @((Get-Content -LiteralPath ($png + '.contrast.json') -Raw | ConvertFrom-Json) | ForEach-Object { [string]$_.text }) }
        # v1.1.1 (gate B2) the pump view: --header lands Settings > Fans on the pump (without it, the first driven header);
        # held at a fixed 80% it shows the Pump speed switch, the Fixed (%) box and the warning, no curve rows, nothing cut,
        # at 1100 and 390 px; (gate note 4) every form field, Temp source too, starts on the one control column
        $pvd = Join-Path $work 'pumpview'; New-Item -ItemType Directory -Path $pvd | Out-Null
        Copy-Item -LiteralPath $stp -Destination (Join-Path $pvd 'fan-status.json'); Copy-Item -LiteralPath (Join-Path $r.dir 'hardware.json') -Destination $pvd
        $pvc = Get-Content -LiteralPath (Join-Path $r.dir 'fan-curve.json') -Raw | ConvertFrom-Json
        ($pvc.headers | Where-Object { $_.role -eq 'pump' }) | Add-Member -NotePropertyName pumpFixedPct -NotePropertyValue 80 -Force
        [System.IO.File]::WriteAllText((Join-Path $pvd 'fan-curve.json'), ($pvc | ConvertTo-Json -Depth 10))
        foreach ($pw in @(@('1100', 'dark', '100'), @('390', 'light', '150'))) {
            foreach ($hv in @(@('pump', @('--header', '"System Fan #4 / Pump"')), @('default', @()))) {
                $png = Join-Path $work ('pumpview-{0}-{1}.png' -f $hv[0], $pw[0])
                $rc = Invoke-Render $png (Join-Path $pvd 'fan-curve.json') (@('--theme', $pw[1], '--width', $pw[0], '--scale', $pw[2], '--expand', '--section', 'fans') + $hv[1])
                $sh = Get-Shown $png; $ff = @((Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json).fields)
                $clipRaw = [System.IO.File]::ReadAllText($png + '.clip.json').Trim()
                $xs = @($ff | ForEach-Object { [double]$_.x } | Sort-Object -Unique)
                if ($hv[0] -eq 'pump') {
                    Test-That ($rc -eq 0 -and $clipRaw -eq '[]' -and ($sh -contains 'Pump speed') -and ($sh -contains 'Hold at a fixed speed') -and ($sh -contains 'Fixed (%)') -and @($sh | Where-Object { $_ -match '^Only when the board.s own pump curve' }).Count -eq 1 -and ($sh -notcontains 'Temp source') -and ($sh -notcontains 'Min (%)') -and $xs.Count -eq 1) "pump view $($pw[0]) px $($pw[1]) $($pw[2])%: --header shows the pump's fixed-speed form on the control column, nothing cut (exit $rc; $clipRaw; fields $(@($ff | ForEach-Object { '{0}@{1}' -f $_.label, $_.x }) -join ', '))"
                } else {
                    Test-That ($rc -eq 0 -and ($sh -notcontains 'Pump speed') -and ($sh -contains 'Temp source')) "pump view $($pw[0]) px: without --header Settings > Fans opens on a driven header (exit $rc)"
                    Test-That ($xs.Count -eq 1 -and @($ff | Where-Object { $_.label -eq 'Temp source' }).Count -eq 1 -and @($ff).Count -ge 7) "fans form $($pw[0]) px: every field on one control column, Temp source too (got $(@($ff | ForEach-Object { '{0}@{1}' -f $_.label, $_.x }) -join ', '))"
                }
            }
        }
        # v1.1.1 (gate note 3) the Fan curves card with cells of unequal height (one cell's held reason line removed): no
        # empty band under the shorter cell (a uniform grid gave every row the tallest cell's height, about 80 px of blank)
        $uvd = Join-Path $work 'uneven'; New-Item -ItemType Directory -Path $uvd | Out-Null
        Copy-Item -LiteralPath (Join-Path $r.dir 'fan-curve.json'), (Join-Path $r.dir 'hardware.json') -Destination $uvd
        $uvs = Get-Content -LiteralPath $stp -Raw | ConvertFrom-Json
        foreach ($hh in @($uvs.headers | Where-Object { $_.name -eq 'CPU Optional Fan' })) { $hh | Add-Member -NotePropertyName heldWhy -NotePropertyValue $null -Force; $hh | Add-Member -NotePropertyName held -NotePropertyValue $null -Force }
        [System.IO.File]::WriteAllText((Join-Path $uvd 'fan-status.json'), ($uvs | ConvertTo-Json -Depth 10))
        foreach ($w in '390', '1100') {
            $png = Join-Path $work ('uneven-{0}.png' -f $w)
            $rc = Invoke-Render $png (Join-Path $uvd 'fan-curve.json') @('--theme', 'dark', '--width', $w, '--scale', '100')
            $fu = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json
            Test-That ($rc -eq 0 -and $fu.curvesShown -and @($fu.curves).Count -eq 2 -and [double]$fu.curvesSlack -eq 0) "fan curves $w px, cells of unequal height: no empty band under a cell (slack $($fu.curvesSlack) px, exit $rc)"
        }
        # v1.1.1 pumpFixedPct in the app's validator: 59 refused (same words as the script), 100 on the pump valid
        foreach ($pv in @(@(59, 1, 'pumpFixedPct 59% is outside 60 to 100%'), @(100, 0, 'errors 0'))) {
            $pc = Get-Content -LiteralPath (Join-Path $r.dir 'fan-curve.json') -Raw | ConvertFrom-Json
            ($pc.headers | Where-Object { $_.role -eq 'pump' }) | Add-Member -NotePropertyName pumpFixedPct -NotePropertyValue $pv[0] -Force
            $pp = Join-Path $work ('pump-' + $pv[0] + '.json'); [System.IO.File]::WriteAllText($pp, ($pc | ConvertTo-Json -Depth 10))
            $p = Start-Process -FilePath $exe.FullName -ArgumentList @('--headers', 'validate', '--config', ('"{0}"' -f $pp)) -RedirectStandardOutput $vo -Wait -PassThru -WindowStyle Hidden
            $vt = [System.IO.File]::ReadAllText($vo)
            Test-That ($p.ExitCode -eq $pv[1] -and $vt -match [regex]::Escape($pv[2])) "app: validate pumpFixedPct $($pv[0]) (exit $($p.ExitCode): $vt)"
        }
        # v1.1.1 one number formatter (Shown): raw sensor floats in the log (cpu=78.6250076293945) show as one decimal on
        # the gauges and in the shown log line; rpm whole; never the raw digits anywhere on the page
        $nd = Join-Path $work 'numbers'; New-Item -ItemType Directory -Path $nd | Out-Null
        Copy-Item -LiteralPath (Join-Path $root 'fan-curve.example.json') -Destination (Join-Path $nd 'fan-curve.json')
        [System.IO.File]::WriteAllText((Join-Path $nd 'fan-curve.log'), "2026-12-11 10:00:00 start pid=1 cpuSource=lhm hwinfo=off`n2026-12-11 10:00:03 cpu=78.6250076293945 gpu=46.35546875 avg=71.0 -> 2800 rpm fan=2812 curve=2800`n")
        # the fan task's status with a raw CPU package power (79.84375 W) and no headers (the single-curve dashboard stays)
        [System.IO.File]::WriteAllText((Join-Path $nd 'fan-status.json'), ('{"version":1,"at":"' + (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss') + '","backend":"lhm","dryRun":false,"headers":[],"temps":[{"key":"cpu","name":"CPU","value":78.6250076293945}],"cpuPowerW":79.84375}'))
        $png = Join-Path $nd 'dash.png'
        $rc = Invoke-Render $png (Join-Path $nd 'fan-curve.json') @('--theme', 'dark', '--width', '900', '--expand')
        $bst = @((Get-Content -LiteralPath ($png + '.bounds.json') -Raw | ConvertFrom-Json).stats); $all = [System.IO.File]::ReadAllText($png + '.alltext.txt')
        $sv = @{}; foreach ($b in $bst) { $sv[[string]$b.name] = [string]$b.text }
        Test-That ($rc -eq 0 -and $sv['CPU'] -eq '78.6 °C' -and $sv['GPU'] -eq '46.4 °C' -and $sv['CPU power'] -eq '80 W' -and -not $sv.ContainsKey('Avg') -and $sv['Fan'] -eq '2812 rpm' -and $all -match 'cpu=78\.6 gpu=46\.4 avg=71\.0' -and $all -notmatch '78\.625|46\.355|79\.84') "numbers: gauges and the shown log line at one decimal, no raw float on the page (got $($bst | ForEach-Object { $_.name + '=' + $_.text }))"
        # v1.1.1 temperature bands on the Temperatures card and the Fans rows: the gauges' function for CPU and GPU (the
        # same words as the gauge at the same scale), the SensorBands table for the rest; colour plus a word
        $png = Join-Path $work 'bands.png'
        $rc = Invoke-Render $png (Join-Path $r.dir 'fan-curve.json') @('--theme', 'dark', '--width', '900')
        $fr = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json; $bs = @((Get-Content -LiteralPath ($png + '.bounds.json') -Raw | ConvertFrom-Json).stats)
        $cpuCue = [string](@($bs | Where-Object { $_.name -eq 'CPU' })[0].cue) -replace '^(\w+).*', '$1'
        $tc = @($fr.temps); $noBand = @($tc | Where-Object { $_ -notmatch ', (Cool|Warm|Hot|At target)' })
        # v1.1.1 the CPU power card: its watt band and word at 79.84375 W (Busy, 45 to 100 W), and no card at all when the
        # status has no cpuPowerW (the pc sim: no power sensor), so the row re-flows without it
        $pwb = @((Get-Content -LiteralPath ((Join-Path $nd 'dash.png') + '.bounds.json') -Raw | ConvertFrom-Json).stats | Where-Object { $_.name -eq 'CPU power' })
        Test-That ($pwb.Count -eq 1 -and [string]$pwb[0].band -eq 'Warm' -and [string]$pwb[0].cue -eq 'Busy, 45 to 100 W') "cpu power card: 80 W in the warm band with its word (got $($pwb | ConvertTo-Json -Compress))"
        Test-That ($rc -eq 0 -and @($bs | Where-Object { $_.name -eq 'CPU power' -or $_.name -eq 'Avg' }).Count -eq 0) "cpu power card: hidden when the status has no cpuPowerW, no Avg card (got $(@($bs | ForEach-Object { $_.name }) -join ','))"
        Test-That ($rc -eq 0 -and $tc.Count -ge 4 -and $noBand.Count -eq 0 -and ($tc -join '|') -match 'VRM MOS 45\.0 °C, Cool, under 70\.0 °C' -and ($tc -join '|') -match 'Board 40\.0 °C, Cool, under 45\.0 °C') "bands: every Temperatures cell names its band (got $($tc -join ' | '))"
        $cpuCell = @($tc | Where-Object { $_ -match '^CPU \(fan source\)' })[0]
        $gs = (Get-Content -LiteralPath ($png + '.bounds.json') -Raw | ConvertFrom-Json)
        Test-That ($cpuCell -match ', (Cool|Warm|Hot), ' -and ($cpuCell -replace '^.*?°C, ', '') -match '^(Cool, under|Warm,|Hot,) ') "bands: the CPU cell reads on the gauge's own scale words (got $cpuCell; gauge cue $cpuCue)"
        $rowsTxt = @($fr.rows)
        Test-That (($rowsTxt -join '|') -match 'Radiator, CPU 60\.0 °C, (cool|warm|hot)' -and ($rowsTxt -join '|') -match 'Case fans, hotter of GPU and board 50\.0 °C, (cool|warm|hot)' -and ($rowsTxt -join '|') -match 'Pump, read only') "bands: the Fans rows name the source temp's band, the pump none (got $($rowsTxt -join ' | '))"
        # 8a v1.1.1 the Fan curves charts and the Settings > Fans chart are the Curve chart's drawing: each has the "now N °C"
        # label, the set label (with the curve value, merged, or short when narrow), every point number, the % and the
        # source (°C) axis titles; no two texts overlap and no label crosses the curve line or the "now" line. At 900, 620
        # and 360 px, Settings closed and open (the panel pushes or overlays the dashboard). The cell's words carry the
        # script's heldWhy as written (the app never re-derives the reason)
        $stj = Get-Content -LiteralPath $stp -Raw | ConvertFrom-Json
        $heldRows = @($stj.headers | Where-Object { $null -ne $_.pct -and $_.heldWhy })
        Test-That ($heldRows.Count -ge 1) "chart: the pc run has a header off its curve with a reason (got $($heldRows.Count))"
        function Test-SegSeg($p1, $p2, $p3, $p4) {
            $o = { param($p, $q, $s) ([double]$q[0] - [double]$p[0]) * ([double]$s[1] - [double]$p[1]) - ([double]$q[1] - [double]$p[1]) * ([double]$s[0] - [double]$p[0]) }
            $o1 = & $o $p1 $p2 $p3; $o2 = & $o $p1 $p2 $p4; $o3 = & $o $p3 $p4 $p1; $o4 = & $o $p3 $p4 $p2
            return ((($o1 -gt 0) -ne ($o2 -gt 0)) -and (($o3 -gt 0) -ne ($o4 -gt 0)))
        }
        function Test-SegBox($a, $b, $r) { for ($i = 0; $i -le 100; $i++) { $x = $a[0] + ($b[0] - $a[0]) * $i / 100; $y = $a[1] + ($b[1] - $a[1]) * $i / 100; if ($x -gt $r[0] -and $x -lt $r[0] + $r[2] -and $y -gt $r[1] -and $y -lt $r[1] + $r[3]) { return $true } }; return $false }
        foreach ($cc in @(@('dash', '1100', @()), @('dash', '900', @()), @('dash', '620', @()), @('dash', '390', @()), @('dash', '360', @()), @('set', '900', @('--expand', '--section', 'fans')), @('set', '360', @('--expand', '--section', 'fans')))) {
            $png = Join-Path $work ('chart-{0}-{1}.png' -f $cc[0], $cc[1])
            $env:FANCURVE_CHART_LAYOUT = $png + '.layout'
            $rc = Invoke-Render $png (Join-Path $r.dir 'fan-curve.json') (@('--theme', 'dark', '--width', $cc[1]) + $cc[2])
            Remove-Item Env:FANCURVE_CHART_LAYOUT
            $dumps = @(Get-ChildItem -LiteralPath $work -Filter ((Split-Path $png -Leaf) + '.layout.*.texts.json'))
            $want = $(if ($cc[0] -eq 'set') { 3 } else { 2 })
            Test-That ($rc -eq 0 -and $dumps.Count -eq $want) "chart $($cc[0]) $($cc[1]) px: $want per-header charts drawn (got $($dumps.Count), exit $rc)"
            foreach ($dp in $dumps) {
                $j = Get-Content -LiteralPath $dp.FullName -Raw | ConvertFrom-Json; $tx = @($j.texts); $nm = $dp.Name
                $words = @($tx | ForEach-Object { [string]$_.text })
                $nums = @(1..@($j.dots).Count | ForEach-Object { "$_" })
                $miss = @(); if (-not ($words -match '^now \d+\.\d .C$')) { $miss += 'now' }; if (-not ($words -match '\d+% set')) { $miss += 'set label' }
                if ($words -notcontains '%') { $miss += '% title' }; if (-not ($words -match '\(.C\)$')) { $miss += 'temp title' }
                foreach ($n in $nums) { if ($words -notcontains $n) { $miss += "point $n" } }
                $hits = @()
                for ($a = 0; $a -lt $tx.Count; $a++) { for ($b = $a + 1; $b -lt $tx.Count; $b++) { $p1 = $tx[$a].box; $p2 = $tx[$b].box
                    if ($p1[0] -lt $p2[0] + $p2[2] -and $p2[0] -lt $p1[0] + $p1[2] -and $p1[1] -lt $p2[1] + $p2[3] -and $p2[1] -lt $p1[1] + $p1[3]) { $hits += ('{0} x {1}' -f $tx[$a].text, $tx[$b].text) } } }
                foreach ($t in @($tx | Where-Object { [string]$_.text -notmatch '^\d+$' })) {
                    $ln = @($j.line); for ($i = 1; $i -lt $ln.Count; $i++) { if (Test-SegBox $ln[$i - 1] $ln[$i] $t.box) { $hits += ('{0} on the curve' -f $t.text); break } }
                    if ($null -ne $j.now -and (Test-SegBox @([double]$j.now, $j.plot[1]) @([double]$j.now, ($j.plot[1] + $j.plot[3])) $t.box)) { $hits += ('{0} on the now line' -f $t.text) }
                }
                Test-That ($miss.Count -eq 0 -and $hits.Count -eq 0) "chart $($cc[0]) $($cc[1]) px ${nm}: the main chart's parts, nothing overlaps (missing: $($miss -join ', '); overlaps: $($hits -join '; '); texts: $($words -join ' | '))"
                # v1.1.1 (gate notes 1, 2): the set label sits next to its own line (24 px or less from it, no leader); a
                # leader never crosses the curve (counted from 9 px out of its marker) and never runs up or down the now line
                $lj = Get-Content -LiteralPath ($dp.FullName -replace '\.texts\.json$', '') -Raw | ConvertFrom-Json; $lbad = @()
                foreach ($lb in @($lj.labels)) {
                    $b = $lb.box; $my = [double]$lb.my; $mx = [double]$lj.mx
                    if ([string]$lb.text -match '^\d+% set') { $vd = [math]::Max(0, [math]::Max([double]$b.y - $my, $my - ([double]$b.y + [double]$b.h))); if ($vd -gt 24 -or $lb.leader) { $lbad += ('{0}: {1:0} px off its line' -f $lb.text, $vd) } }
                    if ($lb.leader) {
                        $ex = [math]::Max([double]$b.x, [math]::Min([double]$b.x + [double]$b.w, $mx)); $ey = [math]::Max([double]$b.y, [math]::Min([double]$b.y + [double]$b.h, $my)); $dx = $ex - $mx; $dy = $ey - $my; $len = [math]::Sqrt($dx * $dx + $dy * $dy)
                        if ([math]::Abs($dx) -lt [math]::Max(4, [math]::Abs($dy) / 4)) { $lbad += ('{0}: leader along the now line' -f $lb.text) }
                        $sx = $mx + $dx * 9 / $len; $sy = $my + $dy * 9 / $len; $ln = @($j.line)
                        for ($i = 1; $i -lt $ln.Count; $i++) { if (Test-SegSeg @($sx, $sy) @($ex, $ey) $ln[$i - 1] $ln[$i]) { $lbad += ('{0}: leader crosses the curve' -f $lb.text); break } }
                    }
                }
                Test-That ($lbad.Count -eq 0 -and @($lj.labels).Count -ge 1) "chart $($cc[0]) $($cc[1]) px ${nm}: the set label next to its line, no leader on the curve or the now line (got $($lbad -join '; '); labels $(@($lj.labels | ForEach-Object { $_.text }) -join ' | '))"
                # v1.1.1 (design gate): the "now" label sits beside its own line (its near edge 8 px or less from it), never slid
                # across the plot next to a point number where it reads as that point's temp
                $nb = @($tx | Where-Object { [string]$_.text -match '^now ' })[0]; $nx = [double]$j.now
                $ngap = $(if ($null -eq $nb) { 999 } else { [math]::Max(0, [math]::Max([double]$nb.box[0] - $nx, $nx - ([double]$nb.box[0] + [double]$nb.box[2]))) })
                Test-That ($ngap -le 8) "chart $($cc[0]) $($cc[1]) px ${nm}: the now label beside its line ($([math]::Round($ngap, 1)) px off)"
            }
            # v1.1.1 (gate note 3): the Fan curves card has no empty band under a cell
            if ($cc[0] -eq 'dash') { $fs3 = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json; Test-That ([double]$fs3.curvesSlack -eq 0) "chart dash $($cc[1]) px: no empty band in the Fan curves card (slack $($fs3.curvesSlack) px)" }
            if ($cc[0] -eq 'dash' -and $cc[1] -eq '900') {
                $fr = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json
                foreach ($hr in $heldRows) { Test-That (($fr.curves -join '|').Contains($hr.heldWhy.Substring(1))) "chart dash: $($hr.name) shows the script's reason word for word ($($hr.heldWhy); got $($fr.curves -join ' | '))" }
            }
        }
        # 8b Settings at 360 / 620 / 720 / 900 / 1100 px, with headers (the PC: the Fans tab stays) and without (a desktop
        # config before detection): no text or control cut (clip.json == []), all 7 tabs shown (v1.2.0: Profiles) with their accessible name
        # and tooltip; a narrow panel shows the glyphs only, the words come back once every one fits
        foreach ($cv in @(@('headers', (Join-Path $r.dir 'fan-curve.json')), @('noheaders', (Join-Path $d7 'fan-curve.json')))) {
            foreach ($w in 360, 620, 720, 900, 1100) {
                $png = Join-Path $work ('set-{0}-{1}.png' -f $cv[0], $w)
                $rc = Invoke-Render $png $cv[1] @('--theme', 'dark', '--width', "$w", '--expand')
                $clipRaw = [System.IO.File]::ReadAllText($png + '.clip.json').Trim()
                Test-That ($rc -eq 0 -and $clipRaw -eq '[]') "settings $($cv[0]) $w px: nothing cut (exit $rc; $clipRaw)"
                $tabs = @((Get-Content -LiteralPath ($png + '.form.json') -Raw | ConvertFrom-Json).tabs)
                Test-That ($tabs.Count -eq 7 -and @($tabs | Where-Object { -not $_.shown }).Count -eq 0 -and @($tabs | Where-Object { -not $_.name -or -not $_.tip }).Count -eq 0) "settings $($cv[0]) $w px: all 7 tabs shown (Fans and Profiles too), each with an accessible name and a tooltip"
                if ($w -eq 360) { Test-That (@($tabs | Where-Object { $_.word }).Count -eq 0) "settings $($cv[0]) 360 px: the tabs show their glyphs only" }
                if ($w -eq 1100) { Test-That (@($tabs | Where-Object { -not $_.word }).Count -eq 0) "settings $($cv[0]) 1100 px: the tabs show their words" }
            }
        }
        # 8c Fans (the Settings tab and card) hidden where the fan task never runs per-header control: the razer backend,
        # Razer keys, a laptop with no headers; kept on a laptop with headers, with "perHeader": true and on a desktop
        $fcases = @(
            @('razer', @{ backend = 'razer' }, '0', $true),
            @('razercli', @{ razerCli = 'C:\no-such-dir\razer-cli.exe' }, '0', $true),
            @('razercli-empty-list', @{ razerCli = @() }, '0', $true),
            @('laptop', @{}, '1', $true),
            @('laptop-headers', @{ headers = @($r.cfg.headers) }, '1', $false),
            @('laptop-perheader', @{ perHeader = $true }, '1', $false),
            @('desktop', @{}, '0', $false))
        foreach ($fc in $fcases) {
            $dd = Join-Path $work ('fans-' + $fc[0]); New-Item -ItemType Directory -Path $dd | Out-Null
            $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
            foreach ($k in $fc[1].Keys) { $c | Add-Member -NotePropertyName $k -NotePropertyValue $fc[1][$k] -Force }
            $fcp = Join-Path $dd 'fan-curve.json'; [System.IO.File]::WriteAllText($fcp, ($c | ConvertTo-Json -Depth 10), (New-Object System.Text.UTF8Encoding($false)))
            $env:FANCURVE_TEST_BATTERY = $fc[2]
            foreach ($w in 360, 900) {
                $png = Join-Path $dd ('set-{0}.png' -f $w)
                $rc = Invoke-Render $png $fcp @('--theme', 'light', '--width', "$w", '--expand')
                $fj = Get-Content -LiteralPath ($png + '.form.json') -Raw | ConvertFrom-Json
                $ft = @($fj.tabs | Where-Object { $_.key -eq 'fans' })[0]; $fs = @($fj.sections | Where-Object { $_.key -eq 'fans' })[0]
                $seen = Get-Shown $png
                $clipRaw = [System.IO.File]::ReadAllText($png + '.clip.json').Trim()
                if ($fc[3]) { Test-That ($rc -eq 0 -and -not $ft.shown -and -not $fs.shown -and @($fj.tabs | Where-Object { $_.shown }).Count -eq 6 -and -not ($seen -match 'No fan headers yet') -and -not ($seen -contains 'Fan header') -and $clipRaw -eq '[]') "fans $($fc[0]) $w px: no Fans tab, no Fans card, 6 tabs (Profiles stays), nothing cut ($clipRaw)" }
                else { Test-That ($rc -eq 0 -and $ft.shown -and $fs.shown -and $clipRaw -eq '[]') "fans $($fc[0]) $w px: the Fans tab and card stay, nothing cut ($clipRaw)" }
            }
            $env:FANCURVE_TEST_BATTERY = '0'
        }
        # the razer dashboard ignores a fan-status.json beside its config (left by a desktop run): the same PNG bytes
        $rzd = Join-Path $work 'fans-razer'
        $pa = Join-Path $rzd 'dash-a.png'; $pb = Join-Path $rzd 'dash-b.png'
        $ra1 = Invoke-Render $pa (Join-Path $rzd 'fan-curve.json') @('--theme', 'dark', '--width', '900', '--stats', '60,66,74,4700')
        Copy-Item -LiteralPath $stp -Destination (Join-Path $rzd 'fan-status.json')
        $rb1 = Invoke-Render $pb (Join-Path $rzd 'fan-curve.json') @('--theme', 'dark', '--width', '900', '--stats', '60,66,74,4700')
        $frz = Get-Content -LiteralPath ($pb + '.fans.json') -Raw | ConvertFrom-Json
        $same = [System.Linq.Enumerable]::SequenceEqual([System.IO.File]::ReadAllBytes($pa), [System.IO.File]::ReadAllBytes($pb))
        Test-That ($ra1 -eq 0 -and $rb1 -eq 0 -and $same -and $frz.fansOff -and -not $frz.perHeader -and $frz.legacyChartShown -and $frz.legacyFanShown) 'razer dash: a fresh fan-status.json changes nothing (same PNG bytes, legacy chart and Fan card)'
        # a fan-status.json left by an earlier run (3 h old) never hides the single curve's chart; a paused task's (2 min)
        # keeps the per-header view with the "numbers are old" line
        foreach ($ag in @(@('old', -180, $false), @('paused', -2, $true))) {
            $sd = Join-Path $work ('status-' + $ag[0]); New-Item -ItemType Directory -Path $sd | Out-Null
            Copy-Item -LiteralPath (Join-Path $r.dir 'fan-curve.json') -Destination (Join-Path $sd 'fan-curve.json')
            [System.IO.File]::WriteAllText((Join-Path $sd 'fan-status.json'), ([System.IO.File]::ReadAllText($stp) -replace '"at":\s*"[^"]+"', ('"at": "' + (Get-Date).AddMinutes($ag[1]).ToString('yyyy-MM-ddTHH:mm:ss') + '"')))
            $png = Join-Path $sd 'dash.png'
            $rc = Invoke-Render $png (Join-Path $sd 'fan-curve.json') @('--theme', 'light', '--width', '900', '--scale', '100')
            $fr = Get-Content -LiteralPath ($png + '.fans.json') -Raw | ConvertFrom-Json; $seen = Get-Shown $png
            if ($ag[2]) { Test-That ($rc -eq 0 -and $fr.perHeader -and -not $fr.legacyChartShown -and @($seen -match '^Last status at').Count -eq 1) "status $($ag[0]): per-header view kept with the old-numbers line" }
            else { Test-That ($rc -eq 0 -and -not $fr.perHeader -and $fr.legacyChartShown -and ($seen -contains 'Curve chart') -and -not ($seen -contains 'Fans')) "status $($ag[0]): the single curve's chart shows, no per-header cards" }
        }
    } else { Write-Output 'app checks skipped: app not built (dotnet build app)' }} finally {
    try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Stop } catch {}
}
if ($fails.Count -gt 0) { foreach ($f in $fails) { Write-Output "FAIL $f" }; Write-Output ("per-header tests: {0} passed, {1} FAILED" -f $passed, $fails.Count); exit 1 }
Write-Output ("per-header tests: {0} passed" -f $passed)
exit 0
