# v1.2.3 indoor (room) temp estimate tests: fan-curve.ps1's own Get-IndoorParams, Read-AmbientCache and
# Get-IndoorEstimate (loaded from its source, never copied), then the whole script in sim mode (its log line
# ambient=indoor X C) and the app's twin (FanCurveApp.exe --room-estimate, the Room (est.) value the dashboard shows
# while the Room-temp floor is on; with ambientEnabled false the dashboard shows "-" and it prints roomTempC).
# Deterministic: no network, no LLM, no hardware; every config and ambient.json is written to a temp folder in the shape
# the app and Set-Ambient write them (never the real install).
# Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/room.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
# Pass criteria (each one a check below), formula indoor = clamp(min(outdoor + roomRiseC, roomTempC), 10, 40):
#   - defaults (roomTempC 24, roomRiseC 4), Hanoi location: outdoor 16 -> 20, 24 -> 24, 30 -> 24, 35 -> 24 (known);
#   - ambient.json 3 h old (stale) and no ambient.json (missing): roomTempC 24, not known (the thermal check compares
#     the CPU temp as it is), the why names the cause; an ambient.json of another place, or with no location set, is not
#     read (script and app); one dated 30 min ahead of the clock is not used (script and app), one 5 min ahead is; an
#     'at' with no UTC offset is local time (script and app: 5 min old -> 20, known; this check is only non-vacuous on
#     a PC whose UTC offset is not 0);
#   - ambientEnabled false with a fresh 16 C reading: roomTempC 24, not known; the script logs ambient=off and the app
#     prints source=roomTempC; ambientEnabled " true " (a padded string) is on in both (16 -> 20, known) and " False "
#     off in both; Get-CfgOn itself (one rule for boostEnabled, rampDownEnabled and ambientEnabled through Test-CfgOn,
#     the app's ReactiveStore.ScriptOn rule): missing, null, true, "true" / " true " / "\tTRUE\n" (trimmed, any case),
#     1 and 1.0 = on; false, " false ", "yes", "1", 0, 2 and [true] = off; roomTempFixed (Get-IndoorParams) by the same
#     rule, missing and null = off;
#   - the app's three on/off readers agree with Get-CfgOn on every one of those ambientEnabled values (a fresh 16 C
#     reading beside each config): Settings (ReactiveStore.Load, --location show prints ambient=on / off) and the
#     dashboard's DriveParams (--room-estimate prints room=20.0 source=outdoor when on, room=24.0 source=roomTempC when
#     off);
#   - a location whose latitude / longitude are strings ("21.0", "105.82"): read by the script, the app's estimate and
#     the app's Settings reader (--location show prints lat=21 lon=105.82, not no location);
#   - a high room value: roomTempC 32 (or the older indoorSetpointC 32) with 16 / 16.9 C outside -> 20 / 20.9;
#   - string-valued keys read as the script's [double] cast reads them, in the script and the app alike: roomTempC "28"
#     with roomRiseC "2", outdoor 16 -> 18; roomTempC "27" with outdoorNudge "0" -> fixed 27;
#   - a fixed room wins: roomTempFixed true, " True " or 1 (roomTempC 27, outdoor 16) -> 27, "yes" is not fixed (-> 20);
#     the older outdoorNudge 0 (roomTempC 26, outdoor 30) -> 26; a 1.2.2 config (roomTempC 26, outdoorNudge 0.6,
#     outdoorNudgeMaxC 6) is auto: 16 -> 20;
#   - roomRiseC 3: 16 -> 19; for outdoor 0..40 C in 0.5 C steps (defaults): indoor <= outdoor + 4 and <= 24, 24 from
#     outdoor 20 up;
#   - the whole script (-SimTemps, dry run, a temp config copy): its ambient= note logs the same value (16, 30, stale,
#     missing, fixed, fixed " True ", roomTempFixed "yes", other place, no location, ahead, no-offset at, ambient off
#     (ambient=off), padded " true " and " False ", string location, string keys), and the app's --room-estimate prints
#     the same value for every fixture.
param([string]$Only = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$Script = Join-Path $root 'fan-curve.ps1'
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-Run([string]$s) { return (-not $Only -or @($Only -split ',') -contains $s) }
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }

$perr = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
if ($perr -and $perr.Count -gt 0) { Write-Output ('setup error: {0} does not parse: {1}' -f $Script, $perr[0].Message); exit 2 }
foreach ($fn in 'Get-IndoorParams', 'Get-IndoorEstimate', 'Read-AmbientCache', 'Test-CfgOn', 'Get-CfgOn') {
    $fd = $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq $fn }, $false) | Select-Object -First 1
    if (-not $fd) { Write-Output "setup error: $fn not found in fan-curve.ps1"; exit 2 }
    . ([scriptblock]::Create($fd.Extent.Text))
}
$invC = [System.Globalization.CultureInfo]::InvariantCulture
$script:logLines = New-Object System.Collections.Generic.List[string]
function Write-Log([string]$msg) { $script:logLines.Add($msg) }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-room-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

# Hanoi, as the app writes it (location { name, latitude, longitude }) and as the script quantizes it (2 decimals)
$lat = 21.0; $lon = 105.82
# the fixtures: name, extra config keys, outdoor C ($null = no ambient.json), age of the reading in minutes, expected
# room, expected known
$fx = @(
    @{ n = 'out16'; keys = @{}; out = 16.0; age = 5; room = 20.0; known = $true }
    @{ n = 'out24'; keys = @{}; out = 24.0; age = 5; room = 24.0; known = $true }
    @{ n = 'out30'; keys = @{}; out = 30.0; age = 5; room = 24.0; known = $true }
    @{ n = 'out35'; keys = @{}; out = 35.0; age = 5; room = 24.0; known = $true }
    @{ n = 'stale'; keys = @{}; out = 16.0; age = 180; room = 24.0; known = $false; why = 'min old' }
    @{ n = 'missing'; keys = @{}; out = $null; age = 0; room = 24.0; known = $false; why = 'no outdoor temp' }
    @{ n = 'otherplace'; keys = @{}; out = 16.0; age = 5; room = 24.0; known = $false; place = @(48.85, 2.35) }
    @{ n = 'noplace'; keys = @{}; out = 16.0; age = 5; room = 24.0; known = $false; noloc = $true }
    @{ n = 'ahead'; keys = @{}; out = 16.0; age = -30; room = 24.0; known = $false; why = 'ahead' }
    @{ n = 'ahead5'; keys = @{}; out = 16.0; age = -5; room = 20.0; known = $true }
    @{ n = 'nooffset'; keys = @{}; out = 16.0; age = 5; room = 20.0; known = $true; atLocal = $true }
    @{ n = 'ambientoff'; keys = @{ ambientEnabled = $false }; out = 16.0; age = 5; room = 24.0; known = $false; why = 'ambientEnabled is false'; off = $true }
    @{ n = 'ambpadded'; keys = @{ ambientEnabled = ' true ' }; out = 16.0; age = 5; room = 20.0; known = $true }
    @{ n = 'ambpaddedoff'; keys = @{ ambientEnabled = ' False ' }; out = 16.0; age = 5; room = 24.0; known = $false; why = 'ambientEnabled is false'; off = $true }
    @{ n = 'strloc'; keys = @{ location = [ordered]@{ name = 'Hanoi'; latitude = '21.0'; longitude = '105.82' } }; out = 16.0; age = 5; room = 20.0; known = $true }
    @{ n = 'strings'; keys = @{ roomTempC = '28'; roomRiseC = '2' }; out = 16.0; age = 5; room = 18.0; known = $true; ini = 'min\(outdoor \+ 2 C, roomTempC 28 C\)' }
    @{ n = 'strnudge'; keys = @{ roomTempC = '27'; outdoorNudge = '0' }; out = 16.0; age = 5; room = 27.0; known = $true; ini = 'fixed room 27 C' }
    @{ n = 'room32'; keys = @{ roomTempC = 32 }; out = 16.0; age = 5; room = 20.0; known = $true }
    @{ n = 'setpoint32'; keys = @{ indoorSetpointC = 32 }; out = 16.9; age = 5; room = 20.9; known = $true }
    @{ n = 'fixed'; keys = @{ roomTempC = 27; roomTempFixed = $true }; out = 16.0; age = 5; room = 27.0; known = $true }
    @{ n = 'fixedstr'; keys = @{ roomTempC = 27; roomTempFixed = ' True ' }; out = 16.0; age = 5; room = 27.0; known = $true }
    @{ n = 'fixed1'; keys = @{ roomTempC = 27; roomTempFixed = 1 }; out = 16.0; age = 5; room = 27.0; known = $true }
    @{ n = 'fixedyes'; keys = @{ roomTempC = 27; roomTempFixed = 'yes' }; out = 16.0; age = 5; room = 20.0; known = $true; ini = 'min\(outdoor \+ 4 C, roomTempC 27 C\)' }
    @{ n = 'nudge0'; keys = @{ roomTempC = 26; outdoorNudge = 0 }; out = 30.0; age = 5; room = 26.0; known = $true }
    @{ n = 'v122'; keys = @{ roomTempC = 26; outdoorNudge = 0.6; outdoorNudgeMaxC = 6 }; out = 16.0; age = 5; room = 20.0; known = $true }
    @{ n = 'rise3'; keys = @{ roomRiseC = 3 }; out = 16.0; age = 5; room = 19.0; known = $true }
)
# a fixture's roomTempFixed as the script reads it (Test-CfgOn; missing = off)
function Test-FixedKey($f) { return ($null -ne $f.keys.roomTempFixed -and [bool](Test-CfgOn $f.keys.roomTempFixed)) }
# the on/off values (as JSON text, "k" = the key) and what the one rule makes of each; "{}" = the key missing
$onCases = @(
    @('{}', $true), @('{"k":null}', $true), @('{"k":true}', $true), @('{"k":false}', $false), @('{"k":"true"}', $true),
    @('{"k":" true "}', $true), @('{"k":"\tTRUE\n"}', $true), @('{"k":" false "}', $false), @('{"k":"yes"}', $false),
    @('{"k":"1"}', $false), @('{"k":1}', $true), @('{"k":1.0}', $true), @('{"k":0}', $false), @('{"k":2}', $false), @('{"k":[true]}', $false))
function New-Fixture($f) {
    $dir = Join-Path $work $f.n; New-Item -ItemType Directory -Path $dir | Out-Null
    $c = [ordered]@{ backend = 'auto'; onExit = 'auto'; intervalSec = 3; avgSamples = 4; hysteresisC = 3; minRpm = 2600; maxRpm = 5000; fallbackRpm = 4000
        curve = @(@(50, 2600), @(60, 3000), @(68, 3500), @(74, 4000), @(80, 4600), @(86, 5000)); ambientEnabled = $true; ambientBaseC = 28; ambientRpmPerC = 100
        locationMode = 'manual'; location = [ordered]@{ name = 'Hanoi'; latitude = $lat; longitude = $lon } }
    foreach ($k in $f.keys.Keys) { $c[$k] = $f.keys[$k] }
    if ($f.noloc) { $c.Remove('location') }
    $cfgPath = Join-Path $dir 'fan-curve.json'
    ($c | ConvertTo-Json -Depth 5) | Set-Content -LiteralPath $cfgPath -Encoding utf8
    if ($null -ne $f.out) {
        $pl = $(if ($f.place) { $f.place } else { @($lat, $lon) })
        # Set-Ambient's shape: tempC, humidity, at (ToString('o')), name, latitude, longitude, source
        # atLocal: the local time with no UTC offset (a hand-edited or another tool's file)
        $atS = $(if ($f.atLocal) { (Get-Date).AddMinutes(-[double]$f.age).ToString('yyyy-MM-ddTHH:mm:ss.fffffff', $invC) } else { (Get-Date).AddMinutes(-[double]$f.age).ToString('o') })
        $o = [ordered]@{ tempC = [double]$f.out; humidity = 92; at = $atS; name = 'Hanoi'; latitude = [math]::Round($pl[0], 2); longitude = [math]::Round($pl[1], 2); source = 'open-meteo outdoor' }
        ($o | ConvertTo-Json) | Set-Content -LiteralPath (Join-Path $dir 'ambient.json') -Encoding utf8
    }
    return $cfgPath
}
# the script's values Get-IndoorEstimate reads, from a config as the script's main body sets them
function Get-ScriptEstimate([string]$cfgPath) {
    $cfg = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
    $p = Get-IndoorParams $cfg
    $script:indoorSetC = [double]$p.room; $script:roomRiseC = [double]$p.rise; $script:roomFixed = [bool]$p.fixed
    # ambientEnabled through the script's own Get-CfgOn (it reads this $cfg)
    $script:ambOn = [bool](Get-CfgOn 'ambientEnabled'); $script:ambStaleSec = 7200; $script:amb = $null
    $script:locLatQ = [math]::Round([double]$cfg.location.latitude, 2); $script:locLonQ = [math]::Round([double]$cfg.location.longitude, 2)
    $script:ambCachePath = Join-Path (Split-Path -Parent $cfgPath) 'ambient.json'
    Read-AmbientCache
    return (Get-IndoorEstimate (Get-Date))
}

$paths = @{}
try {
    foreach ($f in $fx) { $paths[$f.n] = New-Fixture $f }

    # ---- 1 the script's functions ----
    if (Test-Run 'fn') {
        foreach ($f in $fx) {
            $e = Get-ScriptEstimate $paths[$f.n]
            Test-That ([double]$e.room -eq [double]$f.room -and [bool]$e.known -eq [bool]$f.known) "fn $($f.n): room $($e.room) known $($e.known), want $($f.room) $($f.known) ($($e.basis))"
            if ($f.why) { Test-That ([string]$e.why -match [regex]::Escape($f.why)) "fn $($f.n): why '$($e.why)' should name '$($f.why)'" }
        }
        # a cold day stays cold whatever room value the config carries: 16 C outside gives 20 C
        foreach ($k in 'roomTempC', 'indoorSetpointC') {
            foreach ($rv in 26, 32, 40) {
                $p = Get-IndoorParams ([pscustomobject]@{ $k = $rv })
                $script:indoorSetC = [double]$p.room; $script:roomRiseC = [double]$p.rise; $script:roomFixed = [bool]$p.fixed; $script:ambOn = $true; $script:ambStaleSec = 7200
                $script:amb = @{ tempC = 16.0; at = (Get-Date) }
                $e = Get-IndoorEstimate (Get-Date)
                Test-That ([double]$e.room -eq 20.0) "fn: $k $rv with 16 C outside gives $($e.room), want 20 (never absurdly above outside when cold)"
            }
        }
        # the sweep: cold tracks the outdoor temp + 4, hot holds the AC temp 24
        $p = Get-IndoorParams ([pscustomobject]@{})
        $script:indoorSetC = [double]$p.room; $script:roomRiseC = [double]$p.rise; $script:roomFixed = [bool]$p.fixed; $script:ambOn = $true
        $bad = @()
        for ($o = 0.0; $o -le 40.0; $o += 0.5) {
            $script:amb = @{ tempC = $o; at = (Get-Date) }
            $r = [double](Get-IndoorEstimate (Get-Date)).room
            $want = [math]::Max(10.0, [math]::Min($o + 4.0, 24.0))
            if (($r -ne [math]::Round($want, 1)) -or ($o -ge 6 -and $r -gt $o + 4.0 + 1e-9) -or ($r -gt 24.0) -or ($o -ge 20 -and $r -ne 24.0)) { $bad += "$o->$r" }
        }
        Test-That ($bad.Count -eq 0) "fn sweep 0..40 C: off the formula at $($bad -join ', ')"
        Test-That ($p.room -eq 24.0 -and $p.rise -eq 4.0 -and -not $p.fixed) "fn defaults: roomTempC $($p.room) roomRiseC $($p.rise) fixed $($p.fixed), want 24 4 false"
        # ranges: roomTempC 10..40 (logged by the main body), roomRiseC 0..10, roomTempFixed "yes" is off (Test-CfgOn)
        $p = Get-IndoorParams ([pscustomobject]@{ roomTempC = 55; roomRiseC = 25; roomTempFixed = 'yes' })
        Test-That ($p.room -eq 40.0 -and $p.raw -eq 55.0 -and $p.rise -eq 10.0 -and -not $p.fixed) "fn ranges: room $($p.room) raw $($p.raw) rise $($p.rise) fixed $($p.fixed), want 40 55 10 false"
        # Get-CfgOn: one rule for every switch key, the app's ReactiveStore.ScriptOn rule (values as ConvertFrom-Json gives them)
        foreach ($k in 'boostEnabled', 'rampDownEnabled', 'ambientEnabled') {
            foreach ($c in $onCases) {
                $cfg = $c[0].Replace('"k"', '"' + $k + '"') | ConvertFrom-Json
                $on = Get-CfgOn $k
                Test-That ($on -is [bool] -and $on -eq $c[1]) "fn Get-CfgOn $k $($c[0]): $on, want $($c[1])"
            }
        }
        # roomTempFixed by the same rule, but missing or null = off (not fixed)
        foreach ($c in $onCases) {
            $want = $(if ($c[0] -eq '{}' -or $c[0] -eq '{"k":null}') { $false } else { $c[1] })
            $p = Get-IndoorParams ($c[0].Replace('"k"', '"roomTempFixed"') | ConvertFrom-Json)
            Test-That ($p.fixed -is [bool] -and $p.fixed -eq $want) "fn roomTempFixed $($c[0]): fixed $($p.fixed), want $want"
        }
    }

    # ---- 2 the whole script: the ambient= note of a sim run (dry run, the temp config copy, its own log) ----
    if (Test-Run 'script') {
        foreach ($n in 'out16', 'out30', 'stale', 'missing', 'fixed', 'setpoint32', 'otherplace', 'noplace', 'ahead', 'nooffset', 'ambientoff', 'ambpadded', 'ambpaddedoff', 'strloc', 'strings', 'strnudge', 'fixedstr', 'fixedyes') {
            $f = $fx | Where-Object { $_.n -eq $n }
            $cp = $paths[$n]; $log = Join-Path (Split-Path -Parent $cp) 'fan-curve.log'
            $null = & powershell -NoProfile -ExecutionPolicy Bypass -File $Script -Config $cp -SimTemps '50,50' -SimStepSec 3
            if ($f.off) {
                # ambientEnabled false: no room floor, every poll logs ambient=off (the estimate is roomTempC, not known)
                $offLn = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Where-Object { $_ -match ' ambient=off ' })
                $indLn = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Where-Object { $_ -match ' ambient=indoor ' })
                Test-That ($offLn.Count -ge 1 -and $indLn.Count -eq 0) "script $n`: want ambient=off on every poll, got $($offLn.Count) off and $($indLn.Count) indoor lines"
                continue
            }
            $ln = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Where-Object { $_ -match ' ambient=indoor (\d+\.\d)C ' })
            $got = $(if ($ln.Count -gt 0 -and $ln[-1] -match ' ambient=indoor (\d+\.\d)C ') { [double]::Parse($Matches[1], $invC) } else { $null })
            Test-That ($null -ne $got -and $got -eq [double]$f.room) "script $n`: logged ambient=indoor $got, want $($f.room) ($(@($ln | Select-Object -Last 1)))"
            $ini = @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Where-Object { $_ -match 'ambient floor uses the indoor estimate' })
            $wantIni = $(if ($f.ini) { $f.ini } elseif (Test-FixedKey $f) { 'fixed room 27 C' } else { 'min\(outdoor \+ 4 C, roomTempC (24|32) C\)' })
            Test-That ($ini.Count -ge 1 -and $ini[-1] -match $wantIni) "script $n`: start line should state the formula ($wantIni), got $(@($ini | Select-Object -Last 1))"
        }
    }

    # ---- 3 the app's twin: FanCurveApp.exe --room-estimate (the Room (est.) value) equals the script's for every fixture ----
    if (Test-Run 'app') {
        $exe = Get-ChildItem -LiteralPath (Join-Path $root 'app\bin') -Recurse -Filter 'FanCurveApp.exe' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if (-not $exe) { $fails.Add('app: FanCurveApp.exe not built (dotnet build app -c Release)') } else {
            foreach ($f in $fx) {
                # a WinExe: run it with its stdout redirected to a file (as tests/smart.tests.ps1 does) and wait for it
                $so = Join-Path $work ($f.n + '.app.out')
                $pr = Start-Process -FilePath $exe.FullName -ArgumentList @('--room-estimate', ('"{0}"' -f $paths[$f.n])) -RedirectStandardOutput $so -RedirectStandardError ($so + '.err') -WindowStyle Hidden -PassThru
                $null = $pr.Handle
                if (-not $pr.WaitForExit(60000)) { try { $pr.Kill() } catch {}; $fails.Add("app $($f.n): timed out") }
                $out = $(try { [System.IO.File]::ReadAllText($so).Trim() } catch { '' })
                $got = $(if ($out -match 'room=(\d+\.\d)') { [double]::Parse($Matches[1], $invC) } else { $null })
                $src = $(if ((Test-FixedKey $f) -or ($null -ne $f.keys.outdoorNudge -and $f.keys.outdoorNudge -eq 0)) { 'fixed' } elseif ($f.known) { 'outdoor' } else { 'roomTempC' })
                Test-That ($null -ne $got -and $got -eq [double]$f.room -and $out -match "source=$src\b") "app $($f.n): '$out', want room=$($f.room) source=$src"
            }
            # the Settings reader (ReactiveStore.Load, via --location show) reads a string latitude / longitude as the
            # script does: the location set, not none; nested location { } and the flat keys alike
            $flat = Join-Path $work 'strflat.json'
            ([ordered]@{ ambientEnabled = $true; latitude = '21.0'; longitude = '105.82'; locationName = 'Hanoi' } | ConvertTo-Json) | Set-Content -LiteralPath $flat -Encoding utf8
            foreach ($lc in @(@('strloc', $paths['strloc']), @('strflat', $flat))) {
                $so = Join-Path $work ($lc[0] + '.loc.out')
                $pr = Start-Process -FilePath $exe.FullName -ArgumentList @('--location', 'show', '--config', ('"{0}"' -f $lc[1])) -RedirectStandardOutput $so -RedirectStandardError ($so + '.err') -WindowStyle Hidden -PassThru
                $null = $pr.Handle
                if (-not $pr.WaitForExit(60000)) { try { $pr.Kill() } catch {}; $fails.Add("app location $($lc[0]): timed out") }
                $out = $(try { [System.IO.File]::ReadAllText($so).Trim() } catch { '' })
                Test-That ($out -match 'name="Hanoi" lat=21(\.0+)? lon=105\.82\b') "app location $($lc[0]): '$out', want name=`"Hanoi`" lat=21 lon=105.82"
            }
            # the app's on/off readers against Get-CfgOn, every ambientEnabled value of $onCases: Settings (ReactiveStore.Load,
            # --location show: ambient=on / off) and the dashboard's DriveParams (--room-estimate: with a fresh 16 C reading
            # beside the config, room=20.0 source=outdoor when on, room=24.0 source=roomTempC when off)
            $ci = 0
            foreach ($c in $onCases) {
                $ci++; $dir = Join-Path $work ('on' + $ci); New-Item -ItemType Directory -Path $dir | Out-Null
                Copy-Item -LiteralPath (Join-Path (Split-Path -Parent $paths['out16']) 'ambient.json') -Destination (Join-Path $dir 'ambient.json')
                $kv = $c[0].Replace('"k"', '"ambientEnabled"').TrimEnd('}').Substring(1)
                $json = '{' + $kv + $(if ($kv.Length -gt 0) { ',' } else { '' }) + ' "locationMode": "manual", "location": { "name": "Hanoi", "latitude": 21.0, "longitude": 105.82 } }'
                $cp = Join-Path $dir 'fan-curve.json'
                [System.IO.File]::WriteAllText($cp, $json, (New-Object System.Text.UTF8Encoding($false)))
                $cfg = Get-Content -LiteralPath $cp -Raw | ConvertFrom-Json
                $sOn = [bool](Get-CfgOn 'ambientEnabled')
                Test-That ($sOn -eq $c[1]) "on $($c[0]): Get-CfgOn ambientEnabled $sOn, want $($c[1])"
                $want = $(if ($c[1]) { 'on' } else { 'off' })
                $so = Join-Path $dir 'loc.out'
                $pr = Start-Process -FilePath $exe.FullName -ArgumentList @('--location', 'show', '--config', ('"{0}"' -f $cp)) -RedirectStandardOutput $so -RedirectStandardError ($so + '.err') -WindowStyle Hidden -PassThru
                $null = $pr.Handle
                if (-not $pr.WaitForExit(60000)) { try { $pr.Kill() } catch {}; $fails.Add("app location on $($c[0]): timed out") }
                $out = $(try { [System.IO.File]::ReadAllText($so).Trim() } catch { '' })
                Test-That ($out -match "\bambient=$want\b") "app location show $($c[0]): '$out', want ambient=$want (Get-CfgOn: $sOn)"
                $so = Join-Path $dir 'est.out'
                $pr = Start-Process -FilePath $exe.FullName -ArgumentList @('--room-estimate', ('"{0}"' -f $cp)) -RedirectStandardOutput $so -RedirectStandardError ($so + '.err') -WindowStyle Hidden -PassThru
                $null = $pr.Handle
                if (-not $pr.WaitForExit(60000)) { try { $pr.Kill() } catch {}; $fails.Add("app room-estimate on $($c[0]): timed out") }
                $out = $(try { [System.IO.File]::ReadAllText($so).Trim() } catch { '' })
                $wantRe = $(if ($c[1]) { 'room=20\.0 source=outdoor\b' } else { 'room=24\.0 source=roomTempC\b' })
                Test-That ($out -match $wantRe) "app room-estimate $($c[0]): '$out', want $wantRe (Get-CfgOn: $sOn)"
            }
        }
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

if ($fails.Count -gt 0) { foreach ($x in $fails) { Write-Output "FAIL $x" }; Write-Output ('room tests: {0} passed, {1} failed' -f $passed, $fails.Count); exit 1 }
Write-Output ('room tests: {0} passed' -f $passed)
exit 0
