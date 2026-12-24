# v1.2.5 process tests: nothing the app or fan-curve.ps1 starts is left behind, hangs them, or piles up. Parts are ended by
# force at a bad moment and the programs, handles and threads counted before and after. Stub programs in a temp folder play
# razer-cli, HWiNFO and a hanging fan-curve.ps1; no hardware, no admin, no window, never the live install or its task. Every
# program these tests start is ended by its own id and start time (tests/shared.ps1). Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/process.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
param([string]$Script = '', [string]$App = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if (-not $Script) { $Script = Join-Path $root 'fan-curve.ps1' }
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-proc-' + [guid]::NewGuid().ToString('N')); New-Item -ItemType Directory -Path $work | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding($false)
$mine = New-Object System.Collections.Generic.List[object]   # every program started here: ended by its id at the end
. (Join-Path $root 'tests\shared.ps1')
# the marks the stubs wrote (<id>-<start>.pid), once there are $want or after $sec
function Wait-Pids([string]$dir, [int]$want, [double]$sec) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    do { $l = @(Get-ChildItem -LiteralPath $dir -Filter '*.pid' | ForEach-Object { $_.BaseName }); if ($l.Count -ge $want) { break }; Start-Sleep -Milliseconds 100 } while ($sw.Elapsed.TotalSeconds -lt $sec)
    return $l
}
function Test-Gone($ids, [double]$sec) { $sw = [Diagnostics.Stopwatch]::StartNew(); while (@($ids | Where-Object { Test-Alive $_ }).Count -gt 0) { if ($sw.Elapsed.TotalSeconds -gt $sec) { return $false }; Start-Sleep -Milliseconds 100 }; return $true }
function Start-Hidden([string]$file, [string[]]$argv, [string]$out) {
    $p = Start-Process -FilePath $file -ArgumentList @($argv | ForEach-Object { '"{0}"' -f $_ }) -RedirectStandardOutput $out -RedirectStandardError ($out + '.err') -WindowStyle Hidden -PassThru
    $null = $p.Handle; $mine.Add($p); return $p
}
function New-Dir([string]$n) { $d = Join-Path $work $n; New-Item -ItemType Directory -Force -Path $d | Out-Null; return $d }

try {
    # the stub: hangs with a second copy of itself while mode.txt beside it says "hang", else answers like razer-cli
    $bin = New-Dir 'bin'; $stub = Join-Path $bin 'razer-cli.exe'
    $src = 'using System; using System.Diagnostics; using System.IO; using System.Threading; class P { static int Main(string[] a) { string d = AppDomain.CurrentDomain.BaseDirectory;
        bool sleep = a.Length == 1 && a[0] == "sleep"; string m = Path.Combine(d, "mode.txt"); string mode = File.Exists(m) ? File.ReadAllText(m).Trim() : "";
        if (sleep || mode == "hang") { File.WriteAllText(Path.Combine(d, Process.GetCurrentProcess().Id + "-" + Process.GetCurrentProcess().StartTime.ToUniversalTime().Ticks + ".pid"), ""); if (!sleep) { var s = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "sleep"); s.UseShellExecute = false; s.CreateNoWindow = true; Process.Start(s); } Thread.Sleep(90000); return 0; }
        File.AppendAllText(Path.Combine(d, "calls.txt"), string.Join(" ", a) + "\n"); Console.WriteLine("Response Packet { status: 2, args: [0, 1, 40, 1]"); return mode == "bad" ? 3 : 0; } }'
    $src = $src.Replace('Console.WriteLine("Response', 'if (Process.GetCurrentProcess().ProcessName == "nvidia-smi") { Console.WriteLine("61"); return 0; } Console.WriteLine("Response')
    Add-Type -TypeDefinition $src -OutputAssembly $stub -OutputType ConsoleApplication
    function Set-Mode([string]$m) { [System.IO.File]::WriteAllText((Join-Path $bin 'mode.txt'), $m); Get-ChildItem -LiteralPath $bin -Filter '*.pid' | Remove-Item -Force }

    # ---- 1 the app ----
    $exe = $(if ($App) { $App } else { (Get-AppExe $root).FullName })
    if (-not $exe) { $fails.Add('app: FanCurveApp.exe is not there and could not be built') } else {
        $so = Join-Path $work 'pt.out'; $p = Start-Hidden $exe @('--process-test') $so
        if (-not $p.WaitForExit(110000)) { $p.Kill(); $fails.Add('app: --process-test timed out') }
        $ao = @([System.IO.File]::ReadAllLines($so)); foreach ($l in @($ao | Where-Object { $_ -like 'FAIL*' })) { $fails.Add('app: ' + $l) }
        $ao | Where-Object { $_ -match 'handles' } | ForEach-Object { Write-Output ('  ' + $_) }
        Test-That ($p.ExitCode -eq 0 -and $ao[-1] -match 'checks passed$') "app: --process-test passes (exit $($p.ExitCode), $($ao[-1]))"
        # a fan-curve.ps1 that hangs with a program of its own: ended at the limit; and with the app when that is ended by force
        $d = New-Dir 'restore'; [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), '{"backend":"razer"}', $utf8)
        [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.ps1'), "`$me = [Diagnostics.Process]::GetCurrentProcess(); [IO.File]::WriteAllText((Join-Path `$PSScriptRoot (`"`$PID-`$(`$me.StartTime.ToUniversalTime().Ticks).pid`")), '')`r`n& '$stub'`r`n", $utf8)
        Set-Mode 'hang'; $env:FANCURVE_TEST_MUTEX = 'proc-' + [guid]::NewGuid().ToString('N'); $env:FANCURVE_TEST_HELPERMS = '6000'
        $p = Start-Hidden $exe @('--task', 'restore-auto', '--config', (Join-Path $d 'fan-curve.json')) (Join-Path $work 'r1.out')
        $ids = @(Wait-Pids $bin 2 15) + @(Wait-Pids $d 1 1); $ended = $p.WaitForExit(20000)
        Test-That ($ended -and $p.ExitCode -eq 4 -and $ids.Count -eq 3 -and (Test-Gone $ids 3)) "app: a restore that hangs is given up at its limit, all 3 programs ended (ended $ended, exit $($p.ExitCode), programs $($ids.Count))"
        $env:FANCURVE_TEST_HELPERMS = $null; Set-Mode 'hang'; Get-ChildItem -LiteralPath $d -Filter '*.pid' | Remove-Item -Force
        $p = Start-Hidden $exe @('--task', 'restore-auto', '--config', (Join-Path $d 'fan-curve.json')) (Join-Path $work 'r2.out')
        $ids = @(Wait-Pids $bin 2 15) + @(Wait-Pids $d 1 1); $ran = @($ids | Where-Object { Test-Alive $_ }).Count
        $p.Kill(); $p.WaitForExit()
        Test-That ($ran -eq 3 -and (Test-Gone $ids 5)) "app: ended by force during a restore: its $ran programs end with it"
    }

    # ---- 2 the script: razer-cli that hangs ----
    $perr = $null; $ast = [System.Management.Automation.Language.Parser]::ParseFile($Script, [ref]$null, [ref]$perr)
    foreach ($fd in $ast.FindAll({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $false)) { . ([scriptblock]::Create($fd.Extent.Text)) }
    $logLines = New-Object System.Collections.Generic.List[string]
    function Write-Log([string]$m) { $script:logLines.Add($m) }
    $cfg = [pscustomobject]@{ pid = $null }; $script:razerCliPath = $stub; $script:jobApi = $null
    $script:razerWaitMs = 1500; $script:razerHung = 0; $script:razerNextAt = [datetime]::MinValue
    $waits = @(); $t = [Diagnostics.Stopwatch]::StartNew(); $all = @()
    for ($i = 0; $i -lt 5; $i++) {
        Set-Mode 'hang'; $script:razerNextAt = [datetime]::MinValue; $m = ''
        try { $null = Invoke-Razer @('fan', 'rpm', '3000') } catch { $m = $_.Exception.Message }
        $waits += [regex]::Match($m, 'next try in (\d+) s').Groups[1].Value; $all += @(Wait-Pids $bin 2 1)
    }
    Test-That (($waits -join ',') -eq '5,10,20,40,60' -and $all.Count -eq 10 -and (Test-Gone $all 3)) "razer-cli hangs: ended each time with its own program, the pause grows ($($waits -join ', ') s; $($all.Count) programs, none left)"
    $m = ''; $n0 = @(Wait-Pids $bin 1 0).Count; try { $null = Invoke-Razer @('fan', 'rpm', '3000') } catch { $m = $_.Exception.Message }
    Test-That ($m -match 'next try at' -and @(Wait-Pids $bin 1 0).Count -eq $n0) "during the pause no new one is started ($m)"
    Set-Mode 'ok'; $r = Invoke-Razer @('fan', 'auto') -Now
    Test-That ($r -match 'Response Packet' -and $script:razerHung -eq 0 -and $script:razerNextAt -eq [datetime]::MinValue) 'the restore on exit does not wait for the pause; an answer ends it'
    Test-That (@(Get-Content (Join-Path $bin 'calls.txt'))[-1] -eq 'auto fan auto') 'without a pid razer-cli is called as "auto fan ..."'
    # onExit fallback, slower than the fan runs, right after a hang: the exit restore is sent at once, no wait for the pause
    $cfg | Add-Member -NotePropertyName onExit -NotePropertyValue 'fallback' -Force; $script:fan = @{ name = 'razer'; hasAuto = $true }; $script:fanMin = 2000; $script:fanMax = 5000; $script:perHeader = $false; $script:ceil = $false; $DryRun = $false; $Calibrate = $false
    $fallbackRpm = 4000; $script:fanLow = 4600; $script:razerHung = 2; $script:razerNextAt = (Get-Date).AddSeconds(60); $m = ''; try { $null = Restore-FanOnExit } catch { $m = $_.Exception.Message }
    Test-That ($m -eq '' -and @(Get-Content (Join-Path $bin 'calls.txt'))[-1] -eq 'auto fan rpm 4000') "exit with onExit fallback during the pause: 4000 rpm is set at once (last call '$(@(Get-Content (Join-Path $bin 'calls.txt'))[-1])', $m)"
    # ... and only there: a slower speed of the running loop still waits for the pause
    $script:fanLow = 4600; $script:razerHung = 2; $script:razerNextAt = (Get-Date).AddSeconds(60); $n0 = @(Get-Content (Join-Path $bin 'calls.txt')).Count; $m = ''; try { Set-FanRpm 4000 $false } catch { $m = $_.Exception.Message }
    Test-That ($m -match 'next try at' -and @(Get-Content (Join-Path $bin 'calls.txt')).Count -eq $n0) "a slower speed while the loop runs waits for the pause ($m)"
    $script:razerHung = 0; $script:razerNextAt = [datetime]::MinValue; $cfg = [pscustomobject]@{ pid = $null }
    $st = Get-FanState; Test-That ($st.manual -and $st.rpm[0] -eq 4000) 'an answering razer-cli reads as before'
    Set-Mode 'bad'; $m = ''; try { $null = Invoke-Razer @('fan', 'auto') } catch { $m = $_.Exception.Message }
    Test-That ($m -eq 'razer-cli fan auto exit 3') "a failing razer-cli fails as before ($m)"
    Set-Mode 'ok'; for ($i = 0; $i -lt 5; $i++) { $null = Invoke-Razer @('fan', 'auto') }
    function Get-Count { [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [GC]::Collect(); $q = [System.Diagnostics.Process]::GetCurrentProcess(); return @($q.HandleCount, $q.Threads.Count) }
    $c0 = Get-Count; for ($i = 0; $i -lt 60; $i++) { $null = Invoke-Razer @('fan', 'auto') }; $c1 = Get-Count
    Write-Output ('  60 razer-cli calls: handles {0} -> {1}, threads {2} -> {3}' -f $c0[0], $c1[0], $c0[1], $c1[1])
    Test-That ($c1[0] - $c0[0] -le 15 -and $c1[1] - $c0[1] -le 3) "60 razer-cli calls: handles $($c0[0]) -> $($c1[0]), threads $($c0[1]) -> $($c1[1])"

    # ---- 2b nvidia-smi (the GPU temp when LibreHardwareMonitor reads none): the same limit and pause ----
    $nb = New-Dir 'nv'; Copy-Item -LiteralPath $stub -Destination (Join-Path $nb 'nvidia-smi.exe'); $path0 = $env:PATH; $env:PATH = $nb + ';' + $path0
    try {
        $script:gpuHw = @(); $script:nvWaitMs = 1500; $script:nvHung = 0; $script:nvNextAt = [datetime]::MinValue
        Test-That ((Get-GpuTemp) -eq 61) 'nvidia-smi answers: its GPU temp is read as before'
        [System.IO.File]::WriteAllText((Join-Path $nb 'mode.txt'), 'hang'); $waits = @()
        for ($i = 0; $i -lt 3; $i++) { $script:nvNextAt = [datetime]::MinValue; $g = Get-GpuTemp; $waits += [int][math]::Round(($script:nvNextAt - (Get-Date)).TotalSeconds) }
        $ids = @(Wait-Pids $nb 6 1); $t = [Diagnostics.Stopwatch]::StartNew(); $g2 = Get-GpuTemp
        Test-That ($null -eq $g -and ($waits -join ',') -eq '5,10,20' -and $ids.Count -eq 6 -and (Test-Gone $ids 3)) "nvidia-smi hangs: no GPU temp, ended each time with its own program, the pause grows ($($waits -join ', ') s; $($ids.Count) programs, none left)"
        Test-That ($null -eq $g2 -and $t.ElapsedMilliseconds -lt 500 -and @(Get-ChildItem $nb -Filter '*.pid').Count -eq 6) 'during its pause no new one is started and the fan loop does not wait'
        [System.IO.File]::WriteAllText((Join-Path $nb 'mode.txt'), 'ok'); $script:nvNextAt = [datetime]::MinValue
        Test-That ((Get-GpuTemp) -eq 61 -and $script:nvHung -eq 0) 'nvidia-smi answers again: read again, the pause starts over'
    } finally { $env:PATH = $path0 }

    # ---- 3 the real script: ended by force while razer-cli hangs; stopped the normal way: the fan back to auto ----
    $d = New-Dir 'loop'; $c = Get-Content -LiteralPath (Join-Path $root 'fan-curve.example.json') -Raw | ConvertFrom-Json
    foreach ($kv in @(@('backend', 'razer'), @('razerCli', $stub), @('ambientEnabled', $false), @('intervalSec', 1))) { $c | Add-Member -NotePropertyName $kv[0] -NotePropertyValue $kv[1] -Force }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.json'), ($c | ConvertTo-Json -Depth 8), $utf8)
    $run = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Script, '-Config', (Join-Path $d 'fan-curve.json'))
    $env:FANCURVE_TEST_MUTEX = 'proc-' + [guid]::NewGuid().ToString('N'); Set-Mode 'hang'
    $p = Start-Hidden 'powershell.exe' $run (Join-Path $work 'l1.out'); $ids = @(Wait-Pids $bin 2 30); $ran = @($ids | Where-Object { Test-Alive $_ }).Count
    $p.Kill(); $p.WaitForExit()
    Test-That ($ran -eq 2 -and (Test-Gone $ids 5)) "script ended by force while razer-cli hangs: both programs end with it ($ran running before)"
    Set-Mode 'ok'; Remove-Item -LiteralPath (Join-Path $bin 'calls.txt') -Force -ErrorAction SilentlyContinue
    $p = Start-Hidden 'powershell.exe' $run (Join-Path $work 'l2.out')
    $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.Elapsed.TotalSeconds -lt 40 -and -not ((Test-Path (Join-Path $bin 'calls.txt')) -and (Get-Content (Join-Path $bin 'calls.txt') -Raw) -match 'fan rpm')) { Start-Sleep -Milliseconds 300 }
    [System.IO.File]::WriteAllText((Join-Path $d 'fan-curve.stop'), 'stop'); $ended = $p.WaitForExit(30000)
    $calls = @(Get-Content (Join-Path $bin 'calls.txt') -ErrorAction SilentlyContinue)
    Test-That ($ended -and @($calls | Where-Object { $_ -match 'fan rpm' }).Count -ge 1 -and $calls[-1] -match 'fan auto') "script stopped: it had set the fan, its last call puts it back to auto (ended $ended, last: $($calls[-1]))"

    # ---- 4 HWiNFO started by the script ends with it, and is not started again and again ----
    if (Get-Process -Name 'HWiNFO64' -ErrorAction SilentlyContinue) { Write-Output '  HWiNFO runs on this PC: its part is left out' } else {
        $hb = New-Dir 'hw'; $hw = Join-Path $hb 'HWiNFO64.exe'; Copy-Item -LiteralPath $stub -Destination $hw; [System.IO.File]::WriteAllText((Join-Path $hb 'mode.txt'), 'hang')
        $cfg = [pscustomobject]@{ hwinfoExe = $hw; hwinfoRestartHours = 11 }
        $script:hwStarted = $null; $script:hwProc = $null; $script:hwJob = $null; $script:hwFails = 0; $script:hwNextAt = [datetime]::MinValue; $script:hwGoodAt = [datetime]::MinValue; $script:hwBadAt = $null
        function Read-HwInfo { if ($script:hwAnswers) { $script:hwGoodAt = Get-Date; return @{ cpuTemp = 60.0; cpuLoad = 5.0 } }; return $null }   # never the PC's own shared memory
        $script:hwAnswers = $true
        Start-HwInfo; $ids = @(Wait-Pids $hb 2 10)
        Start-HwInfo; Test-That ($ids.Count -eq 2 -and @(Get-ChildItem $hb -Filter '*.pid').Count -eq 2) 'HWiNFO runs: no second copy'
        # nobody read it for 6 min (ThrottleStop is the CPU source), it answers when asked: not hung
        $script:hwStarted = (Get-Date).AddMinutes(-6); $script:hwGoodAt = [datetime]::MinValue; Start-HwInfo; Start-HwInfo
        Test-That (@($ids | Where-Object { Test-Alive $_ }).Count -eq 2 -and $script:hwFails -eq 0) 'HWiNFO answers but no one read it for 6 min: it stays up'
        # one missed answer after a long gap is not a hang either; no answer for 5 min is
        $script:hwAnswers = $false; $script:hwGoodAt = (Get-Date).AddMinutes(-60); Start-HwInfo
        Test-That (@($ids | Where-Object { Test-Alive $_ }).Count -eq 2) 'one missed answer after a gap of an hour: it stays up'
        $script:hwBadAt = (Get-Date).AddMinutes(-5); Start-HwInfo
        Test-That ((Test-Gone $ids 3) -and @($logLines | Where-Object { $_ -match 'HWiNFO gave no reading for 5 min and was ended; started again in 2 min' }).Count -eq 1) 'HWiNFO gives no reading for 5 min: ended with its own program, started again in 2 min'
        Start-HwInfo; Test-That (@(Get-ChildItem $hb -Filter '*.pid').Count -eq 2) 'not started again before the pause is over'
        $gaps = @(); for ($i = 0; $i -lt 6; $i++) {
            $script:hwNextAt = [datetime]::MinValue; Get-ChildItem $hb -Filter '*.pid' | Remove-Item -Force
            Start-HwInfo; $l = @(Wait-Pids $hb 2 10); $script:hwProc.Kill(); $null = $script:hwProc.WaitForExit(3000); Start-HwInfo
            $gaps += [int][math]::Round(($script:hwNextAt - (Get-Date)).TotalMinutes); if (-not (Test-Gone $l 3)) { $gaps += -1 }
        }
        Test-That (($gaps -join ',') -eq '4,8,16,32,60,60') "HWiNFO that keeps ending: the pause grows ($($gaps -join ', ') min)"
    }

    # ---- 5 a room-temperature fetch that hangs: never a second one beside it, and it is let go of ----
    $ambOn = $true; $locSet = $true; $sim = $false; $ambEvery = 0; $ambTimeoutSec = -5; $ambUrl = ''; $ambFetch = { [System.Threading.Thread]::Sleep(6000) }
    $script:ambPs = $null; $script:ambStuck = $null; $script:ambNextAt = [datetime]::MinValue; $script:ambFailed = $false
    $r0 = @(Get-Runspace).Count; $max = 0; $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt 3) { Update-Ambient; $max = [math]::Max($max, @(Get-Runspace).Count - $r0); Start-Sleep -Milliseconds 50 }
    $ambOn = $true; $ambFetch = { 1 }; $sw.Restart(); while ($sw.Elapsed.TotalSeconds -lt 12 -and $script:ambStuck) { Update-Ambient; Start-Sleep -Milliseconds 100 }
    if ($script:ambPs) { $script:ambPs.Dispose(); $script:ambPs = $null }
    Test-That ($max -eq 1 -and $null -eq $script:ambStuck -and @(Get-Runspace).Count -le $r0 + 1) "a hanging fetch: at most $max beside the loop in 3 s of polls, let go of when it ends"
}
finally {
    foreach ($p in $mine) { try { if (-not $p.HasExited) { $p.Kill() } } catch {} }
    # a stub still there: only the one that wrote the mark
    foreach ($f in @(Get-ChildItem -LiteralPath $work -Recurse -Filter '*.pid' -ErrorAction SilentlyContinue)) { Stop-Marked $f.BaseName }
    $env:FANCURVE_TEST_MUTEX = $null; $env:FANCURVE_TEST_HELPERMS = $null
    Start-Sleep -Milliseconds 300; try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch {}
}
if ($fails.Count -gt 0) { Write-Output ('FAILED {0} of {1}:' -f $fails.Count, ($fails.Count + $passed)); $fails | ForEach-Object { Write-Output ('  - ' + $_) }; exit 1 }
Write-Output ('process: {0} checks passed' -f $passed)
exit 0
