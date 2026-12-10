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
    // shows the newer version, downloads the release zip (auto-fan-curve-<version>.zip), swaps the install folder and starts
    // again. Only a release install (FanCurveApp.exe next to fan-curve.ps1, the zip layout) swaps itself; a build from source
    // (app\publish) only learns that a newer release exists and gets a link to its page.
    //   FanCurveApp.exe --update   prints "update current=<v> latest=<v|none> newer=true|false asset=<zip|none> install=release|source"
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

        // a release install: the exe sits next to fan-curve.ps1; only that folder swaps itself
        public static string InstallDir()
        {
            var dir = AppContext.BaseDirectory.TrimEnd('\\', '/');
            return File.Exists(Path.Combine(dir, "fan-curve.ps1")) ? dir : null;
        }

        static HttpClient NewHttp(TimeSpan? timeout = null)
        {
            var c = new HttpClient { Timeout = timeout ?? TimeSpan.FromMinutes(5) };
            c.DefaultRequestHeaders.UserAgent.ParseAdd("auto-fan-curve/" + Current);
            return c;
        }

        // downloads the zip into <install>\_update, unpacks it and starts the hidden swap script: it waits for this process to
        // end, copies the new files over the install folder (your fan-curve.json is not in the zip, so it is never replaced)
        // and starts the app again; null when the swap started, else the reason it did not
        public static async Task<string> DownloadAndSwapAsync(Release r, IProgress<string> progress)
        {
            var dir = InstallDir();
            if (dir == null) return "this copy was built from source; get the new version from " + r.Page;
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
                $"-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{ps1}\" -WaitPid {Environment.ProcessId} -From \"{stage}\" -To \"{dir}\" -Exe \"{exe}\"")
            { UseShellExecute = false, CreateNoWindow = true };
            Process.Start(psi);
            progress?.Report("Installing " + r.Tag + ", the app starts again in a moment.");
            return null;
        }

        // the swap: wait for the app to exit, copy the release over the install folder (robocopy, 2 retries; a file the running
        // fan task holds keeps its old copy until the task restarts), log to _update\swap.log, start the app again
        const string SwapScript = @"param([int]$WaitPid, [string]$From, [string]$To, [string]$Exe)
$log = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) 'swap.log'
try { Wait-Process -Id $WaitPid -Timeout 60 -ErrorAction SilentlyContinue } catch {}
& robocopy $From $To /E /R:2 /W:1 /NP /NJH /NJS | Out-File -LiteralPath $log -Encoding utf8
Add-Content -LiteralPath $log -Value ""robocopy exit $LASTEXITCODE""
Start-Process -FilePath $Exe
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
                    $" asset={(r.AssetName.Length > 0 ? r.AssetName : "none")} install={(InstallDir() != null ? "release" : "source")}");
                return 0;
            }
            catch (Exception e) { Console.WriteLine("update check failed: " + e.Message); return 1; }
        }
    }
}
