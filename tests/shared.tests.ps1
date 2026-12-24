# v1.2.5 tests of tests/shared.ps1: a program that took over an old process id is never counted as a test's own and never
# ended, and the app is built when it is not there or older than its sources (on a copy of app/ in a temp folder). No
# hardware, no admin, no window, never the live install. Run from the repo root:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests/shared.tests.ps1
# Exit 0 = every check passed (prints the count); exit 1 = a check failed (each failure printed).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$fails = New-Object System.Collections.Generic.List[string]; $passed = 0
function Test-That([bool]$ok, [string]$what) { if ($ok) { $script:passed++ } else { $script:fails.Add($what) } }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('afc-shared-' + [guid]::NewGuid().ToString('N')); New-Item -ItemType Directory -Path $work | Out-Null
. (Join-Path $root 'tests\shared.ps1')
$p = $null
try {
    # ---- 1 whose program it is: a hidden powershell plays the stranger that got the id of an ended one ----
    $p = Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile', '-Command', 'Start-Sleep 120' -WindowStyle Hidden -PassThru; $null = $p.Handle
    $mark = Get-Mark $p; $old = '{0}-{1}' -f $p.Id, ($p.StartTime.ToUniversalTime().Ticks - 1)
    foreach ($m in $old, "$($p.Id)", '', "$($p.Id)-") { Stop-Marked $m; Test-That (-not (Test-Alive $m) -and -not $p.HasExited) "the id alone or with another start time ('$($m -replace '^\d+', '<id>')') is not ours: not counted, not ended" }
    Test-That (Test-Alive $mark) 'its own mark: counted'
    Stop-Marked $mark
    Test-That ($p.WaitForExit(5000) -and -not (Test-Alive $mark)) 'its own mark: ended, then not counted any more'

    # ---- 2 no test file goes by an id or a name of its own, and each one that runs the app gets it from Get-AppExe ----
    foreach ($f in (Get-ChildItem -LiteralPath (Join-Path $root 'tests') -Filter '*.tests.ps1' | Where-Object { $_.Name -ne 'shared.tests.ps1' })) {
        $t = [System.IO.File]::ReadAllText($f.FullName)
        Test-That ($t -notmatch 'GetProcessById|GetProcessesByName|Stop-Process|taskkill') "$($f.Name): counts and ends programs only by their mark or a handle it holds"
        $loose = @([regex]::Matches($t, '(?m)^.*Start-Process .*-PassThru.*$\r?\n.*$') | Where-Object { $_.Value -notmatch '-Wait\b' -and $_.Value -notmatch '\$null = \$\w+\.Handle' })
        Test-That ($loose.Count -eq 0) "$($f.Name): the handle of every program it starts and waits for is held ($(@($loose | ForEach-Object { $_.Value.Trim() }) -join ' / '))"
        if ($t -match "FanCurveApp\.exe'|--process-test|\`$exe\b") { Test-That ($t -match 'Get-AppExe \$root' -and $t -notmatch 'not built \(') "$($f.Name): builds the app itself when needed" }
    }

    # ---- 3 the app: built when there is none, left alone when it is new, built again when a source is newer ----
    $copy = Join-Path $work 'app'; New-Item -ItemType Directory -Path $copy | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $copy 'FanCurveApp.csproj'), '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>' + ([regex]::Match([System.IO.File]::ReadAllText((Join-Path $root 'app\FanCurveApp.csproj')), '<TargetFramework>([^<]+)<').Groups[1].Value) + '</TargetFramework><AssemblyName>FanCurveApp</AssemblyName></PropertyGroup></Project>')
    $cs = Join-Path $copy 'P.cs'; [System.IO.File]::WriteAllText($cs, 'class P { static void Main() { System.Console.Write("one"); } }')
    $a = Get-AppExe $work; $said = $(if ($a) { (& $a.FullName) } else { '' })
    Test-That ($said -eq 'one') "no app: built ('$said')"
    if ($a) {
        $dll = Join-Path $a.DirectoryName 'FanCurveApp.dll'; $t0 = [System.IO.File]::GetLastWriteTimeUtc($dll); $sw = [Diagnostics.Stopwatch]::StartNew(); $b = Get-AppExe $work
        Test-That ($b.FullName -eq $a.FullName -and [System.IO.File]::GetLastWriteTimeUtc($dll) -eq $t0 -and $sw.ElapsedMilliseconds -lt 2000) "newer than its sources: not built again ($($sw.ElapsedMilliseconds) ms)"
        [System.IO.File]::WriteAllText($cs, 'class P { static void Main() { System.Console.Write("two"); } }')
        $c = Get-AppExe $work; $said = $(if ($c) { (& $c.FullName) } else { '' })
        Test-That ($said -eq 'two') "older than a source: built again ('$said')"
        [System.IO.File]::WriteAllText($cs, 'class P {')
        Test-That ($null -eq (Get-AppExe $work 6>$null)) 'a build that fails gives no app, never the old one'
    }
}
finally {
    if ($null -ne $p -and -not $p.HasExited) { $p.Kill() }
    Start-Sleep -Milliseconds 300; try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch {}
}
if ($fails.Count -gt 0) { Write-Output ('FAILED {0} of {1}:' -f $fails.Count, ($fails.Count + $passed)); $fails | ForEach-Object { Write-Output ('  - ' + $_) }; exit 1 }
Write-Output ('shared: {0} checks passed' -f $passed)
exit 0
