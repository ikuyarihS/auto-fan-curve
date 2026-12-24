using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net.Http;
using System.Text.Json;
using System.Threading.Tasks;

namespace FanCurveApp
{
    // Updates from GitHub Releases, the RecBox flow: the app checks releases/latest at start and on Check for updates,
    // shows the newer version, downloads the release zip (auto-fan-curve-<version>.zip), swaps the files the running copy uses
    // and starts again: the exe's folder, plus fan-curve.ps1 and its helpers where they live (next to the exe in the zip
    // layout, or up to five folders above it, e.g. the repo root when the app runs from app\publish). The app never opens a
    // browser: a release with no auto-fan-curve zip only gets a status-line message.
    //   FanCurveApp.exe --update   prints "update current=<v> latest=<v|none> newer=true|false asset=<zip|none> install=release|split|app"
    //   env FANCURVE_UPDATE_FEED=<json file>   tests: read that releases/latest JSON instead of the network
    public static class UpdateService
    {
        public const string Repo = "ikuyarihS/auto-fan-curve";
        public const string LatestApi = "https://api.github.com/repos/" + Repo + "/releases/latest";
        public const string ReleasesPage = "https://github.com/" + Repo + "/releases/latest";

        public sealed class Release { public Version Version; public string Tag = "", Page = ReleasesPage, AssetUrl = "", AssetName = ""; }

        // the csproj <Version> (the release workflow sets it from the tag), as major.minor.patch
        public static Version Current
        {
            get { var v = typeof(UpdateService).Assembly.GetName().Version ?? new Version(0, 0, 0); return new Version(v.Major, v.Minor, Math.Max(0, v.Build)); }
        }

        public static Version ParseTag(string tag)
        {
            var t = (tag ?? "").Trim().TrimStart('v', 'V');
            return Version.TryParse(t, out var v) ? new Version(v.Major, v.Minor, Math.Max(0, v.Build)) : null;
        }

        // the check's own timeout (the zip download keeps NewHttp's 5 minutes): v1.0.0 used 5 minutes here too, so a
        // stalled request kept the window's check running with nothing shown
        public const int CheckTimeoutSec = 15;

        // tests: FANCURVE_UPDATE_FEED=<json file> | fail (a network error); FANCURVE_UPDATE_DELAYMS=<ms> holds a stubbed check
        public static async Task<Release> CheckAsync()
        {
            string json;
            var stub = Environment.GetEnvironmentVariable("FANCURVE_UPDATE_FEED");
            if (!string.IsNullOrEmpty(stub))
            {
                if (int.TryParse(Environment.GetEnvironmentVariable("FANCURVE_UPDATE_DELAYMS"), out var ms) && ms > 0) await Task.Delay(Math.Min(ms, 30000));
                if (stub == "fail") throw new HttpRequestException("network unreachable");
                json = await File.ReadAllTextAsync(stub);
            }
            else using (var http = NewHttp(TimeSpan.FromSeconds(CheckTimeoutSec))) json = await http.GetStringAsync(LatestApi);
            return Parse(json);
        }

        public static Release Parse(string json)
        {
            using (var d = JsonDocument.Parse(json))
            {
                var r = d.RootElement;
                var rel = new Release();
                if (r.TryGetProperty("tag_name", out var t) && t.ValueKind == JsonValueKind.String) rel.Tag = t.GetString();
                if (r.TryGetProperty("html_url", out var h) && h.ValueKind == JsonValueKind.String) rel.Page = h.GetString();
                rel.Version = ParseTag(rel.Tag);
                if (r.TryGetProperty("assets", out var a) && a.ValueKind == JsonValueKind.Array)
                    foreach (var x in a.EnumerateArray())
                    {
                        var n = x.TryGetProperty("name", out var nn) && nn.ValueKind == JsonValueKind.String ? nn.GetString() : "";
                        if (!n.StartsWith("auto-fan-curve-", StringComparison.OrdinalIgnoreCase) || !n.EndsWith(".zip", StringComparison.OrdinalIgnoreCase)) continue;
                        rel.AssetName = n;
                        rel.AssetUrl = x.TryGetProperty("browser_download_url", out var u) && u.ValueKind == JsonValueKind.String ? u.GetString() : "";
                        break;
                    }
                return rel;
            }
        }

        public static bool IsNewer(Release r) => r?.Version != null && r.Version > Current;

        // one short reason for the window's "Could not check: <reason>"
        public static string Reason(Exception e)
        {
            while ((e is AggregateException || e is System.Reflection.TargetInvocationException) && e.InnerException != null) e = e.InnerException;
            switch (e)
            {
                case TaskCanceledException _: return $"GitHub did not answer within {CheckTimeoutSec} s";
                case TimeoutException _: return $"GitHub did not answer within {CheckTimeoutSec} s";
                case HttpRequestException h when h.StatusCode != null: return $"GitHub answered {(int)h.StatusCode} {h.StatusCode}";
                case HttpRequestException h: return h.Message.Length > 0 ? h.Message : "no connection to GitHub";
                case JsonException _: return "the release feed is not valid JSON";
                case FileNotFoundException f: return "the feed file is missing (" + Path.GetFileName(f.FileName ?? "") + ")";
                default: return e.Message.Length > 0 ? e.Message : e.GetType().Name;
            }
        }

        // the folder of the running exe: Update now always swaps it (release zip layout or app\publish)
        public static string InstallDir() => AppContext.BaseDirectory.TrimEnd('\\', '/');

        // the folder that holds the fan-curve.ps1 this copy runs with: next to the exe or up to five folders above it (the
        // same walk Program.FindScript and TaskControl use, so app\publish finds the repo root); null when none is found
        public static string ScriptDir() => ScriptDirFrom(InstallDir());

        public static string ScriptDirFrom(string exeDir)
        {
            var up = new DirectoryInfo(exeDir);
            for (int i = 0; up != null && i < 6; i++, up = up.Parent)
                if (File.Exists(Path.Combine(up.FullName, "fan-curve.ps1"))) return up.FullName.TrimEnd('\\', '/');
            return null;
        }

        // release = fan-curve.ps1 next to the exe (the zip layout); split = above it (app\publish under the repo); app = none found
        public static string Layout()
        {
            var s = ScriptDir();
            return s == null ? "app" : string.Equals(s, InstallDir(), StringComparison.OrdinalIgnoreCase) ? "release" : "split";
        }

        static HttpClient NewHttp(TimeSpan? timeout = null)
        {
            var c = new HttpClient { Timeout = timeout ?? TimeSpan.FromMinutes(5) };
            c.DefaultRequestHeaders.UserAgent.ParseAdd("auto-fan-curve/" + Current);
            return c;
        }

        // downloads the zip into <exe folder>\_update, unpacks it and starts the hidden swap script: it waits for this process to
        // end, copies the app files over the exe's folder and fan-curve.ps1, install-task.ps1, fan-curve.example.json and lhm\
        // over the folder that holds fan-curve.ps1 (your fan-curve.json is not in the zip, so it is never replaced; in the
        // split layout the files there are backed up to <stage>\_root-backup first) and starts the app again; null when the
        // swap started, else the reason it did not. ready: awaited right before the swap starts (the app then ends within the
        // 60 s the swap waits for it); false = the app is closing, no swap
        internal static Action<ProcessStartInfo> StartSwap = psi => Process.Start(psi)?.Dispose();   // a test puts its own here
        public static async Task<string> DownloadAndSwapAsync(Release r, IProgress<string> progress, Func<Task<bool>> ready = null)
        {
            var dir = InstallDir();
            var scripts = ScriptDir() ?? dir;
            if (string.IsNullOrEmpty(r.AssetUrl)) return "the release has no auto-fan-curve zip";
            var work = Path.Combine(dir, "_update");
            var stage = Path.Combine(work, r.Tag + "-" + DateTime.Now.ToString("yyyyMMddHHmmss"));
            Directory.CreateDirectory(stage);
            var zip = Path.Combine(work, r.AssetName);
            progress?.Report("Downloading " + r.AssetName + "...");
            using (var http = NewHttp())
            using (var s = await http.GetStreamAsync(r.AssetUrl))
            using (var f = File.Create(zip)) await s.CopyToAsync(f);
            ZipFile.ExtractToDirectory(zip, stage, true);
            if (!File.Exists(Path.Combine(stage, "FanCurveApp.exe"))) return "the downloaded zip has no FanCurveApp.exe";
            // _update keeps only this download: older zips and stage folders (earlier updates) go
            PruneUpdateDir(work, stage, zip);
            var ps1 = Path.Combine(work, "swap.ps1");
            File.WriteAllText(ps1, SwapScript);
            var exe = Path.Combine(dir, "FanCurveApp.exe");
            var psi = new ProcessStartInfo("powershell.exe",
                $"-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{ps1}\" -WaitPid {Environment.ProcessId} -From \"{stage}\" -To \"{dir}\" -Scripts \"{scripts}\" -Exe \"{exe}\"")
            { UseShellExecute = false, CreateNoWindow = true };
            // not in a job (Helper): it has to outlive this app. It ends by itself: 60 s for the app, then the copy
            if (ready != null && !await ready()) return "the app is closing";
            StartSwap(psi);
            var where = string.Equals(scripts, dir, StringComparison.OrdinalIgnoreCase) ? "" : " (app in " + dir + ", fan-curve.ps1 in " + scripts + ")";
            progress?.Report("Installing " + r.Tag + where + ", the app starts again in a moment.");
            return null;
        }

        // the swap: wait for the app to exit, copy the release (robocopy, 2 retries), log to _update\swap.log ("swap done"
        // last), start the app again. A file the running fan task holds open (lhm\LibreHardwareMonitorLib.dll, loaded by its
        // powershell) cannot be replaced and robocopy exits 8+: when every file of that step is then byte-equal (SHA-256) to
        // the release copy the step counts as copied; a held file that differs fails the swap (below).
        // /IS /IT /IM: every file of the release is copied, also one robocopy rates "same" (equal size and time stamp),
        // "tweaked" (attributes differ) or "modified" (Windows 11: equal size and time stamp, other content, e.g. a changed
        // fan-curve.ps1 of the same length extracted with the zip's time), so no old file survives a swap.
        // Fail-closed: when the app (-WaitPid) still runs after the 60 s wait, nothing is copied and swap.log ends with
        // "swap FAILED: ... still running"; a robocopy exit of 8 or more (16+ always; 8-15 unless every file of the step is
        // byte-equal in the target) stops the swap at once, swap.log ends with "swap FAILED <code>" (never "swap done") and
        // the app is not started again (no restart into a mixed install).
        // -Scripts = the folder of fan-curve.ps1 when it is not the exe's folder (app\publish under the repo): the app files go
        // to -To, fan-curve.ps1, install-task.ps1, fan-curve.example.json and lhm\ go to -Scripts (no stray copy next to the exe);
        // before that copy the files there it overwrites (those three, tracked in the repo, and lhm\, which is gitignored:
        // it comes from the release zip or a local build, so git cannot restore it) are backed up to
        // <stage>\_root-backup in _update (the stage is excluded from the app copy, so the backup never lands next to the exe)
        const string SwapScript = @"param([int]$WaitPid, [string]$From, [string]$To, [string]$Scripts, [string]$Exe)
$log = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) 'swap.log'
Set-Content -LiteralPath $log -Value ""swap from $From"" -Encoding utf8
if ($WaitPid -gt 0) {
    try { Wait-Process -Id $WaitPid -Timeout 60 -ErrorAction SilentlyContinue } catch {}
    if (Get-Process -Id $WaitPid -ErrorAction SilentlyContinue) {
        Add-Content -LiteralPath $log -Value ""swap FAILED: the app (pid $WaitPid) is still running after 60 s, nothing copied""
        exit 1
    }
}
$opt = @('/IS', '/IT', '/IM', '/R:2', '/W:1', '/NP', '/NJH', '/NJS')
$own = @('fan-curve.ps1', 'install-task.ps1', 'fan-curve.example.json')
function Get-Sha([string]$p) {
    try { $s = [IO.File]::Open($p, 'Open', 'Read', 'ReadWrite, Delete') } catch { return $null }
    try { return [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($s)) } finally { $s.Dispose() }
}
function Test-Copied([string]$src, [string]$dst, [string[]]$names, [string[]]$xf, [string[]]$xd) {
    if (-not (Test-Path -LiteralPath $src)) { return $false }
    if ($names) { $files = @($names | ForEach-Object { Join-Path $src $_ } | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | ForEach-Object { Get-Item -LiteralPath $_ }) }
    else { $files = @(Get-ChildItem -LiteralPath $src -Recurse -File -Force | Where-Object { $xf -notcontains $_.Name } | Where-Object { $p = $_.FullName; -not @($xd | Where-Object { $_ -and $p.StartsWith($_.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase) }).Count }) }
    if ($files.Count -eq 0) { return $false }
    $root = $src.TrimEnd('\')
    foreach ($f in $files) {
        $d = Join-Path $dst $f.FullName.Substring($root.Length).TrimStart('\')
        if (-not (Test-Path -LiteralPath $d -PathType Leaf)) { return $false }
        $a = Get-Sha $f.FullName
        if (-not $a -or $a -ne (Get-Sha $d)) { return $false }
    }
    return $true
}
function Copy-Step([string]$label, [string]$src, [string]$dst, [string[]]$names, [string[]]$xf, [string[]]$xd) {
    $a = @($src, $dst) + @($names | Where-Object { $_ })
    if (-not $names) { $a += '/E' }
    if ($xf) { $a += @('/XF') + $xf }
    if ($xd) { $a += @('/XD') + $xd }
    & robocopy @a @opt | Out-File -LiteralPath $log -Append -Encoding utf8
    $code = $LASTEXITCODE
    Add-Content -LiteralPath $log -Value ""robocopy $label exit $code""
    if ($code -ge 8) {
        if ($code -lt 16 -and (Test-Copied $src $dst $names $xf $xd)) {
            Add-Content -LiteralPath $log -Value ""robocopy $($label): every file it could not replace (held open, e.g. lhm\ loaded by the fan task) is byte-equal to the release, counted as copied""
            return
        }
        Add-Content -LiteralPath $log -Value ""swap FAILED $code""; exit $code
    }
}
if ($Scripts -and ($Scripts.TrimEnd('\') -ne $To.TrimEnd('\'))) {
    $bak = Join-Path $From '_root-backup'
    try {
        New-Item -ItemType Directory -Force -Path $bak -ErrorAction Stop | Out-Null
        foreach ($f in $own) { $p = Join-Path $Scripts $f; if (Test-Path -LiteralPath $p) { Copy-Item -LiteralPath $p -Destination $bak -Force -ErrorAction Stop } }
        if (Test-Path -LiteralPath (Join-Path $Scripts 'lhm')) { Copy-Item -LiteralPath (Join-Path $Scripts 'lhm') -Destination $bak -Recurse -Force -ErrorAction Stop }
        Add-Content -LiteralPath $log -Value ""backup $Scripts -> $bak""
    } catch {
        Add-Content -LiteralPath $log -Value ""swap FAILED: backup of $Scripts to $bak failed, nothing copied: $($_.Exception.Message)""
        exit 1
    }
    Copy-Step ""app -> $To"" $From $To $null $own @((Join-Path $From 'lhm'), $bak)
    Copy-Step ""script -> $Scripts"" $From $Scripts $own $null $null
    if (Test-Path -LiteralPath (Join-Path $From 'lhm')) { Copy-Step ""lhm -> $Scripts\lhm"" (Join-Path $From 'lhm') (Join-Path $Scripts 'lhm') $null $null $null }
} else {
    Copy-Step 'app' $From $To $null $null $null
}
Add-Content -LiteralPath $log -Value 'swap done'
if ($Exe -and (Test-Path -LiteralPath $Exe)) { Start-Process -FilePath $Exe }
";

        // _update is the app's own temp area: every stage folder and zip but the kept ones is deleted (swap.ps1 and swap.log
        // stay, both are rewritten on each update). keepStage/keepZip null = the newest stage folder / zip. Returns the count removed.
        public static int PruneUpdateDir(string work, string keepStage, string keepZip)
        {
            // only the app's own _update folder is ever pruned: any other path is refused, nothing is deleted
            var leaf = Path.GetFileName((work ?? "").TrimEnd('\\', '/'));
            if (!string.Equals(leaf, "_update", StringComparison.OrdinalIgnoreCase))
                throw new ArgumentException("refused: " + work + " is not an _update folder");
            if (!Directory.Exists(work)) return 0;
            var di = new DirectoryInfo(work);
            keepStage = keepStage ?? di.GetDirectories().OrderByDescending(d => d.LastWriteTimeUtc).Select(d => d.FullName).FirstOrDefault();
            keepZip = keepZip ?? di.GetFiles("*.zip").OrderByDescending(f => f.LastWriteTimeUtc).Select(f => f.FullName).FirstOrDefault();
            int n = 0;
            foreach (var d in di.GetDirectories())
                if (!string.Equals(d.FullName.TrimEnd('\\'), (keepStage ?? "").TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
                    try { d.Delete(true); n++; } catch { }
            foreach (var f in di.GetFiles("*.zip"))
                if (!string.Equals(f.FullName, keepZip ?? "", StringComparison.OrdinalIgnoreCase))
                    try { f.Delete(); n++; } catch { }
            return n;
        }

        public static int Cli(string[] a)
        {
            // --update prune <_update folder>: keep only the newest zip and stage folder (tests; the update does this itself)
            if (a.Length > 2 && a[1] == "prune")
            {
                try { Console.WriteLine("pruned " + PruneUpdateDir(Path.GetFullPath(a[2]), null, null)); return 0; }
                catch (Exception e) { Console.WriteLine("prune failed: " + e.Message); return 1; }
            }
            try
            {
                var r = CheckAsync().GetAwaiter().GetResult();
                Console.WriteLine($"update current={Current} latest={(r.Version == null ? "none" : r.Version.ToString())} newer={(IsNewer(r) ? "true" : "false")}" +
                    $" asset={(r.AssetName.Length > 0 ? r.AssetName : "none")} install={Layout()}");
                return 0;
            }
            catch (Exception e) { Console.WriteLine("update check failed: " + e.Message); return 1; }
        }
    }
}
