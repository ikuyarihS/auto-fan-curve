# v1.2.0 smart control tests: profiles, switching (pin, auto, hot reload), the hard ceiling, pins, learning, the thermal
# log and fan-auto.json, through fan-curve.ps1 -SimHeaders / -SimTemps on a temp folder copy: no hardware, no admin, no
# driver, never the live install or its task. v1.2.1 adds the spike learning cases (bursts keep a trim, a sustained
# overshoot resets it, desktop and laptop). Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/smart.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$script = Join-Path $root 'fan-curve.ps1'
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-smart-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
$env:FANCURVE_TEST_BATTERY = '0'
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
. (Join-Path $root 'tests\shared.ps1')
function Invoke-Script([string[]]$argv) {
    $so = Join-Path $work ([guid]::NewGuid().ToString('N') + '.out')
    $q = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"{0}"' -f $script)) + @($argv | ForEach-Object { '"{0}"' -f $_ })
    $p = Start-Process -FilePath 'powershell.exe' -ArgumentList $q -RedirectStandardOutput $so -WindowStyle Hidden -PassThru; $null = $p.Handle
    if (-not $p.WaitForExit(90000)) { try { $p.Kill(); $p.WaitForExit(10000) | Out-Null } catch {}; $script:fails.Add('run timed out: ' + ($argv -join ' ')) }
    try { return [System.IO.File]::ReadAllText($so) } catch { return '' }
}
# the three headers of the owner's board that matter (radiator, case, pump), the given temps per poll and any extra keys
function New-Fixture([string]$dir, $temps, [hashtable]$more = @{}) {
    $f = [ordered]@{ headers = @(@{ name = 'System Fan #1'; rpm = @(1310) }, @{ name = 'System Fan #4 / Pump'; rpm = @(3190) }, @{ name = 'CPU Optional Fan'; rpm = @(1400) }); temps = @($temps) }
    foreach ($k in $more.Keys) { $f[$k] = $more[$k] }
    $p = Join-Path $dir 'fixture.json'; [System.IO.File]::WriteAllText($p, ($f | ConvertTo-Json -Depth 10), $utf8); return $p
}
function New-Case([string]$name, [hashtable]$cfgOver = @{}) {
    $d = Join-Path $work $name; New-Item -ItemType Directory -Path $d | Out-Null
    $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
    foreach ($k in $cfgOver.Keys) { $c | Add-Member -NotePropertyName $k -NotePropertyValue $cfgOver[$k] -Force }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), ($c | ConvertTo-Json -Depth 10), $utf8)
    return $d
}
function Read-J([string]$p) { if (Test-Path -LiteralPath $p) { try { return (Get-Content -LiteralPath $p -Raw | ConvertFrom-Json) } catch { return $null } }; return $null }
function Invoke-Hdr([string]$d, [string]$fixture, [string[]]$extra = @()) {
    $out = Invoke-Script (@('-Config', (Join-Path $d 'fan-curve.json'), '-SimHeaders', $fixture) + $extra)
    return @{ log = $out; status = (Read-J (Join-Path $d 'fan-status.json')); auto = (Read-J (Join-Path $d 'fan-auto.json')); learn = (Read-J (Join-Path $d 'fan-learn.json')); dir = $d }
}
function Get-Sets([string]$log, [string]$n) { return @([regex]::Matches($log, ('mock: set ' + [regex]::Escape($n) + ' (\d+)%')) | ForEach-Object { [int]$_.Groups[1].Value }) }
function Get-Row($st, [string]$n) { return @($st.headers | Where-Object { $_.name -eq $n })[0] }
function New-Temps([int]$n, [double]$cpu, [double]$gpu, [double]$board = 40) { return @(1..$n | ForEach-Object { [ordered]@{ cpu = $cpu; gpu = $gpu; board = $board } }) }
$noLearn = @(@{ poll = 0; json = @{ learning = $false } })

try {
    # 1 -ListProfiles: the 4 built-ins, a user profile added, a built-in replaced, a bad curve ignored; nothing written
    $d = New-Case 'list' @{ profile = 'Silent'; profiles = [pscustomobject]@{ Silent = @{ cpuTargetC = 88; case = @{ maxPct = 50 } }; quiet = @{ cpuTargetC = 90 }; Bad = @{ radiator = @{ curve = @(@(50, 60), @(40, 70)) } } } }
    $j = (Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-ListProfiles')) | ConvertFrom-Json
    $names = @($j.profiles.PSObject.Properties.Name)
    Test-That (($names -join ',') -eq 'Quiet,Balanced,Cool,Game,Silent,Bad') "list: profiles in order, built-ins first (got $($names -join ','))"
    Test-That ($j.defaultProfile -eq 'Silent' -and [int]$j.profiles.Quiet.cpuTargetC -eq 90 -and [int]$j.profiles.Silent.case.max -eq 50) "list: default Silent, quiet replaces the built-in Quiet (cpu target 90), Silent case max 50"
    Test-That ($null -eq $j.profiles.Bad.radiator.curve -and [int]$j.profiles.Game.radiator.min -eq 50 -and [int]$j.profiles.Cool.pumpFixedPct -eq 100) 'list: a falling curve is ignored; Game radiator min 50; Cool pump 100'
    Test-That ([int]$j.hardCeilingC -eq 85 -and [int]$j.gpuCeilingC -eq 87 -and $j.learning -eq $true -and $j.auto.enabled -eq $true -and @($j.auto.rules)[0].profile -eq 'Game') 'list: ceiling 85 / 87 C, learning on, auto on with the Game rule'
    Test-That (@(Get-ChildItem -LiteralPath $d).Count -eq 1) "list: writes nothing (got $((Get-ChildItem -LiteralPath $d).Name -join ','))"

    # 2 a pinned profile changes each driven fan's curve and limits (learning off: deterministic)
    $d = New-Case 'quiet'
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 4 70 50) @{ control = @(@{ poll = 0; json = @{ pin = 'Quiet'; learning = $false } }) })
    $rad = Get-Row $r.status 'CPU Optional Fan'; $case = Get-Row $r.status 'System Fan #1'
    Test-That ($r.status.profile -eq 'Quiet' -and $r.auto.profile -eq 'Quiet' -and $r.auto.profileWhy -match '^pinned') "quiet: status and fan-auto.json say Quiet, pinned (got $($r.status.profile) / $($r.auto.profileWhy))"
    Test-That ([double]$rad.curve[0][0] -eq 45 -and [double]$rad.curve[0][1] -eq 30 -and [int]$rad.maxPct -eq 75 -and [int]$rad.pct -eq 35) "quiet: radiator curve 5 C later and 5% lower ([45,30] first), max 75%, 35% at 70 C (got $(($rad.curve | ConvertTo-Json -Compress)) max $($rad.maxPct) pct $($rad.pct))"
    $d2 = New-Case 'balanced'
    $r2 = Invoke-Hdr $d2 (New-Fixture $d2 (New-Temps 4 70 50) @{ control = $noLearn })
    $rad2 = Get-Row $r2.status 'CPU Optional Fan'
    Test-That ($r2.status.profile -eq 'Balanced' -and [int]$rad2.pct -eq 40 -and $r2.auto.profileWhy -match '^default') "balanced: the default runs the fan's own curve (40% at 70 C; got $($rad2.pct), $($r2.auto.profileWhy))"
    Test-That ($r.log -match 'profile: start -> Quiet \(pinned') 'quiet: the switch is logged with its reason'

    # 3 auto switching: a game process -> Game, held holdSec after it ends, then back to the default
    $d = New-Case 'auto' @{ autoProfile = @{ holdSec = 30; rules = @(@{ profile = 'Game'; processes = @('PathOfExileSteam.exe') }) } }
    $load = @(@{ processes = @('explorer') }, @{ processes = @('PathOfExileSteam.exe') }, @{ processes = @('PathOfExileSteam') }, @{ processes = @('PathOfExileSteam') }, @{ processes = @() }, @{ processes = @() }, @{ processes = @() })
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 7 60 50) @{ load = $load; control = $noLearn }) @('-SimStepSec', '15')
    Test-That ($r.log -match 'profile: Balanced -> Game \(auto: PathOfExileSteam\.exe is running\)') 'auto: a listed game process switches to Game, the reason names it'
    Test-That ($r.log -match 'profile: Game -> Balanced \(default') 'auto: back to the default after the hold'
    $iG = $r.log.IndexOf('profile: Balanced -> Game'); $iB = $r.log.IndexOf('profile: Game -> Balanced')
    $between = @([regex]::Matches($r.log.Substring($iG, [math]::Max(0, $iB - $iG)), 'mock: set CPU Optional Fan')).Count
    Test-That ($iG -ge 0 -and $iB -gt $iG -and (Get-Sets $r.log 'CPU Optional Fan') -contains 50) "auto: Game lifts the radiator to its 50% floor while it runs (sets $((Get-Sets $r.log 'CPU Optional Fan') -join ','))"
    Test-That ($r.status.profile -eq 'Balanced') 'auto: the last poll is back on Balanced'
    # GPU load rule: at or over gpuLoadPct for loadSec
    $d = New-Case 'gpuload' @{ autoProfile = @{ loadSec = 20; rules = @(@{ profile = 'Cool'; gpuLoadPct = 90 }) } }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 4 60 50) @{ load = @(@{ gpuLoad = 95 }, @{ gpuLoad = 96 }, @{ gpuLoad = 97 }, @{ gpuLoad = 97 }); control = $noLearn }) @('-SimStepSec', '15')
    $iC = $r.log.IndexOf('profile: Balanced -> Cool (auto: GPU load 97%')
    Test-That ($iC -ge 0 -and $r.status.profile -eq 'Cool') "gpuload: GPU 90%+ held 20 s switches to Cool on the third poll (got $($r.status.profile))"
    # an auto rule never beats a pin
    $d = New-Case 'pinwins' @{ autoProfile = @{ rules = @(@{ profile = 'Game'; processes = @('cs2') }) } }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 50) @{ load = @(@{ processes = @('cs2') }); control = @(@{ poll = 0; json = @{ pin = 'Quiet'; learning = $false } }) })
    Test-That ($r.status.profile -eq 'Quiet' -and $r.log -notmatch '-> Game') 'pinwins: a pin beats a running game'
    # hot reload: fan-curve.json "profile" edited while running
    $d = New-Case 'reload'
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 4 60 50) @{ edits = @(@{ poll = 2; profile = 'Cool' }); control = $noLearn })
    Test-That ($r.log -match 'profile: Balanced -> Cool \(default' -and $r.status.profile -eq 'Cool') "reload: an edited default profile applies within a poll (got $($r.status.profile))"

    # 4 pins and the hard ceiling: a pinned fan holds its percent; CPU at the ceiling runs every fan at 100% over the pin
    # (v1.2.4: at or over it on 2 polls in a row)
    $d = New-Case 'pins'
    $t = @(New-Temps 4 60 50) + @(New-Temps 2 86 50)
    $r = Invoke-Hdr $d (New-Fixture $d $t @{ control = @(@{ poll = 1; json = @{ pins = @{ 'System Fan #1' = 60 }; learning = $false } }) })
    $cs = Get-Sets $r.log 'System Fan #1'
    Test-That ($cs -contains 60 -and $cs[-1] -eq 100 -and (Get-Sets $r.log 'CPU Optional Fan')[-1] -eq 100) "pins: System Fan #1 pinned at 60%, then 100% at CPU 86 C (sets $($cs -join ','))"
    $cr = Get-Row $r.status 'System Fan #1'
    Test-That ($cr.held -eq 'ceiling' -and $cr.heldWhy -match '^hard ceiling \(CPU 86\.0 C at or over 85 C for 2 polls in a row\): run at 100%' -and $r.auto.ceiling.active -eq $true) "pins: status says why (got $($cr.held): $($cr.heldWhy))"
    $d = New-Case 'pinheld'
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 50) @{ control = @(@{ poll = 0; json = @{ pins = @{ 'System Fan #1' = 60; 'CPU Optional Fan' = 5 }; learning = $false } }) })
    $cr = Get-Row $r.status 'System Fan #1'; $rr = Get-Row $r.status 'CPU Optional Fan'
    Test-That ($cr.held -eq 'pinned' -and [int]$cr.pct -eq 60 -and $cr.heldWhy -match 'pinned at 60% in the app' -and [int]$rr.pct -eq 35) "pinheld: pinned row, a pin of 5% held at the radiator's own min 35% (got $($cr.held) $($cr.pct), radiator $($rr.pct))"
    Test-That ($r.log -match 'mock: default System Fan #1') 'pinheld: exit still puts the pinned fan back to the board'
    # sensor loss: no CPU temp 2 polls in a row = the ceiling
    $d = New-Case 'loss'
    $t = @(New-Temps 2 60 50) + @([ordered]@{ cpu = $null; gpu = 50; board = 40 }, [ordered]@{ cpu = $null; gpu = 50; board = 40 })
    $r = Invoke-Hdr $d (New-Fixture $d $t @{ control = $noLearn })
    Test-That ($r.log -match 'ceiling: sensor loss: no CPU temp for 2 polls' -and (Get-Sets $r.log 'System Fan #1')[-1] -eq 100) "loss: 2 polls with no CPU temp -> every fan 100% (sets $((Get-Sets $r.log 'System Fan #1') -join ','))"
    # GPU ceiling, and a pump opted in with pumpFixedPct runs at 100% under the ceiling
    $d = New-Case 'gpuceil' @{ headers = @(@{ match = 'System Fan #4 / Pump'; role = 'pump'; pumpFixedPct = 70 }) }
    $t = @(New-Temps 2 60 50) + @(New-Temps 2 60 88)
    $r = Invoke-Hdr $d (New-Fixture $d $t @{ control = $noLearn })
    Test-That ($r.log -match 'ceiling: GPU 88\.0 C at or over 87 C' -and (Get-Sets $r.log 'System Fan #4 / Pump') -join ',' -eq '70,100') "gpuceil: GPU 88 C on 2 polls -> ceiling; the opted-in pump 70% -> 100% (pump sets $((Get-Sets $r.log 'System Fan #4 / Pump') -join ','))"

    # 5 learning: over target -> the trim rises to the profile's limit, and well over it the fan goes on to its maximum;
    # under target -> it falls; off -> none
    $d = New-Case 'learnup'
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 24 84 50) @{ cpuPowerW = 80 }) @('-SimStepSec', '15')
    $tr = $r.learn.trims.Balanced.'CPU Optional Fan'
    $rad = Get-Row $r.status 'CPU Optional Fan'
    Test-That ([double]$tr -gt 0 -and [double]$tr -le 10 -and [double]$rad.trimPct -gt 10 -and [double]$rad.pct -eq 100) "learnup: CPU 84 C over the 75 C target -> a radiator trim inside +10% (Balanced learnUpPct), the fan at 100% (got $tr, status $($rad.trimPct))"
    Test-That ($rad.learnWhy -eq 'at full speed, still 9 C over: more fan cannot cool it further' -and [double]$rad.curve[0][1] -eq [math]::Min(100, 35 + [double]$rad.trimPct)) "learnup: the status curve carries the trim (first point 35 + trim) and the reason (got $($rad.curve[0][1]) / $($rad.learnWhy))"
    $cTr = $r.learn.trims.Balanced.'System Fan #1'
    Test-That ([double]$cTr -lt 0 -and [double]$cTr -ge -10) "learnup: the case fan (GPU 50 C, 28 C under target) trims down, never past -10% (got $cTr)"
    Test-That ($r.auto.learning.on -eq $true -and @($r.auto.fans | Where-Object { $_.name -eq 'CPU Optional Fan' -and [double]$_.trimPct -eq [double]$rad.trimPct }).Count -eq 1) 'learnup: fan-auto.json lists the trim per fan'
    Test-That ($r.log -match 'learn: CPU Optional Fan \(Balanced\): [0-9.]+ C over target: \+\d%; trim now \+\d+%') 'learnup: fan-curve.log says each trim step and why'
    $d = New-Case 'learnoff' @{ learning = $false }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 12 84 50) @{ cpuPowerW = 80 }) @('-SimStepSec', '15')
    $rad = Get-Row $r.status 'CPU Optional Fan'
    Test-That ([double]$rad.trimPct -eq 0 -and $r.auto.learning.on -eq $false -and $r.auto.learning.why -match 'fan-curve.json') "learnoff: learning false -> no trim, the why names the switch (got $($rad.trimPct) / $($r.auto.learning.why))"
    # v1.2.1 spike learning (the owner's X3D: Tctl bursts of 5 to 10 C for a few seconds, then back): short bursts over the
    # target keep a trim under 0 (1.2.0 put it back to 0 on every burst, so no trim was ever kept); a sustained overshoot
    # (the mean error of the last 30 s over the target, checked at every poll) still puts it back to 0 at once, then the
    # mean error raises it
    $sp = @(New-Temps 16 60 44)
    foreach ($g in @(85, 44, 44, 85, 85, 44, 44, 85, 44, 44, 85, 85, 44, 44)) { $sp += [ordered]@{ cpu = 60; gpu = $g; board = 40 } }
    $d = New-Case 'spike'
    $r = Invoke-Hdr $d (New-Fixture $d $sp) @('-SimStepSec', '15')
    $cTr = $r.learn.trims.Balanced.'System Fan #1'
    Test-That ($null -ne $cTr -and [double]$cTr -lt 0 -and $r.log -notmatch 'learn: System Fan #1 \(Balanced\): .*trim back to 0' -and $r.log -notmatch 'temp rising fast \(\+') "spike: GPU bursts 44 -> 85 C of one and two polls (15 s, 30 s) keep the case trim under 0, never back to 0 (got $cTr)"
    $sp2 = @(New-Temps 16 60 44)
    foreach ($g in @(85, 44, 85, 44, 85, 44, 85, 44, 85, 44)) { $sp2 += [ordered]@{ cpu = 60; gpu = $g; board = 40 } }
    $d = New-Case 'spike-mean'
    $r2 = Invoke-Hdr $d (New-Fixture $d $sp2) @('-SimStepSec', '15')
    $n2 = @([regex]::Matches($r2.log, 'learn: System Fan #1 \(Balanced\): [^\r\n]*trim now -\d+%')).Count
    Test-That ($n2 -ge 4 -and [double]$r2.learn.trims.Balanced.'System Fan #1' -le -4) "spike: a burst every other poll (mean still under target) lets the trim keep stepping down, 1% at a time (steps $n2, trim $($r2.learn.trims.Balanced.'System Fan #1'))"
    $so = @(New-Temps 16 60 44) + @(New-Temps 14 60 66)
    $d = New-Case 'sustained' @{ profiles = [pscustomobject]@{ Balanced = @{ gpuTargetC = 60 } } }
    $r = Invoke-Hdr $d (New-Fixture $d $so) @('-SimStepSec', '15')
    $cr = Get-Row $r.status 'System Fan #1'
    $rs = @([regex]::Matches($r.log, '(\d\d:\d\d:\d\d) learn: System Fan #1 \(Balanced\): over target for 20 s \(at least 6\.0 C over\): trim back to 0'))
    $fl = Get-Content -LiteralPath (Join-Path $r.dir 'thermal-log.csv') | Where-Object { $_ -match ',66\.0,' } | Select-Object -First 1
    $t84 = $(if ($fl) { [datetime]::ParseExact($fl.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) } else { $null })
    $tRs = $(if ($rs.Count -gt 0 -and $t84) { [datetime]::ParseExact($t84.ToString('yyyy-MM-dd') + ' ' + $rs[0].Groups[1].Value, 'yyyy-MM-dd HH:mm:ss', $null) } else { $null })
    $lag = $(if ($tRs) { ($tRs - $t84).TotalSeconds } else { -1 })
    Test-That ($rs.Count -eq 1 -and $lag -ge 30 -and $lag -le 45) "sustained: GPU 66 C held (6 C over a 60 C target) puts the case trim back to 0 once, 30 s after the overshoot starts (resets $($rs.Count), lag $lag s)"
    Test-That ([double]$r.learn.trims.Balanced.'System Fan #1' -gt 0 -and $r.log -match 'learn: System Fan #1 \(Balanced\): 6\.0 C over target: \+\d%; trim now \+\d+%') "sustained: the overshoot held then raises the trim over 0 (got $($r.learn.trims.Balanced.'System Fan #1') / $($cr.learnWhy))"
    # a trim under 0 and a temp whose 30 s mean is over the target with dips under it (66, 58, ... vs 60 C): the any-poll
    # mean check puts it back to 0 at the first poll whose window spans 30 s (mean 3.3 C over), before any decision sees
    # the trim under 0; the next decision then raises it over 0 (1.2.1 safety rule: the 30 s mean wins, at any poll)
    $d = New-Case 'meanover' @{ profiles = [pscustomobject]@{ Balanced = @{ gpuTargetC = 60 } } }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{ Balanced = @{ 'System Fan #1' = -8 } }; sens = @{}; tau = @{} } | ConvertTo-Json -Depth 6), $utf8)
    $mo = @(); foreach ($g in @(66, 58, 66, 58, 66, 58)) { $mo += [ordered]@{ cpu = 60; gpu = $g; board = 40 } }
    $r = Invoke-Hdr $d (New-Fixture $d $mo) @('-SimStepSec', '15')
    $rs = @([regex]::Matches($r.log, '(\d\d:\d\d:\d\d) learn: System Fan #1 \(Balanced\): over target for 20 s \(mean 3\.3 C over\): trim back to 0'))
    $f0 = @(Get-Content -LiteralPath (Join-Path $r.dir 'thermal-log.csv') | Select-Object -Skip 1)[0]
    $lag = $(if ($rs.Count -gt 0 -and $f0) { ([datetime]::ParseExact($f0.Substring(0, 11) + $rs[0].Groups[1].Value, 'yyyy-MM-dd HH:mm:ss', $null) - [datetime]::ParseExact($f0.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null)).TotalSeconds } else { -1 })
    $moTr = [double]$r.learn.trims.Balanced.'System Fan #1'
    Test-That ($rs.Count -eq 1 -and $lag -eq 30 -and $r.log -notmatch 'System Fan #1 \(Balanced\): [^\r\n]*trim under 0: back to 0') "meanover: 30 s mean over target (bursts that dip under it) with a -8% trim -> back to 0 once by the 30 s mean, 30 s after the first sample (resets $($rs.Count), lag $lag s)"
    Test-That ($moTr -gt 0 -and $r.log -match 'learn: System Fan #1 \(Balanced\): [0-9.]+ C over target: \+\d%; trim now \+\d+%') "meanover: the next decision raises the trim over 0 (got $moTr)"
    # the decision path stays a guard while the 30 s window is not full yet: a 20 s settle time decides at 20 s, its mean
    # is 2 C over target with the trim under 0 -> a proportional step back (v1.2.2: 2 C of the 3 C hard bound x 8% = +6%,
    # not a jump to 0), the floor at the new trim
    $d = New-Case 'meandecision' @{ profiles = [pscustomobject]@{ Balanced = @{ gpuTargetC = 60 } } }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{ Balanced = @{ 'System Fan #1' = -8 } }; sens = @{}; tau = @{ 'System Fan #1' = 20 } } | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 62)) @('-SimStepSec', '10')
    Test-That ($r.log -match 'learn: System Fan #1 \(Balanced\): 2\.0 C over target with the trim under 0: step back \+6%; trim now -2%' -and $r.log -notmatch 'System Fan #1 \(Balanced\): over target for (20|30) s' -and [double]$r.learn.trims.Balanced.'System Fan #1' -eq -2 -and [double]$r.learn.floors.Balanced.'System Fan #1' -eq -2) "meandecision: a decision at 20 s (window not yet 30 s) with the mean 2 C over steps the -8% trim back to -2%, floor -2% (got $($r.learn.trims.Balanced.'System Fan #1') / floor $($r.learn.floors.Balanced.'System Fan #1'))"
    # v1.2.2: a small sustained overshoot steps a trim under 0 back in proportion at any poll (the 30 s mean 1 C over a
    # -8% trim: +3%), not straight to 0; the floor (fan-learn.json floors, fan-auto.json floorPct) follows it
    $d = New-Case 'stepback' @{ profiles = [pscustomobject]@{ Balanced = @{ gpuTargetC = 60 } } }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{ Balanced = @{ 'System Fan #1' = -8 } }; sens = @{}; tau = @{} } | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 4 60 61)) @('-SimStepSec', '15')
    $fa = @($r.auto.fans | Where-Object { $_.name -eq 'System Fan #1' })[0]
    Test-That ($r.log -match 'learn: System Fan #1 \(Balanced\): over target for 30 s \(mean 1\.0 C over\): step back \+3%; trim now -5%' -and $r.log -notmatch 'System Fan #1 \(Balanced\): [^\r\n]*trim back to 0' -and [double]$r.learn.trims.Balanced.'System Fan #1' -eq -5) "stepback: 1 C over for 30 s steps -8% back to -5%, not to 0 (got $($r.learn.trims.Balanced.'System Fan #1'))"
    Test-That ([double]$r.learn.floors.Balanced.'System Fan #1' -eq -5 -and [double]$fa.floorPct -eq -5 -and $r.learn.note -match 'floors') "stepback: floor -5% in fan-learn.json and fan-auto.json floorPct (got $($r.learn.floors.Balanced.'System Fan #1') / $($fa.floorPct))"
    # a profile switch re-reads the 30 s window against the new targets: Quiet (GPU target 80) -> Game (75) with the GPU
    # held at 78 C resets the Game trim of -5% at the first Game poll, not 12 s later as a window of Quiet errors would
    $d = New-Case 'profswitch'
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{ Quiet = @{ 'System Fan #1' = -5 }; Game = @{ 'System Fan #1' = -5 } }; sens = @{}; tau = @{} } | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 20 60 78) @{ control = @(@{ poll = 0; json = @{ pin = 'Quiet' } }, @{ poll = 14; json = @{ pin = 'Game' } }) }) @('-SimStepSec', '3')
    $mSw = [regex]::Match($r.log, '(\d\d:\d\d:\d\d) profile: Quiet -> Game'); $mRs = [regex]::Match($r.log, '(\d\d:\d\d:\d\d) learn: System Fan #1 \(Game\): over target for 20 s \((at least|mean) [0-9.]+ C over\): trim back to 0')
    $lag = $(if ($mSw.Success -and $mRs.Success) { ([datetime]::ParseExact($mRs.Groups[1].Value, 'HH:mm:ss', $null) - [datetime]::ParseExact($mSw.Groups[1].Value, 'HH:mm:ss', $null)).TotalSeconds } else { -1 })
    Test-That ($lag -ge 0 -and $lag -le 3 -and $r.log -match 'learn: System Fan #1 \(Game\): targets changed' -and $r.log -notmatch 'System Fan #1 \(Quiet\): [^\r\n]*trim back to 0' -and [double]$r.learn.trims.Quiet.'System Fan #1' -eq -5) "profswitch: Quiet -> Game with GPU 78 C held resets the Game -5% trim at the first Game poll, the Quiet trim kept (lag $lag s, Quiet $($r.learn.trims.Quiet.'System Fan #1'))"
    # 1.2.0 kept a settle time of 1751 s on a spiky CPU; a stored one over 300 s is dropped on read
    $d = New-Case 'taulong'
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{}; sens = @{}; tau = @{ 'System Fan #1' = 1751; 'CPU Optional Fan' = 40 } } | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 50) @{ control = $noLearn })
    $sCase = @($r.auto.fans | Where-Object { $_.name -eq 'System Fan #1' })[0].settleSec; $sRad = @($r.auto.fans | Where-Object { $_.name -eq 'CPU Optional Fan' })[0].settleSec
    Test-That ($null -eq $sCase -and [double]$sRad -eq 40) "taulong: a stored 1751 s settle time is dropped, 40 s kept (status settleSec case $sCase, radiator $sRad)"
    # the sensitivity table says 10% more fan makes it hotter (read under different heat): the fan goes up all the same
    $d = New-Case 'gainhold'
    $seed = [ordered]@{ version = 1; resetAt = ''; trims = @{}; sens = @{ 'CPU Optional Fan' = [ordered]@{ '80|70' = @(84.0, 10); '80|80' = @(88.3, 10) } }; tau = @{} }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ($seed | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 12 84 50) @{ cpuPowerW = 80 }) @('-SimStepSec', '15')
    $rad = Get-Row $r.status 'CPU Optional Fan'
    Test-That ([double]$rad.trimPct -gt 0 -and [double]$rad.pct -eq 100 -and $rad.learnWhy -notmatch 'hold|buys') "gainhold: a table with a negative gain holds nothing (got $($rad.trimPct) / $($rad.learnWhy))"
    Test-That ($r.log -match 'learn: fan-learn.json read: 0 trim\(s\), 1 fan\(s\)') 'gainhold: the learned file is read on start'

    # 6 Reset learning (the purge): the learned state is cleared; every other call that ran before still runs after it
    $d = New-Case 'reset' @{ thermalLogEverySec = 3 }
    $r = Invoke-Hdr $d (New-Fixture $d (@(New-Temps 14 84 50) + @(New-Temps 6 70 60)) @{ cpuPowerW = 80; control = @(@{ poll = 12; json = @{ resetLearnAt = 'r1' } }) }) @('-SimStepSec', '15')
    $i = $r.log.IndexOf('learn: reset (r1)')
    $after = $(if ($i -ge 0) { $r.log.Substring($i) } else { '' })
    Test-That ($i -ge 0 -and $r.learn.resetAt -eq 'r1') 'reset: the reset is logged and kept in fan-learn.json'
    Test-That (@([regex]::Matches($after, 'mock: set CPU Optional Fan')).Count -ge 1 -and @([regex]::Matches($after, 'mock: set System Fan #1')).Count -ge 1) 'reset: both fans are still written after it'
    $rows = @(Get-Content -LiteralPath (Join-Path $d 'thermal-log.csv') | Select-Object -Skip 1)
    $last = $rows[-1]
    Test-That ($rows.Count -eq 20 -and $last.StartsWith(([datetime]$r.status.at).ToString('yyyy-MM-dd HH:mm:ss'))) "reset: thermal rows on every poll, before and after (got $($rows.Count) rows, last $last, status $($r.status.at))"
    Test-That ($r.status.profile -eq 'Balanced' -and $r.auto.profile -eq 'Balanced' -and $after -match 'exit: fan headers back to the board default') 'reset: status, fan-auto.json and the exit restore still run after it'
    $tr = $r.learn.trims.Balanced.'CPU Optional Fan'
    Test-That ($after -match 'CPU Optional Fan' -and $null -ne $tr -and [double]$tr -lt 10) "reset: the 10% trim learned before is gone; learning goes on after it (trim $tr)"

    # 7 the thermal log rotates past thermalLogMaxKB; the fan writes, fan-curve.log, the status and the learner go on after it
    $d = New-Case 'rotate' @{ thermalLogEverySec = 3; thermalLogMaxKB = 1 }
    $r = Invoke-Hdr $d (New-Fixture $d (@(New-Temps 26 84 50) + @(New-Temps 4 70 60)) @{ cpuPowerW = 80; cpuMHz = 4850; cpuMaxMHz = 5050 }) @('-SimStepSec', '3')
    $i = $r.log.IndexOf('thermal log: rotated at 1 KB')
    $after = $(if ($i -ge 0) { $r.log.Substring($i) } else { '' })
    $tl = Join-Path $d 'thermal-log.csv'
    $head = @(Get-Content -LiteralPath $tl -TotalCount 1)[0]
    $rows = @(Get-Content -LiteralPath $tl | Select-Object -Skip 1); $rows1 = @(Get-Content -LiteralPath ($tl + '.1') | Select-Object -Skip 1)
    Test-That ($i -ge 0 -and (Test-Path -LiteralPath ($tl + '.1')) -and $head -eq 'time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans,cpuMHz,cpuMaxMHz') 'rotate: rotated to thermal-log.csv.1, the new file starts with the column line'
    Test-That ($rows.Count -ge 1 -and $rows[-1].StartsWith(([datetime]$r.status.at).ToString('yyyy-MM-dd HH:mm:ss')) -and $rows[-1] -match ',Balanced,0,70\.0,60\.0,80\.0,,"System Fan #1=\d+%/1310rpm/60\.0C/[-+]?\d+; CPU Optional Fan=\d+%/1400rpm/70\.0C/[-+]?\d+",4850,5050$') "rotate: the last row is the last poll, every column filled (got $($rows[-1]))"
    Test-That (@([regex]::Matches($after, 'mock: set ')).Count -ge 1 -and $after -match 'exit: fan headers back to the board default') 'rotate: fan writes and the exit restore run after the rotation'
    Test-That ($null -ne $r.learn -and $r.auto.profile -eq 'Balanced' -and ([datetime]$r.auto.at) -eq ([datetime]$r.status.at) -and $null -ne $r.learn.trims.Balanced.'CPU Optional Fan') 'rotate: the learner and fan-auto.json go on after it'
    Test-That ((Get-Item -LiteralPath ($tl + '.1')).Length -le 1024 + 200) 'rotate: a rotated file is about thermalLogMaxKB'

    # v1.2.2 CPU clocks (verify boost): cpuMHz / cpuMaxMHz at the end of each thermal row, in fan-status.json and in
    # fan-auto.json; a kept file with the 1.2.1 column line moves to thermal-log.csv.1 once, a current one is appended to
    $d = New-Case 'clocks' @{ thermalLogEverySec = 3 }
    $tl = Join-Path $d 'thermal-log.csv'
    $old = "time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans`r`n2026-12-13 10:00:00,Balanced,0,70.0,60.0,80.0,,`"System Fan #1=46%/1310rpm/60.0C/0`"`r`n"
    [System.IO.File]::WriteAllText($tl, $old, $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 70 60) @{ cpuPowerW = 80; cpuMHz = 4850.4; cpuMaxMHz = 5049.6; control = $noLearn }) @('-SimStepSec', '3')
    $rows = @(Get-Content -LiteralPath $tl); $old1 = @(Get-Content -LiteralPath ($tl + '.1'))
    Test-That ($rows[0] -eq 'time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans,cpuMHz,cpuMaxMHz' -and $rows.Count -eq 4 -and $old1[0] -eq 'time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans' -and $old1.Count -eq 2 -and $r.log -match 'thermal log: columns changed \(now time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans,cpuMHz,cpuMaxMHz\): the older rows are in thermal-log\.csv\.1') "clocks: a 1.2.1 thermal-log.csv (old column line) moves to .1 whole, the new file starts with the current line (rows $($rows.Count), .1 $($old1.Count))"
    Test-That ($rows[-1] -match ',Balanced,0,70\.0,60\.0,80\.0,,"System Fan #1=[^"]+",4850,5050$') "clocks: each row ends with cpuMHz and cpuMaxMHz (got $($rows[-1]))"
    Test-That ([int]$r.status.cpuMHz -eq 4850 -and [int]$r.status.cpuMaxMHz -eq 5050 -and [int]$r.auto.cpuMHz -eq 4850 -and [int]$r.auto.cpuMaxMHz -eq 5050) "clocks: fan-status.json and fan-auto.json carry them (status $($r.status.cpuMHz)/$($r.status.cpuMaxMHz), auto $($r.auto.cpuMHz)/$($r.auto.cpuMaxMHz))"
    $r2 = Invoke-Hdr $d (New-Fixture $d (New-Temps 2 70 60) @{ control = $noLearn }) @('-SimStepSec', '3')
    $rows2 = @(Get-Content -LiteralPath $tl)
    Test-That ($rows2.Count -eq 6 -and $r2.log -notmatch 'columns changed' -and $rows2[-1] -match '",,$' -and $null -eq $r2.status.cpuMHz) "clocks: a current file is appended to, never moved; no clock reading = empty columns and null (rows $($rows2.Count), last $($rows2[-1]))"
    # 8 the laptop (single rpm curve): profiles, pinRpm and the hard ceiling (-SimTemps, -SimLoad control)
    function Invoke-Lap([string]$name, [string]$temps, $control, [hashtable]$cfgOver = @{}, [hashtable]$loadMore = @{}) {
        $d = New-Case $name $cfgOver
        $sl = Join-Path $d 'load.json'; $lj = @{ load = @(); control = @($control) }; foreach ($k in $loadMore.Keys) { $lj[$k] = $loadMore[$k] }; [System.IO.File]::WriteAllText($sl, ($lj | ConvertTo-Json -Depth 8), $utf8)
        $out = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimTemps', $temps, '-SimLoad', $sl)
        return @{ log = $out; auto = (Read-J (Join-Path $d 'fan-auto.json')); dir = $d }
    }
    function Get-Rpm([string]$log) { return @([regex]::Matches($log, 'dry-run: would set (\d+) rpm') | ForEach-Object { [int]$_.Groups[1].Value }) }
    $want = @{ Balanced = 4000; Quiet = 3300; Cool = 4900; Game = 4200 }
    foreach ($pn in 'Balanced', 'Quiet', 'Cool', 'Game') {
        $r = Invoke-Lap ('lap-' + $pn) '74,74,74' @(@{ poll = 0; json = @{ pin = $pn; learning = $false } })
        Test-That ((Get-Rpm $r.log)[0] -eq $want[$pn] -and $r.auto.profile -eq $pn) "lap: $pn at 74 C -> $($want[$pn]) rpm (got $((Get-Rpm $r.log) -join ',') / $($r.auto.profile))"
    }
    $r = Invoke-Lap 'lap-pin' '74,74,74' @(@{ poll = 0; json = @{ pinRpm = 3000; learning = $false } })
    Test-That ((Get-Rpm $r.log)[0] -eq 3000 -and @($r.auto.fans)[0].pinnedRpm -eq 3000) "lap: pinRpm 3000 holds the fan at 3000 rpm (got $((Get-Rpm $r.log) -join ','))"
    $r = Invoke-Lap 'lap-ceil' '60,86,86' @(@{ poll = 0; json = @{ pinRpm = 3000; pin = 'Quiet'; learning = $false } })
    Test-That ((Get-Rpm $r.log)[-1] -eq 5000 -and $r.log -match 'ceiling: CPU 86\.0 C' -and $r.auto.ceiling.active -eq $true) "lap: CPU 86 C -> maxRpm over the pin and Quiet (got $((Get-Rpm $r.log) -join ','))"
    $r = Invoke-Lap 'lap-learn' ((@('74') * 24) -join ',') @() @{ thermalLogEverySec = 3; intervalSec = 15; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 70 } } }
    $lf = Read-J (Join-Path $r.dir 'fan-learn.json')
    Test-That ([double]$lf.trims.Balanced.fan -eq 10 -and @($r.auto.fans)[0].trimRpm -eq 1000) "lap: 4 C over target for 6 min -> trim +10%, then past it to 5000 rpm (got $($lf.trims.Balanced.fan) / $(@($r.auto.fans)[0].trimRpm))"
    $row = @(Get-Content -LiteralPath (Join-Path $r.dir 'thermal-log.csv'))[-1]
    Test-That ($row -match ',Balanced,0,74\.0,,,,"fan=5000rpm/-rpm/74\.0C/\+1000",,$') "lap: thermal row for the laptop fan (got $row)"
    $r = Invoke-Lap 'lap-clocks' '74,74' @(@{ poll = 0; json = @{ learning = $false } }) @{ thermalLogEverySec = 3 } @{ cpuMHz = 4200; cpuMaxMHz = 4700 }
    $row = @(Get-Content -LiteralPath (Join-Path $r.dir 'thermal-log.csv'))[-1]
    Test-That ($row -match '"fan=\d+rpm/-rpm/74\.0C/[-+]?\d+",4200,4700$' -and [int]$r.auto.cpuMHz -eq 4200 -and [int]$r.auto.cpuMaxMHz -eq 4700) "lap-clocks: the laptop thermal row and fan-auto.json carry the CPU clocks (got $row / $($r.auto.cpuMHz))"    # v1.2.1 the laptop shares the learner: CPU bursts 70 -> 84 C (target 80) keep a trim under 0; 84 C held puts it back
    # to 0 once after 30 s and the mean error then raises it
    $lapCfg = @{ intervalSec = 15; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 80 } } }
    $r = Invoke-Lap 'lap-spike' (((@('70') * 16) + @('84', '70', '70', '84', '84', '70', '70', '84', '70', '70', '84', '84', '70', '70')) -join ',') @() $lapCfg
    $lf = Read-J (Join-Path $r.dir 'fan-learn.json')
    Test-That ($null -ne $lf.trims.Balanced.fan -and [double]$lf.trims.Balanced.fan -lt 0 -and $r.log -notmatch 'learn: fan \(Balanced\): .*trim back to 0') "lap-spike: CPU bursts of one and two polls keep the laptop trim under 0 (got $($lf.trims.Balanced.fan))"
    $r = Invoke-Lap 'lap-over' (((@('70') * 16) + (@('84') * 10)) -join ',') @() $lapCfg
    $lf = Read-J (Join-Path $r.dir 'fan-learn.json')
    $nRs = @([regex]::Matches($r.log, 'learn: fan \(Balanced\): over target for 20 s \(at least 4\.0 C over\): trim back to 0')).Count
    Test-That ($nRs -eq 1 -and [double]$lf.trims.Balanced.fan -gt 0) "lap-over: CPU 84 C held puts the laptop trim back to 0 once, then raises it (resets $nRs, trim $($lf.trims.Balanced.fan))"
    # the laptop twin of profswitch: Quiet (CPU target 85) -> Game (75) with the CPU held at 80 C resets the Game trim at
    # the first Game poll (a window of Quiet errors would wait one more 15 s poll)
    $d = New-Case 'lap-profswitch' @{ intervalSec = 15 }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{ Quiet = @{ fan = -5 }; Game = @{ fan = -5 } }; sens = @{}; tau = @{} } | ConvertTo-Json -Depth 6), $utf8)
    $sl = Join-Path $d 'load.json'; [System.IO.File]::WriteAllText($sl, (@{ load = @(); control = @(@{ poll = 0; json = @{ pin = 'Quiet' } }, @{ poll = 4; json = @{ pin = 'Game' } }) } | ConvertTo-Json -Depth 8), $utf8)
    $out = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimTemps', ((@('80') * 7) -join ','), '-SimLoad', $sl)
    $lf = Read-J (Join-Path $d 'fan-learn.json')
    $mSw = [regex]::Match($out, '(\d\d:\d\d:\d\d) profile: Quiet -> Game'); $mRs = [regex]::Match($out, '(\d\d:\d\d:\d\d) learn: fan \(Game\): over target for 20 s \((at least|mean) [0-9.]+ C over\): trim back to 0')
    $lag = $(if ($mSw.Success -and $mRs.Success) { ([datetime]::ParseExact($mRs.Groups[1].Value, 'HH:mm:ss', $null) - [datetime]::ParseExact($mSw.Groups[1].Value, 'HH:mm:ss', $null)).TotalSeconds } else { -1 })
    Test-That ($lag -eq 0 -and [double]$lf.trims.Quiet.fan -le -5 -and $out -notmatch 'learn: fan \(Quiet\): [^\r\n]*trim back to 0') "lap-profswitch: Quiet -> Game with CPU 80 C held resets the laptop Game trim at the first Game poll, the Quiet trim kept under 0 (lag $lag s, Quiet $($lf.trims.Quiet.fan))"

    # 11b (rt gate 1) an auto rule process the wildcard parser refuses (unbalanced [) never stops the poll: it is matched
    # as plain text, logged; the fans are written every poll, the ceiling still runs
    $d = New-Case 'wild' @{ autoProfile = [pscustomobject]@{ rules = @([pscustomobject]@{ profile = 'Game'; processes = @('MyGame[x64') }) } }
    # (v1.2.4: CPU 90 C on the last 2 polls, the ceiling fires on 2 polls in a row)
    $wl = @(@{ processes = @('explorer') }, @{ processes = @('explorer') }, @{ processes = @('MyGame[x64.exe') }, @{ processes = @('MyGame[x64.exe') }, @{ processes = @('MyGame[x64.exe') })
    $r = Invoke-Hdr $d (New-Fixture $d @([ordered]@{ cpu = 60; gpu = 50; board = 40 }, [ordered]@{ cpu = 60; gpu = 50; board = 40 }, [ordered]@{ cpu = 60; gpu = 50; board = 40 }, [ordered]@{ cpu = 90; gpu = 50; board = 40 }, [ordered]@{ cpu = 90; gpu = 50; board = 40 }) @{ load = $wl; control = $noLearn })
    $rs = Get-Sets $r.log 'CPU Optional Fan'
    Test-That ($r.log -notmatch 'error:' -and $rs.Count -ge 3 -and $rs[-1] -eq 100) "wild: no poll error, the radiator is written each poll and the ceiling still runs (got $($rs -join ','))"
    Test-That ($r.log -match 'auto rule process MyGame\[x64 is not a valid wildcard' -and $r.log -match 'profile: Balanced -> Game \(auto: MyGame\[x64\.exe is running\)') 'wild: the bad pattern is logged and matched as plain text (Game while MyGame[x64 runs)'

    # 11c app\Profiles.cs DefaultGameProcesses is the twin of fan-curve.ps1 Get-DefaultAutoRules (the app shows and saves
    # its list, the script runs its own while fan-curve.json has no rules): both read from the source text, the same
    # names in the same order
    $csSrc = [System.IO.File]::ReadAllText((Join-Path $root 'app\Profiles.cs')); $psSrc = [System.IO.File]::ReadAllText($script)
    $mCs = [regex]::Match($csSrc, 'DefaultGameProcesses\s*=\s*\{([^}]*)\}'); $mPs = [regex]::Match($psSrc, '(?s)function Get-DefaultAutoRules \{.*?processes = @\(([^)]*)\)')
    $gCs = @(if ($mCs.Success) { [regex]::Matches($mCs.Groups[1].Value, '"([^"]*)"') | ForEach-Object { $_.Groups[1].Value } })
    $gPs = @(if ($mPs.Success) { [regex]::Matches($mPs.Groups[1].Value, "'([^']*)'") | ForEach-Object { $_.Groups[1].Value } })
    Test-That ($gCs.Count -ge 1 -and $gPs.Count -ge 1 -and ($gCs -join '|') -ceq ($gPs -join '|')) "gamelist: Profiles.cs DefaultGameProcesses and fan-curve.ps1 Get-DefaultAutoRules list the same games in order (app $($gCs -join ','); script $($gPs -join ','))"

    # 13 (outside gate 1.2.0) B1: total sensor loss on the laptop path: the ceiling runs the fan at maxRpm every poll, no
    # poll error; the desktop twin (per header) the same with no "no temperature readable" error
    $r = Invoke-Lap 'lap-loss' '60,60,-,-,-,-' @(@{ poll = 0; json = @{ learning = $false } }) @{ thermalLogEverySec = 3 }
    $rp = Get-Rpm $r.log
    $ntLines = @([regex]::Matches($r.log, 'cpu=- gpu=- (-> 5000 rpm|target=5000 unchanged)[^\r\n]*ramp=ceiling')).Count
    Test-That ($rp.Count -ge 1 -and $rp[-1] -eq 5000 -and $ntLines -eq 4 -and $r.log -notmatch 'error: no temperature readable') "lossb1 lap: no temp at all -> 5000 rpm (maxRpm) held on each of the 4 polls, no poll error (sets $($rp -join ','), lines $ntLines)"
    Test-That ($r.log -match 'ceiling: sensor loss: no temperature: every driven fan at full speed' -and $r.auto.ceiling.active -eq $true -and @($r.auto.fans)[0].rpm -eq 5000) "lossb1 lap: the ceiling line and fan-auto.json say full speed (fan-auto rpm $(@($r.auto.fans)[0].rpm))"
    $tl = @(Get-Content -LiteralPath (Join-Path $r.dir 'thermal-log.csv') -ErrorAction SilentlyContinue)
    Test-That ($tl.Count -ge 2 -and $tl[-1] -match ',1,,,,,"fan=5000rpm/-rpm/-C/') "lossb1 lap: the thermal log goes on with the ceiling row (got $($tl[-1]))"
    $d = New-Case 'loss-desk'
    $t = @(New-Temps 2 60 50) + @(1..3 | ForEach-Object { [ordered]@{ cpu = $null; gpu = $null; board = 40 } })
    $r = Invoke-Hdr $d (New-Fixture $d $t @{ control = $noLearn })
    Test-That ((Get-Sets $r.log 'System Fan #1')[-1] -eq 100 -and (Get-Sets $r.log 'CPU Optional Fan')[-1] -eq 100 -and $r.log -notmatch ' error:' -and $r.auto.ceiling.active -eq $true) "lossb1 desk: no temp at all -> every fan 100%, no poll error (case $((Get-Sets $r.log 'System Fan #1') -join ','))"

    # B2: a stored trim is clamped to the ACTIVE profile's learnUpPct / learnDownPct at use time and when the bound is lowered
    $d = New-Case 'trimclamp' @{ profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 80; learnDownPct = 2 } } }
    $seed = [ordered]@{ version = 1; resetAt = ''; trims = @{ Balanced = @{ 'CPU Optional Fan' = -10 } }; sens = @{}; tau = @{} }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ($seed | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 6 80 50) @{ cpuPowerW = 80 }) @('-SimStepSec', '15')
    $rad = Get-Row $r.status 'CPU Optional Fan'
    Test-That ([double]$rad.trimPct -eq -2 -and [double]$r.learn.trims.Balanced.'CPU Optional Fan' -eq -2 -and [double]$rad.curve[0][1] -eq 33) "trimclamp: a stored -10% trim under learnDownPct 2 runs and is kept as -2% (status $($rad.trimPct), file $($r.learn.trims.Balanced.'CPU Optional Fan'), first point $($rad.curve[0][1]))"
    Test-That ($r.log -match 'learn: trim CPU Optional Fan \(Balanced\) -10% -> -2%: inside the profile limits \+10% / -2%') 'trimclamp: the clamp is logged'
    $d = New-Case 'trimlower' @{ profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 80 } } }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ($seed | ConvertTo-Json -Depth 6), $utf8)
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 6 80 50) @{ cpuPowerW = 80; edits = @(@{ poll = 3; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 80; learnDownPct = 3 } } }) }) @('-SimStepSec', '15')
    $rad = Get-Row $r.status 'CPU Optional Fan'
    $iL = $r.log.IndexOf('learn: trim CPU Optional Fan (Balanced) -10% -> -3%'); $iE = $r.log.IndexOf('sim: config headers edited before poll 3')
    Test-That ($iE -ge 0 -and $iL -gt $iE -and [double]$rad.trimPct -eq -3 -and [double]$r.learn.trims.Balanced.'CPU Optional Fan' -eq -3) "trimlower: learnDownPct lowered 10 -> 3 mid run clamps the -10% trim to -3% (status $($rad.trimPct), file $($r.learn.trims.Balanced.'CPU Optional Fan'))"
    $d = New-Case 'lap-trimclamp' @{ intervalSec = 15; profiles = [pscustomobject]@{ Balanced = @{ cpuTargetC = 74; learnUpPct = 5 } } }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-learn.json'), ([ordered]@{ version = 1; resetAt = ''; trims = @{ Balanced = @{ fan = 20 } }; sens = @{}; tau = @{} } | ConvertTo-Json -Depth 6), $utf8)
    $sl = Join-Path $d 'load.json'; [System.IO.File]::WriteAllText($sl, (@{ load = @(); control = @() } | ConvertTo-Json -Depth 8), $utf8)
    $out = Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-SimTemps', '74,74,74', '-SimLoad', $sl)
    $la = Read-J (Join-Path $d 'fan-auto.json'); $lf = Read-J (Join-Path $d 'fan-learn.json')
    Test-That (@($la.fans)[0].trimRpm -eq 100 -and (Get-Rpm $out)[0] -eq 4100 -and [double]$lf.trims.Balanced.fan -eq 5) "trimclamp lap: a stored +20% laptop trim under learnUpPct 5 runs as +5% = +100 rpm (trimRpm $(@($la.fans)[0].trimRpm), sets $((Get-Rpm $out) -join ','), file $($lf.trims.Balanced.fan))"

    # B3 decisions: a profile pump speed only raises the pump; a pin never under the header's own min; a profile minPct 0 =
    # the fan's own min; Balanced holds the CPU at 75 C
    $d = New-Case 'pumpraise' @{ headers = @(@{ match = 'System Fan #4 / Pump'; role = 'pump'; pumpFixedPct = 100 }); profiles = [pscustomobject]@{ Night = @{ pump = @{ fixedPct = 60 } } } }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 50) @{ control = @(@{ poll = 0; json = @{ pin = 'Night'; learning = $false } }) })
    $ps = Get-Sets $r.log 'System Fan #4 / Pump'
    Test-That ($ps.Count -ge 1 -and @($ps | Where-Object { $_ -ne 100 }).Count -eq 0 -and $r.status.profile -eq 'Night') "pumpraise: Night pump 60% never lowers the owner's 100% (sets $($ps -join ','))"
    $d = New-Case 'pumpraise2' @{ headers = @(@{ match = 'System Fan #4 / Pump'; role = 'pump'; pumpFixedPct = 70 }) }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 50) @{ control = @(@{ poll = 0; json = @{ pin = 'Cool'; learning = $false } }) })
    Test-That ((Get-Sets $r.log 'System Fan #4 / Pump') -join ',' -eq '100') "pumpraise: Cool pump 100% raises the owner's 70% (sets $((Get-Sets $r.log 'System Fan #4 / Pump') -join ','))"
    $d = New-Case 'pinmin' @{ headers = @(@{ match = 'CPU Optional Fan'; role = 'radiator'; minPct = 40 }) }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 60 50) @{ control = @(@{ poll = 0; json = @{ pins = @{ 'CPU Optional Fan' = 20 }; learning = $false } }) })
    $rs = Get-Sets $r.log 'CPU Optional Fan'; $rr = Get-Row $r.status 'CPU Optional Fan'
    Test-That ($rs.Count -ge 1 -and @($rs | Where-Object { $_ -ne 40 }).Count -eq 0 -and [int]$rr.pct -eq 40 -and $rr.note -match 'held at the fan''s min 40%') "pinmin: a 20% pin on a 40% min radiator runs at 40% (sets $($rs -join ','), note $($rr.note))"
    $d = New-Case 'minzero' @{ headers = @(@{ match = 'CPU Optional Fan'; role = 'radiator'; minPct = 40 }); profiles = [pscustomobject]@{ Night = @{ radiator = @{ minPct = 0 } } } }
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 3 40 40) @{ control = @(@{ poll = 0; json = @{ pin = 'Night'; learning = $false } }) })
    $rs = Get-Sets $r.log 'CPU Optional Fan'; $rr = Get-Row $r.status 'CPU Optional Fan'
    Test-That ($rs.Count -ge 1 -and @($rs | Where-Object { $_ -lt 40 }).Count -eq 0 -and [int]$rr.minPct -eq 40) "minzero: a profile radiator minPct 0 keeps the fan's own 40% min (sets $($rs -join ','), status min $($rr.minPct))"
    $j = (Invoke-Script @('-Config', (Join-Path $d 'fan-curve.json'), '-ListProfiles')) | ConvertFrom-Json
    Test-That ([int]$j.profiles.Balanced.cpuTargetC -eq 75 -and [int]$j.profiles.Game.cpuTargetC -le 75 -and [int]$j.profiles.Cool.cpuTargetC -le 75 -and [int]$j.profiles.Night.cpuTargetC -eq 75) "balanced75: Balanced CPU target 75 C, Game and Cool not above it, a profile without one gets 75 (got $($j.profiles.Balanced.cpuTargetC) / $($j.profiles.Game.cpuTargetC) / $($j.profiles.Cool.cpuTargetC) / $($j.profiles.Night.cpuTargetC))"
    $d = New-Case 'balwarm'
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 12 78 50) @{ cpuPowerW = 80 }) @('-SimStepSec', '15')
    $tr = $r.learn.trims.Balanced.'CPU Optional Fan'
    Test-That ($null -ne $tr -and [double]$tr -gt 0) "balwarm: CPU 78 C on Balanced trims the radiator up, never down (trim $tr)"

    # 13b (rt gate) an autoProfile rule of a shape the app never writes ("profile": [], a hand edit) never stops the script:
    # the start, -ListProfiles and a hot reload all go on (the rule is skipped)
    $bad = [pscustomobject]@{ rules = @([pscustomobject]@{ profile = @(); processes = @('cs2') }) }
    $r = Invoke-Lap 'badrule' '70,70' @() @{ autoProfile = $bad }
    Test-That ((Get-Rpm $r.log).Count -ge 1 -and $r.log -notmatch 'Error formatting' -and $r.log -match 'profile: auto rule for  skipped') "badrule: a rule with profile [] is skipped, the fan loop runs (sets $((Get-Rpm $r.log) -join ','))"
    $lj = $null; try { $lj = (Invoke-Script @('-Config', (Join-Path $r.dir 'fan-curve.json'), '-ListProfiles')) | ConvertFrom-Json } catch {}
    Test-That ($null -ne $lj -and @($lj.profiles.PSObject.Properties).Count -eq 4 -and @($lj.auto.rules).Count -eq 0) 'badrule: -ListProfiles still prints the 4 profiles as JSON, the bad rule left out'
    $d = New-Case 'badrule-reload'
    $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 5 60 50) @{ edits = @(@{ poll = 2; autoProfile = $bad }); control = $noLearn })
    $iE = $r.log.IndexOf('sim: config headers edited before poll 2')
    Test-That ($iE -ge 0 -and $r.log -notmatch ' error' -and $r.log.Substring($iE) -match 'profile: settings read' -and $r.status.profile -eq 'Balanced') "badrule: a hot reload with the bad rule reads the settings, no error, Balanced runs (got $($r.status.profile))"

    # 13c (rt gate) a profile named like a dictionary member (Keys, Count, Values) is a profile like any other: the pin, the
    # lookup and the list never see the member instead of the name
    foreach ($kn in 'Keys', 'Count') {
        $pk = New-Object psobject; $pk | Add-Member -NotePropertyName $kn -NotePropertyValue ([pscustomobject]@{ cpuTargetC = 70; laptop = [pscustomobject]@{ offsetRpm = 500 } })
        $r = Invoke-Lap ('keys-' + $kn) '74,74' @(@{ poll = 0; json = @{ pin = 'Quiet'; learning = $false } }) @{ profiles = $pk }
        $r2 = Invoke-Lap ('keys-pin-' + $kn) '74,74' @(@{ poll = 0; json = @{ pin = $kn; learning = $false } }) @{ profiles = $pk }
        Test-That ((Get-Rpm $r.log)[0] -eq 3300 -and $r.auto.profile -eq 'Quiet' -and (Get-Rpm $r2.log)[0] -eq 4500 -and $r2.auto.profile -eq $kn -and $r.log -notmatch 'not a profile') "keys: a profile named $kn leaves the Quiet pin at 3300 rpm and runs itself when pinned (4000+500) (got $((Get-Rpm $r.log) -join ',') $($r.auto.profile) / $((Get-Rpm $r2.log) -join ',') $($r2.auto.profile))"
    }

    # 12 the app's side (FanCurveApp.exe, the newest build under app\bin): its profile list matches the script's
    # (twin), its commands write fan-control.json and the script obeys it, a bad profile is refused before saving
    $exe = Get-AppExe $root
    if (-not $exe) { $fails.Add('app: FanCurveApp.exe is not there and could not be built') } else {
        function Invoke-App([string[]]$argv) {
            $so = Join-Path $work ([guid]::NewGuid().ToString('N') + '.out')
            $p = Start-Process -FilePath $exe.FullName -ArgumentList @($argv | ForEach-Object { '"{0}"' -f ($_ -replace '"', '\"') }) -RedirectStandardOutput $so -RedirectStandardError ($so + '.err') -WindowStyle Hidden -PassThru
            $null = $p.Handle   # cached, so ExitCode is there after the exit
            if (-not $p.WaitForExit(60000)) { try { $p.Kill() } catch {}; $script:fails.Add('app timed out: ' + ($argv -join ' ')) }
            return @{ rc = $p.ExitCode; out = $(try { [System.IO.File]::ReadAllText($so) } catch { '' }) }
        }
        # key order differs between the two writers: compare sorted
        function ConvertTo-Canon($o) {
            if ($null -eq $o) { return $null }
            if ($o -is [System.Management.Automation.PSCustomObject]) { $m = [ordered]@{}; foreach ($k in @($o.PSObject.Properties.Name | Sort-Object)) { $m[$k] = ConvertTo-Canon $o.$k }; return $m }
            if ($o -is [array]) { return , @($o | ForEach-Object { ConvertTo-Canon $_ }) }
            if ($o -is [int] -or $o -is [long] -or $o -is [double] -or $o -is [decimal]) { return [double]$o }
            return $o
        }
        $d = Join-Path $work 'list'; $cfgL = Join-Path $d 'fan-curve.json'
        $sj = (Invoke-Script @('-Config', $cfgL, '-ListProfiles')) | ConvertFrom-Json
        $ar = Invoke-App @('--profile', 'list', '--json', '--config', $cfgL)
        $aj = $ar.out | ConvertFrom-Json
        $an = @($aj.profiles.PSObject.Properties.Name); $sn = @($sj.profiles.PSObject.Properties.Name)
        Test-That ($ar.rc -eq 0 -and ($an -join ',') -eq ($sn -join ',')) "twin: app and script list the same profiles in order (app $($an -join ','), script $($sn -join ','))"
        foreach ($n in $sn) {
            $x = (ConvertTo-Canon $sj.profiles.$n) | ConvertTo-Json -Depth 8 -Compress; $y = (ConvertTo-Canon $aj.profiles.$n) | ConvertTo-Json -Depth 8 -Compress
            Test-That ($x -eq $y) "twin: profile $n reads the same in the app and the script (app $y, script $x)"
        }
        Test-That ($aj.defaultProfile -eq $sj.defaultProfile -and [double]$aj.hardCeilingC -eq [double]$sj.hardCeilingC -and [double]$aj.gpuCeilingC -eq [double]$sj.gpuCeilingC -and $aj.learning -eq $sj.learning) 'twin: default profile, ceilings and learning match'

        # commands -> fan-control.json -> the script
        $d = New-Case 'appcli'; $cfgA = Join-Path $d 'fan-curve.json'
        $null = Invoke-Hdr $d (New-Fixture $d (New-Temps 1 50 40))   # fan-status.json: the headers the app may pin
        $r1 = Invoke-App @('--profile', 'quiet', '--config', $cfgA); $ctl = Read-J (Join-Path $d 'fan-control.json')
        Test-That ($r1.rc -eq 0 -and $ctl.pin -eq 'Quiet') "appcli: --profile quiet pins Quiet (rc $($r1.rc), pin $($ctl.pin))"
        $r1 = Invoke-App @('--profile', 'next', '--config', $cfgA); $ctl = Read-J (Join-Path $d 'fan-control.json')
        Test-That ($r1.rc -eq 0 -and $ctl.pin -eq 'Balanced') "appcli: --profile next after Quiet pins Balanced (got $($ctl.pin))"
        $r1 = Invoke-App @('--profile', 'auto', '--config', $cfgA); $ctl = Read-J (Join-Path $d 'fan-control.json')
        Test-That ($r1.rc -eq 0 -and $null -eq $ctl.pin) 'appcli: --profile auto clears the pin'
        $r1 = Invoke-App @('--profile', 'Turbo', '--config', $cfgA)
        Test-That ($r1.rc -eq 4) "appcli: an unknown profile is refused (rc $($r1.rc))"
        $r1 = Invoke-App @('--pin', 'system fan #1', '45', '--config', $cfgA); $r2 = Invoke-App @('--pin', 'Nope', '45', '--config', $cfgA); $r3 = Invoke-App @('--pin', 'System Fan #1', '10', '--config', $cfgA)
        $ctl = Read-J (Join-Path $d 'fan-control.json')
        Test-That ($r1.rc -eq 0 -and [int]$ctl.pins.'System Fan #1' -eq 45 -and $r2.rc -eq 4 -and $r3.rc -eq 2) "appcli: --pin takes a header (any case) at 20..100%; an unknown fan rc 4, 10% rc 2 (got $($r1.rc) $($r2.rc) $($r3.rc))"
        $r1 = Invoke-App @('--learning', 'off', '--config', $cfgA); $r2 = Invoke-App @('--profile', 'Game', '--config', $cfgA)
        $ctl = Read-J (Join-Path $d 'fan-control.json')
        Test-That ($ctl.learning -eq $false -and $ctl.pin -eq 'Game' -and [int]$ctl.pins.'System Fan #1' -eq 45) 'appcli: each command keeps the other choices (learning off, Game, the fan pin)'
        $r = Invoke-Hdr $d (New-Fixture $d (New-Temps 4 70 50))
        $case = Get-Row $r.status 'System Fan #1'
        Test-That ($r.auto.profile -eq 'Game' -and [int]$case.pct -eq 45 -and $r.auto.learning.on -eq $false) "appcli: the script runs Game, case pinned 45%, learning off (got $($r.auto.profile), $($case.pct)%, $($r.auto.learning.on))"
        $r1 = Invoke-App @('--profile', 'show', '--config', $cfgA)
        Test-That ($r1.rc -eq 0 -and $r1.out -match '(?m)^active Game' -and $r1.out -match '(?m)^fan pin System Fan #1 45%') "appcli: --profile show reports the active profile and the pin (got $($r1.out))"
        $r1 = Invoke-App @('--unpin', 'all', '--config', $cfgA); $r2 = Invoke-App @('--learning', 'reset', '--config', $cfgA)
        $ctl = Read-J (Join-Path $d 'fan-control.json')
        Test-That (@($ctl.pins.PSObject.Properties).Count -eq 0 -and [string]$ctl.resetLearnAt -match '^\d{4}-\d\d-\d\dT') 'appcli: --unpin all clears the pins; --learning reset stamps resetLearnAt'

        # profile save / delete through the app, read back by the script
        $r1 = Invoke-App @('--profile', 'save', 'Night', '{"cpuTargetC":88,"case":{"maxPct":40}}', '--config', $cfgA)
        $r2 = Invoke-App @('--profile', 'save', 'Bad', '{"cpuTargetC":120,"case":{"minPct":70,"maxPct":40}}', '--config', $cfgA)
        $r3 = Invoke-App @('--profile', 'save', 'auto', '{}', '--config', $cfgA)
        $sj = (Invoke-Script @('-Config', $cfgA, '-ListProfiles')) | ConvertFrom-Json
        Test-That ($r1.rc -eq 0 -and [int]$sj.profiles.Night.case.max -eq 40 -and [int]$sj.profiles.Night.cpuTargetC -eq 88) "appcli: --profile save Night reaches the script (rc $($r1.rc))"
        Test-That ($r2.rc -eq 3 -and $r2.out -match 'cpuTargetC 120 C is outside' -and $r2.out -match 'minPct 70 is above maxPct 40' -and $null -eq $sj.profiles.Bad -and $r3.rc -eq 3) "appcli: a bad profile and the name auto are refused, nothing saved (got $($r2.rc) $($r3.rc): $($r2.out))"
        Test-That (Test-Path -LiteralPath ($cfgA + '.bak')) 'appcli: a profile save keeps fan-curve.json.bak'
        $r1 = Invoke-App @('--profile', 'delete', 'night', '--config', $cfgA); $r2 = Invoke-App @('--profile', 'delete', 'Cool', '--config', $cfgA)
        $sj = (Invoke-Script @('-Config', $cfgA, '-ListProfiles')) | ConvertFrom-Json
        Test-That ($r1.rc -eq 0 -and $null -eq $sj.profiles.Night -and $r2.rc -eq 4) "appcli: delete removes Night; an unedited built-in has nothing to delete (got $($r1.rc) $($r2.rc))"
        # deleting a custom profile an auto rule and the default use: the rule keeps working (now Game), the default is Balanced
        $r1 = Invoke-App @('--profile', 'save', 'Lan', '{"cpuTargetC":70}', '--config', $cfgA)
        $cj = Get-Content -LiteralPath $cfgA -Raw | ConvertFrom-Json; $cj | Add-Member -NotePropertyName profile -NotePropertyValue 'Lan' -Force
        $cj | Add-Member -NotePropertyName autoProfile -NotePropertyValue ([pscustomobject]@{ enabled = $true; rules = @([pscustomobject]@{ profile = 'Lan'; processes = @('cs2') }) }) -Force
        [System.IO.File]::WriteAllText($cfgA, ($cj | ConvertTo-Json -Depth 10), $utf8)
        $r2 = Invoke-App @('--profile', 'delete', 'Lan', '--config', $cfgA)
        $sj = (Invoke-Script @('-Config', $cfgA, '-ListProfiles')) | ConvertFrom-Json
        Test-That ($r2.rc -eq 0 -and $sj.defaultProfile -eq 'Balanced' -and @($sj.auto.rules).Count -eq 1 -and @($sj.auto.rules)[0].profile -eq 'Game' -and @(@($sj.auto.rules)[0].processes) -contains 'cs2') "appcli: deleting Lan keeps its auto rule running (now Game) and the default falls to Balanced (got $($sj.defaultProfile), $(@($sj.auto.rules)[0].profile))"
    }
} finally {
    try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Stop } catch {}
}
if ($fails.Count -gt 0) { foreach ($f in $fails) { Write-Output "FAIL $f" }; Write-Output ("smart tests: {0} passed, {1} FAILED" -f $passed, $fails.Count); exit 1 }
Write-Output ("smart tests: {0} passed" -f $passed)
exit 0
