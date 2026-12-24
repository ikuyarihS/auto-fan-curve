# What the test files share (dot-sourced, runs nothing): whose program a process is, and the built app.
# A program is known by its mark "<id>-<start time in UTC ticks>", which it writes itself: Windows gives the id of an ended
# program to the next one, so an id alone (or an id and a name) can be somebody else's by now. The id and the exact start
# time never belong to two programs; while the handle taken here is open the id cannot move on either.
function Get-Mark([System.Diagnostics.Process]$p) { return ('{0}-{1}' -f $p.Id, $p.StartTime.ToUniversalTime().Ticks) }
# the running program a mark belongs to (its handle held), $null when it ended, is another one, or the mark is not whole
function Get-Marked([string]$mark) {
    $m = [regex]::Match($mark, '^(\d+)-(\d+)$'); if (-not $m.Success) { return $null }
    try {
        $p = [System.Diagnostics.Process]::GetProcessById([int]$m.Groups[1].Value); $null = $p.Handle
        if (-not $p.HasExited -and (Get-Mark $p) -eq $mark) { return $p }
        $p.Dispose()
    } catch {}
    return $null
}
function Test-Alive([string]$mark) { $p = Get-Marked $mark; if ($null -eq $p) { return $false }; $p.Dispose(); return $true }
function Stop-Marked([string]$mark) { $p = Get-Marked $mark; if ($null -ne $p) { try { $p.Kill(); $null = $p.WaitForExit(5000) } catch {}; $p.Dispose() } }

# the newest FanCurveApp.exe under app\bin (a FileInfo); built here first when there is none or it is older than the app's
# sources, with no build server left running. $null (and the build's last lines printed) when the build fails
function Get-AppExe([string]$root) {
    $app = Join-Path $root 'app'; $bin = Join-Path $app 'bin'
    $dll = { param($e) [System.IO.File]::GetLastWriteTimeUtc((Join-Path $e.DirectoryName 'FanCurveApp.dll')) }   # the exe is only the host, the dll holds the code
    $find = { if (Test-Path -LiteralPath $bin) { Get-ChildItem -LiteralPath $bin -Recurse -Filter 'FanCurveApp.exe' | Sort-Object { & $dll $_ } -Descending | Select-Object -First 1 } }
    $exe = & $find
    $dirs = @($app) + @(Get-ChildItem -LiteralPath $app -Directory | Where-Object { $_.Name -notin @('bin', 'obj', 'publish') } | ForEach-Object { $_.FullName; Get-ChildItem -LiteralPath $_.FullName -Directory -Recurse | ForEach-Object { $_.FullName } })
    $src = ($dirs | ForEach-Object { Get-ChildItem -LiteralPath $_ -File } | Where-Object { $_.Extension -in @('.cs', '.csproj', '.xaml', '.ico', '.manifest', '.props', '.targets') } | Measure-Object -Property LastWriteTimeUtc -Maximum).Maximum
    if ($exe -and (& $dll $exe) -ge $src) { return $exe }
    $env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'; $env:DOTNET_NOLOGO = '1'; $env:DOTNET_CLI_USE_MSBUILD_SERVER = '0'
    $out = @(& dotnet build $app -c Release -nologo -v q -m:4 -p:UseSharedCompilation=false -nodeReuse:false)
    if ($LASTEXITCODE -eq 0) { return (& $find) }
    $out | Select-Object -Last 5 | ForEach-Object { Write-Host $_ }
    return $null
}
