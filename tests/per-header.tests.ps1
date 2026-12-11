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
    if (Test-Path (Join-Path $d 'hardware.json')) { $hw = Get-Content -LiteralPath (Join-Path $d 'hardware.json') -Raw | ConvertFrom-Json }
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
    Test-That (($radSets | Measure-Object -Maximum).Maximum -lt 100 -and ($radSets | Measure-Object -Maximum).Maximum -gt 50) "pc: radiator ramps on the 88 C polls through the EMA, not a jump to 100 (got $($radSets -join ','))"
    Test-That ($r.log -match 'mock: default CPU Optional Fan' -and $r.log -match 'mock: default System Fan #1') 'pc: exit puts every written header back to the board default'
    $s = $r.status
    Test-That ($null -ne $s -and @($s.headers).Count -eq 6) 'pc: fan-status.json lists all 6 headers'
    $pr = Get-Row $s 'System Fan #4 / Pump'
    Test-That ($pr.role -eq 'pump' -and $pr.mode -eq 'read-only' -and [int]$pr.rpm -eq 3190 -and $null -eq $pr.pct) "pc: status pump row read-only with its rpm and no percent (got $($pr.mode) $($pr.rpm) $($pr.pct))"
    $rr = Get-Row $s 'CPU Optional Fan'
    Test-That ($rr.mode -eq 'software' -and $null -ne $rr.pct -and [double]$rr.sourceTemp -eq 60 -and $null -ne $rr.smoothTemp) 'pc: status radiator row: software, percent, source temp, smoothed temp'
    # the curve the app draws per header: plain [temp, percent] pairs in fan-status.json (not PowerShell's {value, Count})
    $stRaw = [System.IO.File]::ReadAllText((Join-Path $r.dir 'fan-status.json'))
    Test-That ($stRaw -notmatch '"Count"' -and @($rr.curve).Count -eq 4 -and @($rr.curve[0]).Count -eq 2 -and [double]$rr.curve[0][0] -eq 40 -and [double]$rr.curve[3][1] -eq 100) "pc: status curve is plain [temp, percent] pairs (got $(($rr.curve | ConvertTo-Json -Compress)))"
    Test-That (@($s.temps | Where-Object { $_.key -eq 'board.vrmmos' }).Count -eq 1 -and @($s.temps | Where-Object { $_.key -eq 'cpu' }).Count -eq 1) 'pc: status temps list every temp (cpu, board.vrmmos)'
    Test-That ($null -ne $r.hw -and @($r.hw.headers | Where-Object { $_.role -eq 'pump' }).Count -eq 1) 'pc: hardware.json written with the pump detected'
    Test-That (-not (Test-Path (Join-Path $r.dir 'fan-curve.json.lock'))) 'pc: no config lock file left behind'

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
    . ([scriptblock]::Create($txt.Substring($a0, $a1 - $a0)))
    Test-That ((Get-PctOnCurve @(@(40, 35), @(70, 40), @(78, 65), @(85, 100)) 81.5) -eq 82.5) 'pure: curve interpolation 81.5 C -> 82.5%'
    Test-That ((Get-HeaderRole 'Fan 2' 3100 @(1200, 0)).role -eq 'pump') 'pure: rpm signature -> pump'
    Test-That ((Get-HeaderRole 'Fan 2' 3100 @(2200)).role -eq 'case') 'pure: fast fan beside a fast fan is not a pump'
    Test-That ((Get-HeaderRole 'Cooler header' 900 @(1000)).role -eq 'pump') 'pure: pump by name'
    $st = @{ ema = $null; pct = $null }; $hc = ConvertTo-HeaderSettings ([pscustomobject]@{ curve = @(@(40, 30), @(80, 100)); minPct = 30; maxPct = 100; hysteresisC = 5; emaAlpha = 1; stepDownPct = 2 }) 'case'
    $p1 = Step-HeaderPct $st 80 $hc; $p2 = Step-HeaderPct $st 78 $hc; $p3 = Step-HeaderPct $st 60 $hc
    Test-That ($p1 -eq 100 -and $p2 -eq 100 -and $p3 -eq 98) "pure: hysteresis holds 100% at 78 C (curve +5 C), then steps down 2% per poll (got $p1 $p2 $p3)"
    Test-That ((Step-HeaderPct @{ ema = $null; pct = $null } $null $hc) -eq 100) 'pure: no source temp -> max'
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
        # 8b Settings at 360 / 620 / 720 / 900 / 1100 px, with headers (the PC: the Fans tab stays) and without (a desktop
        # config before detection): no text or control cut (clip.json == []), all 6 tabs shown with their accessible name
        # and tooltip; a narrow panel shows the glyphs only, the words come back once every one fits
        foreach ($cv in @(@('headers', (Join-Path $r.dir 'fan-curve.json')), @('noheaders', (Join-Path $d7 'fan-curve.json')))) {
            foreach ($w in 360, 620, 720, 900, 1100) {
                $png = Join-Path $work ('set-{0}-{1}.png' -f $cv[0], $w)
                $rc = Invoke-Render $png $cv[1] @('--theme', 'dark', '--width', "$w", '--expand')
                $clipRaw = [System.IO.File]::ReadAllText($png + '.clip.json').Trim()
                Test-That ($rc -eq 0 -and $clipRaw -eq '[]') "settings $($cv[0]) $w px: nothing cut (exit $rc; $clipRaw)"
                $tabs = @((Get-Content -LiteralPath ($png + '.form.json') -Raw | ConvertFrom-Json).tabs)
                Test-That ($tabs.Count -eq 6 -and @($tabs | Where-Object { -not $_.shown }).Count -eq 0 -and @($tabs | Where-Object { -not $_.name -or -not $_.tip }).Count -eq 0) "settings $($cv[0]) $w px: all 6 tabs shown (Fans too), each with an accessible name and a tooltip"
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
                if ($fc[3]) { Test-That ($rc -eq 0 -and -not $ft.shown -and -not $fs.shown -and @($fj.tabs | Where-Object { $_.shown }).Count -eq 5 -and -not ($seen -match 'No fan headers yet') -and -not ($seen -contains 'Fan header') -and $clipRaw -eq '[]') "fans $($fc[0]) $w px: no Fans tab, no Fans card, 5 tabs, nothing cut ($clipRaw)" }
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
