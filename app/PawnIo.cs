using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Linq;
using System.Net;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using Microsoft.Win32;

namespace FanCurveApp
{
    // PawnIO: the kernel driver LibreHardwareMonitor needs to read the CPU temp. The app is self sufficient: it reads the
    // installed version, checks the latest release of the official installer (GitHub namazso/PawnIO.Setup, https only) and,
    // only after the user clicks Install / Update CPU temp driver, downloads PawnIO_setup.exe (https, host github.com; its
    // redirects only to GitHub's download hosts) into a fresh randomly named folder under %TEMP%, holds it open against
    // writes and deletes, refuses it unless its Authenticode signature is valid (WinVerifyTrust) and its signer is
    // CN=namazso.eu, O=namazso, checks both again right before it runs it elevated (Windows admin prompt), then deletes the
    // folder. The installer is never bundled, never run at start and never run without that click.
    // Installed = the PawnIO driver service key (the same test fan-curve.ps1 logs as "cpu driver: PawnIO installed|missing");
    // its version = the PawnIO uninstall entry's DisplayVersion, else the driver file's version.
    // Tests (no network, nothing is installed or run):
    //   env FANCURVE_PAWNIO_STUB=installed|missing   the installed state; FANCURVE_PAWNIO_VERSION=<v> its version
    //   env FANCURVE_PAWNIO_FEED=<json file>|fail     the releases/latest JSON instead of the network (fail = network down)
    //   env FANCURVE_PAWNIO_ASSET=<file>              copied instead of the download (the signature check still runs)
    //   env FANCURVE_PAWNIO_DIR=<folder>              the parent of the fresh download folder (default %TEMP%)
    //   env FANCURVE_PAWNIO_HOLDMS=<ms>               --driver fetch holds the verified file that long before it deletes it
    //   any of these set = the installer is never started, even on a click
    public static class PawnIo
    {
        public const string InstallUrl = "https://pawnio.eu/";
        public const string LatestApi = "https://api.github.com/repos/namazso/PawnIO.Setup/releases/latest";
        public const string AssetName = "PawnIO_setup.exe";
        // the signer the installer must have (the subject of namazso's code signing cert; not its thumbprint, the cert renews)
        public const string SignerCN = "namazso.eu", SignerO = "namazso";
        // the asset URL must be https on github.com; a redirect of that request may go only to GitHub's download hosts
        public const string AssetHost = "github.com";
        static readonly string[] RedirectHosts = { "github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com" };

        public sealed class Latest { public Version Version; public string Tag = "", AssetUrl = ""; }

        public sealed class State
        {
            public bool Installed;
            public Version InstalledVersion;
            public Latest Latest;      // null = not checked yet, or the check failed (Error)
            public string Error = "";
            // the CPU temp would come from LibreHardwareMonitor (cpuSource lhm, or the script fell to GPU only): only then does a
            // missing driver mean the fan follows the GPU temp only; false when an older source (ThrottleStop, HWiNFO) reads it
            public bool LhmCpu = true;

            // missing | older | current | unknown (installed, but no version to compare)
            public string Kind =>
                !Installed ? "missing"
                : Latest?.Version == null || InstalledVersion == null ? "unknown"
                : Norm(Latest.Version) > Norm(InstalledVersion) ? "older" : "current";

            // the button text, "" = no button
            public string Action =>
                Kind == "missing" ? "Install CPU temp driver"
                : Kind == "older" ? $"Update CPU temp driver (installed {V(InstalledVersion)}, latest {V(Latest.Version)})"
                : Kind == "unknown" && InstalledVersion == null && Latest?.Version != null ? $"Update CPU temp driver (installed version unknown, latest {V(Latest.Version)})"
                : "";

            public string Note
            {
                get
                {
                    string err = Error.Length > 0 ? $" Latest version not checked: {Error}." : "";
                    switch (Kind)
                    {
                        case "missing":
                            return (LhmCpu
                                    ? "CPU temp driver (PawnIO): not installed. Needed: your CPU temp comes from LibreHardwareMonitor (no ThrottleStop or HWiNFO source), so until it is installed the fan follows the GPU temp only."
                                    : "CPU temp driver (PawnIO): not installed. Optional: your older CPU source (ThrottleStop or HWiNFO) gives the CPU temp, so the fan already works; the driver only lets the app read it itself (LibreHardwareMonitor).")
                                + (Latest?.Version != null ? $" Latest {V(Latest.Version)}." : err);
                        case "older": return $"CPU temp driver (PawnIO) {V(InstalledVersion)} installed, {V(Latest.Version)} is out.";
                        case "current": return $"CPU temp driver {V(InstalledVersion)} (latest)";
                        default:
                            return (InstalledVersion != null ? $"CPU temp driver {V(InstalledVersion)} installed." : "CPU temp driver (PawnIO) installed, version unknown.")
                                + (InstalledVersion == null && Latest?.Version != null ? $" Latest {V(Latest.Version)}." : err);
                    }
                }
            }
        }

        static string Env(string n) => Environment.GetEnvironmentVariable(n);

        // the CPU temp would come from LibreHardwareMonitor (so a missing driver means GPU temp only): the script's source line
        // says lhm or gpu-only, else (no source line yet) the config names no older source (throttlestop, hwinfo). One rule for
        // the window (MainWindow.LhmCpu) and --driver check (LhmCpuFor)
        public static bool LhmCpuFrom(string now, string pref)
        {
            now = (now ?? "").Trim().ToLowerInvariant();
            if (now == "gpu-only" || now == "lhm") return true;
            if (now == "throttlestop" || now == "hwinfo") return false;
            pref = (pref ?? "").Trim().Trim('"').ToLowerInvariant();
            return pref != "throttlestop" && pref != "hwinfo";
        }

        // the same for a config path: the log's source line next to it, and the config's cpuSource (it wins over the log's start line)
        public static bool LhmCpuFor(string cfgPath)
        {
            string now = null, pref = null;
            if (string.IsNullOrEmpty(cfgPath)) return true;
            try
            {
                var log = System.IO.Path.Combine(System.IO.Path.GetDirectoryName(System.IO.Path.GetFullPath(cfgPath)), "fan-curve.log");
                var src = LogTail.Source(log); now = src?.Now; pref = src?.Pref;
            }
            catch { }
            try
            {
                using (var d = JsonDocument.Parse(File.ReadAllText(cfgPath)))
                    if (d.RootElement.ValueKind == JsonValueKind.Object && d.RootElement.TryGetProperty("cpuSource", out var c) && c.ValueKind == JsonValueKind.String)
                        pref = c.GetString();
            }
            catch { }
            return LhmCpuFrom(now, pref);
        }
        public static bool FeedStubbed => !string.IsNullOrEmpty(Env("FANCURVE_PAWNIO_FEED"));
        static bool TestMode => !string.IsNullOrEmpty(Env("FANCURVE_PAWNIO_STUB")) || FeedStubbed
            || !string.IsNullOrEmpty(Env("FANCURVE_PAWNIO_ASSET")) || !string.IsNullOrEmpty(Env("FANCURVE_PAWNIO_DIR"))
            || !string.IsNullOrEmpty(Env("FANCURVE_PAWNIO_HOLDMS"));

        public static Version Norm(Version v) => new Version(v.Major, v.Minor, Math.Max(0, v.Build), Math.Max(0, v.Revision));
        public static string V(Version v) => v == null ? "?" : v.Revision > 0 ? $"{v.Major}.{v.Minor}.{Math.Max(0, v.Build)}.{v.Revision}" : $"{v.Major}.{v.Minor}.{Math.Max(0, v.Build)}";

        // "v2.0.1", "2.0.1.0", "2" -> a Version; null when there is no number
        public static Version ParseVersion(string s)
        {
            var m = Regex.Match((s ?? "").Trim(), @"\d+(\.\d+){0,3}");
            if (!m.Success) return null;
            var t = m.Value.Contains(".") ? m.Value : m.Value + ".0";
            return Version.TryParse(t, out var v) ? v : null;
        }

        public static bool Installed() => Detect(out _);

        // true when the PawnIO driver service exists; ver = its version when Windows records one
        public static bool Detect(out Version ver)
        {
            ver = null;
            var stub = Env("FANCURVE_PAWNIO_STUB");
            if (!string.IsNullOrEmpty(stub))
            {
                if (stub != "installed") return false;
                ver = ParseVersion(Env("FANCURVE_PAWNIO_VERSION"));
                return true;
            }
            bool svc = false; Version fileVer = null, uninstallVer = null;
            try
            {
                using (var hk = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
                {
                    using (var k = hk.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\PawnIO"))
                        if (k != null) { svc = true; fileVer = DriverFileVersion(k.GetValue("ImagePath") as string); }
                    foreach (var root in new[] { @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", @"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall" })
                        using (var u = hk.OpenSubKey(root))
                        {
                            if (u == null) continue;
                            foreach (var n in u.GetSubKeyNames())
                                using (var e = u.OpenSubKey(n))
                                {
                                    var dn = e?.GetValue("DisplayName") as string;
                                    if (dn == null || !dn.StartsWith("PawnIO", StringComparison.OrdinalIgnoreCase)) continue;
                                    var dv = ParseVersion(e.GetValue("DisplayVersion") as string);
                                    if (dv != null) uninstallVer = dv;
                                }
                        }
                }
            }
            catch { }
            if (!svc) return false;
            ver = uninstallVer ?? fileVer;
            return true;
        }

        static Version DriverFileVersion(string imagePath)
        {
            try
            {
                if (string.IsNullOrWhiteSpace(imagePath)) return null;
                var win = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
                var p = imagePath.Trim().Trim('"');
                if (p.StartsWith(@"\??\")) p = p.Substring(4);
                if (p.StartsWith(@"\SystemRoot\", StringComparison.OrdinalIgnoreCase)) p = Path.Combine(win, p.Substring(12));
                else if (!Path.IsPathRooted(p)) p = Path.Combine(win, p);
                if (!File.Exists(p)) return null;
                var fi = FileVersionInfo.GetVersionInfo(p);
                return fi.FileMajorPart == 0 && fi.FileMinorPart == 0 && fi.FileBuildPart == 0 ? null
                    : new Version(fi.FileMajorPart, fi.FileMinorPart, fi.FileBuildPart, fi.FilePrivatePart);
            }
            catch { return null; }
        }

        static HttpClient Client(TimeSpan timeout)
        {
            var c = new HttpClient { Timeout = timeout };
            c.DefaultRequestHeaders.UserAgent.ParseAdd("auto-fan-curve/" + UpdateService.Current);
            return c;
        }

        public static async Task<Latest> FetchLatestAsync()
        {
            var feed = Env("FANCURVE_PAWNIO_FEED");
            string json;
            if (!string.IsNullOrEmpty(feed))
            {
                if (feed == "fail") throw new HttpRequestException("network unreachable");
                json = File.ReadAllText(feed);
            }
            else using (var c = Client(TimeSpan.FromSeconds(15))) json = await c.GetStringAsync(LatestApi).ConfigureAwait(false);
            return ParseLatest(json);
        }

        // tag_name and the https browser_download_url of PawnIO_setup.exe from a releases/latest JSON
        public static Latest ParseLatest(string json)
        {
            var r = new Latest();
            using (var d = JsonDocument.Parse(json))
            {
                var root = d.RootElement;
                if (root.TryGetProperty("tag_name", out var t) && t.ValueKind == JsonValueKind.String) r.Tag = t.GetString() ?? "";
                r.Version = ParseVersion(r.Tag);
                if (root.TryGetProperty("assets", out var a) && a.ValueKind == JsonValueKind.Array)
                    foreach (var x in a.EnumerateArray())
                    {
                        if (!x.TryGetProperty("name", out var n) || !string.Equals(n.GetString(), AssetName, StringComparison.OrdinalIgnoreCase)) continue;
                        if (x.TryGetProperty("browser_download_url", out var u) && (u.GetString() ?? "").StartsWith("https://", StringComparison.Ordinal))
                            r.AssetUrl = u.GetString();
                    }
            }
            return r;
        }

        // the installed state, plus the latest release when online; a network failure is only a note (Error), never thrown
        public static State Check(bool online)
        {
            var s = new State();
            s.Installed = Detect(out s.InstalledVersion);
            if (!online) return s;
            try
            {
                s.Latest = FetchLatestAsync().GetAwaiter().GetResult();
                if (s.Latest.Version == null) { s.Latest = null; s.Error = "no version in the latest release"; }
            }
            catch (Exception e)
            {
                s.Latest = null;
                var m = (e.InnerException ?? e).Message ?? "";
                s.Error = m.Length > 90 ? m.Substring(0, 90) : m.TrimEnd('.');
            }
            return s;
        }

        // a downloaded, verified installer: the only file in a fresh folder, held open (FileShare.Read: no writer, no delete)
        // until the elevated process has started; Dispose releases it and deletes the folder
        public sealed class Prepared : IDisposable
        {
            public string Dir, Path;
            internal FileStream Hold;
            internal bool Locked;
            public void Release() { try { Hold?.Dispose(); } catch { } Hold = null; }
            public void Dispose()
            {
                Release();
                if (Locked) { try { UnlockDir(Dir); } catch { } Locked = false; }
                try { if (Dir != null && Directory.Exists(Dir)) Directory.Delete(Dir, true); } catch { }
            }
        }

        // a fresh folder, randomly named and created just now, under %TEMP% (or FANCURVE_PAWNIO_DIR in tests)
        static string NewWorkDir()
        {
            var root = Env("FANCURVE_PAWNIO_DIR");
            if (string.IsNullOrEmpty(root)) root = System.IO.Path.GetTempPath();
            Directory.CreateDirectory(root);
            for (int i = 0; i < 8; i++)
            {
                var d = System.IO.Path.Combine(root, "FanCurveApp-pawnio-" + Convert.ToHexString(RandomNumberGenerator.GetBytes(12)).ToLowerInvariant());
                if (Directory.Exists(d) || File.Exists(d)) continue;
                Directory.CreateDirectory(d);
                if (Directory.EnumerateFileSystemEntries(d).Any()) continue;
                return d;
            }
            throw new IOException("no fresh download folder could be created");
        }

        // the asset URL the release names: https on github.com only (null = allowed, else the reason)
        public static string UrlRefusal(string url)
        {
            if (!Uri.TryCreate(url ?? "", UriKind.Absolute, out var u)) return "the download URL is not a URL";
            if (u.Scheme != Uri.UriSchemeHttps) return "not an https download (" + u.Scheme + ")";
            if (!string.Equals(u.Host, AssetHost, StringComparison.OrdinalIgnoreCase) || !u.IsDefaultPort || u.UserInfo.Length > 0)
                return "the download is not on " + AssetHost + " (" + u.Host + ")";
            return null;
        }

        // the release asset, following redirects by hand: each hop https on github.com or GitHub's download hosts
        static async Task<string> DownloadAsync(string url, string file)
        {
            using (var h = new HttpClientHandler { AllowAutoRedirect = false })
            using (var c = new HttpClient(h) { Timeout = TimeSpan.FromMinutes(5) })
            {
                c.DefaultRequestHeaders.UserAgent.ParseAdd("auto-fan-curve/" + UpdateService.Current);
                var at = new Uri(url);
                for (int hop = 0; hop < 6; hop++)
                {
                    using (var r = await c.GetAsync(at, HttpCompletionOption.ResponseHeadersRead).ConfigureAwait(false))
                    {
                        int code = (int)r.StatusCode;
                        if (code >= 300 && code < 400)
                        {
                            var loc = r.Headers.Location;
                            if (loc == null) return "a redirect without a target";
                            var next = loc.IsAbsoluteUri ? loc : new Uri(at, loc);
                            if (next.Scheme != Uri.UriSchemeHttps || !next.IsDefaultPort || next.UserInfo.Length > 0
                                || !RedirectHosts.Any(x => string.Equals(x, next.Host, StringComparison.OrdinalIgnoreCase)))
                                return "redirected to " + next.Scheme + "://" + next.Host + ", not a GitHub download host";
                            at = next; continue;
                        }
                        if (r.StatusCode != HttpStatusCode.OK) return "download failed: HTTP " + code;
                        using (var s = await r.Content.ReadAsStreamAsync().ConfigureAwait(false))
                        using (var f = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                            await s.CopyToAsync(f).ConfigureAwait(false);
                        return null;
                    }
                }
                return "too many redirects";
            }
        }

        // the click's first half: download the installer (https, github.com) into a fresh folder, hold it, check its signature
        // and signer. (file, null) when it may run, (null, reason) when refused; a refused download is deleted and nothing is run
        public static async Task<(Prepared File, string Error)> PrepareAsync(Latest l)
        {
            if (l == null || string.IsNullOrEmpty(l.AssetUrl)) return (null, "refused: the latest PawnIO release has no " + AssetName + "; nothing was run");
            var bad = UrlRefusal(l.AssetUrl);
            if (bad != null) return (null, "refused: " + bad + "; nothing was run");
            var p = new Prepared();
            try
            {
                p.Dir = NewWorkDir();
                p.Path = System.IO.Path.Combine(p.Dir, AssetName);
                var asset = Env("FANCURVE_PAWNIO_ASSET");
                if (!string.IsNullOrEmpty(asset)) File.Copy(asset, p.Path, false);
                else
                {
                    var err = await DownloadAsync(l.AssetUrl, p.Path).ConfigureAwait(false);
                    if (err != null) { p.Dispose(); return (null, "refused: " + err + "; nothing was run"); }
                }
                // held from here: no other process can write, replace or delete it until it has been started
                p.Hold = new FileStream(p.Path, FileMode.Open, FileAccess.Read, FileShare.Read);
                var sig = Verify(p, out var signer);
                if (sig != "Valid") { p.Dispose(); return (null, Refusal(sig, signer)); }
                // close the folder before the last look: from here on nobody (this user included, short of taking the
                // folder's ACL back) may add a file next to the installer, so the check below stays true until it runs
                LockDir(p.Dir); p.Locked = true;
                var extra = FolderRefusal(p);
                if (extra != null) { p.Dispose(); return (null, extra); }
                return (p, null);
            }
            catch (Exception e) { p.Dispose(); return (null, "refused: " + e.Message + "; nothing was run"); }
        }

        // the folder ACL while the installer waits and runs: protected (no inherited entries), the current user may only
        // read, list and run in it (no new file or folder, no write, no delete), SYSTEM and Administrators keep full control
        // (the elevated setup runs as an administrator). UnlockDir gives the user full control back so the folder can go
        static void LockDir(string dir)
        {
            var me = System.Security.Principal.WindowsIdentity.GetCurrent().User;
            var sec = new System.Security.AccessControl.DirectorySecurity();
            sec.SetAccessRuleProtection(true, false);
            var inh = System.Security.AccessControl.InheritanceFlags.ContainerInherit | System.Security.AccessControl.InheritanceFlags.ObjectInherit;
            var none = System.Security.AccessControl.PropagationFlags.None;
            var allow = System.Security.AccessControl.AccessControlType.Allow;
            sec.AddAccessRule(new System.Security.AccessControl.FileSystemAccessRule(me, System.Security.AccessControl.FileSystemRights.ReadAndExecute, inh, none, allow));
            sec.AddAccessRule(new System.Security.AccessControl.FileSystemAccessRule(new System.Security.Principal.SecurityIdentifier(System.Security.Principal.WellKnownSidType.LocalSystemSid, null), System.Security.AccessControl.FileSystemRights.FullControl, inh, none, allow));
            sec.AddAccessRule(new System.Security.AccessControl.FileSystemAccessRule(new System.Security.Principal.SecurityIdentifier(System.Security.Principal.WellKnownSidType.BuiltinAdministratorsSid, null), System.Security.AccessControl.FileSystemRights.FullControl, inh, none, allow));
            new DirectoryInfo(dir).SetAccessControl(sec);
        }

        static void UnlockDir(string dir)
        {
            if (string.IsNullOrEmpty(dir) || !Directory.Exists(dir)) return;
            var me = System.Security.Principal.WindowsIdentity.GetCurrent().User;
            var sec = new System.Security.AccessControl.DirectorySecurity();
            sec.SetAccessRuleProtection(false, false);
            sec.AddAccessRule(new System.Security.AccessControl.FileSystemAccessRule(me, System.Security.AccessControl.FileSystemRights.FullControl,
                System.Security.AccessControl.InheritanceFlags.ContainerInherit | System.Security.AccessControl.InheritanceFlags.ObjectInherit,
                System.Security.AccessControl.PropagationFlags.None, System.Security.AccessControl.AccessControlType.Allow));
            new DirectoryInfo(dir).SetAccessControl(sec);
            foreach (var f in Directory.EnumerateFiles(dir)) { try { File.SetAttributes(f, FileAttributes.Normal); } catch { } }
        }

        // the installer's folder must hold only the installer: any other file (a planted DLL) could be loaded by the elevated setup
        static string FolderRefusal(Prepared p)
        {
            try
            {
                var self = System.IO.Path.GetFullPath(p.Path);
                foreach (var e in Directory.EnumerateFileSystemEntries(p.Dir))
                    if (!string.Equals(System.IO.Path.GetFullPath(e), self, StringComparison.OrdinalIgnoreCase))
                        return "refused: the installer's folder holds another file (" + System.IO.Path.GetFileName(e) + "); nothing was run";
                return null;
            }
            catch (Exception e) { return "refused: the installer's folder could not be read (" + e.Message + "); nothing was run"; }
        }

        static string Refusal(string sig, string signer) => sig == "WrongSigner"
            ? $"refused: the installer is signed by {signer ?? "an unknown signer"}, not CN={SignerCN}, O={SignerO}; nothing was run"
            : $"refused: the downloaded installer's signature is not valid ({sig}); nothing was run";

        // the click's second half: the signature and signer checked again on the held file, then the installer elevated
        // (UAC prompt the user accepts); the hold ends once it has started, the folder is deleted after it ends. null when it ended with 0
        public static async Task<string> RunElevatedAsync(Prepared file)
        {
            try
            {
                if (file?.Hold == null) return "nothing was run: the installer is no longer held";
                var sig = Verify(file, out var signer);
                if (sig != "Valid") return Refusal(sig, signer);
                // checked right before runas: the held installer must still be the only file in its folder
                var planted = FolderRefusal(file);
                if (planted != null) return planted;
                if (TestMode) return "test mode: the installer is never started";
                Process p;
                try
                {
                    p = Process.Start(new ProcessStartInfo(file.Path, "-install -silent") { UseShellExecute = true, Verb = "runas", WorkingDirectory = file.Dir });
                }
                catch (Win32Exception e) when (e.NativeErrorCode == 1223) { return "cancelled at the Windows admin prompt, nothing was installed"; }
                file.Release();
                if (p == null) return "the installer did not start";
                using (p)
                {
                    // elevated, so the app cannot end it: after 10 minutes it is no longer waited for
                    if (!await Task.Run(() => p.WaitForExit(600000)).ConfigureAwait(false)) return "the installer did not finish in 10 minutes";
                    return p.ExitCode == 0 ? null : "the installer ended with code " + p.ExitCode;
                }
            }
            finally { file?.Dispose(); }
        }

        // the held file: Authenticode Valid (read through the held handle) and the signer pinned; Valid, WrongSigner or the status
        static string Verify(Prepared p, out string signer)
        {
            signer = null;
            p.Hold.Position = 0;
            var sig = Signature(p.Path, p.Hold.SafeFileHandle.DangerousGetHandle());
            if (sig != "Valid") return sig;
            return SignerPinned(p.Path, out signer) ? "Valid" : "WrongSigner";
        }

        // the signer cert's subject must hold CN=namazso.eu and O=namazso (exact RDNs)
        public static bool SignerPinned(string path, out string subject)
        {
            subject = null;
            try
            {
#pragma warning disable SYSLIB0057
                using (var c = new X509Certificate2(X509Certificate.CreateFromSignedFile(path)))
#pragma warning restore SYSLIB0057
                {
                    subject = c.Subject;
                    var rdn = c.SubjectName.Format(true).Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries).Select(x => x.Trim()).ToArray();
                    return rdn.Contains("CN=" + SignerCN, StringComparer.Ordinal) && rdn.Contains("O=" + SignerO, StringComparer.Ordinal);
                }
            }
            catch { return false; }
        }

        // a file by path: Valid only when the signature is Valid and the signer is pinned (what the click requires)
        public static string VerifyFile(string path, out string signer)
        {
            signer = null;
            var sig = Signature(path);
            if (sig != "Valid") return sig;
            return SignerPinned(path, out signer) ? "Valid" : "WrongSigner";
        }

        // ---- Authenticode (WinVerifyTrust), status names as Get-AuthenticodeSignature: Valid, NotSigned, HashMismatch, NotTrusted, UnknownError
        [StructLayout(LayoutKind.Sequential)]
        struct WintrustFileInfo { public uint cbStruct; public IntPtr pcwszFilePath; public IntPtr hFile; public IntPtr pgKnownSubject; }

        [StructLayout(LayoutKind.Sequential)]
        struct WintrustData
        {
            public uint cbStruct; public IntPtr pPolicyCallbackData; public IntPtr pSIPClientData; public uint dwUIChoice;
            public uint fdwRevocationChecks; public uint dwUnionChoice; public IntPtr pFile; public uint dwStateAction;
            public IntPtr hWVTStateData; public IntPtr pwszURLReference; public uint dwProvFlags; public uint dwUIContext;
            public IntPtr pSignatureSettings;
        }

        [DllImport("wintrust.dll", CharSet = CharSet.Unicode)]
        static extern int WinVerifyTrust(IntPtr hwnd, [MarshalAs(UnmanagedType.LPStruct)] Guid action, IntPtr data);

        static readonly Guid GenericVerifyV2 = new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");

        public static string Signature(string path, IntPtr hFile = default)
        {
            if (!File.Exists(path)) return "NotFound";
            IntPtr pathPtr = Marshal.StringToHGlobalUni(Path.GetFullPath(path)), fiPtr = IntPtr.Zero, wdPtr = IntPtr.Zero;
            try
            {
                var fi = new WintrustFileInfo { cbStruct = (uint)Marshal.SizeOf<WintrustFileInfo>(), pcwszFilePath = pathPtr, hFile = hFile };
                fiPtr = Marshal.AllocHGlobal(Marshal.SizeOf<WintrustFileInfo>()); Marshal.StructureToPtr(fi, fiPtr, false);
                var wd = new WintrustData { cbStruct = (uint)Marshal.SizeOf<WintrustData>(), dwUIChoice = 2, fdwRevocationChecks = 0, dwUnionChoice = 1, pFile = fiPtr, dwStateAction = 1 };
                wdPtr = Marshal.AllocHGlobal(Marshal.SizeOf<WintrustData>()); Marshal.StructureToPtr(wd, wdPtr, false);
                int hr = WinVerifyTrust(IntPtr.Zero, GenericVerifyV2, wdPtr);
                wd = Marshal.PtrToStructure<WintrustData>(wdPtr); wd.dwStateAction = 2; Marshal.StructureToPtr(wd, wdPtr, false);
                WinVerifyTrust(IntPtr.Zero, GenericVerifyV2, wdPtr);
                switch ((uint)hr)
                {
                    case 0: return "Valid";
                    case 0x800B0100: case 0x800B0003: case 0x800B0001: return "NotSigned";
                    case 0x80096010: return "HashMismatch";
                    case 0x800B0109: case 0x800B0111: case 0x800B0004: case 0x800B0101: return "NotTrusted";
                    default: return $"UnknownError (0x{(uint)hr:X8})";
                }
            }
            catch (Exception e) { return "UnknownError (" + e.Message + ")"; }
            finally
            {
                Marshal.FreeHGlobal(pathPtr);
                if (fiPtr != IntPtr.Zero) Marshal.FreeHGlobal(fiPtr);
                if (wdPtr != IntPtr.Zero) Marshal.FreeHGlobal(wdPtr);
            }
        }

        //   --driver check           "driver installed=<v|yes|no> latest=<v|none> state=missing|older|current|unknown button=<text|none>", then "note <text>"
        //   --driver verify <file>   "signature <status>" (Valid, WrongSigner, NotSigned, HashMismatch, NotTrusted, UnknownError, NotFound), then
        //                            "signer <subject|none>"; exit 0 only when Valid (signature Valid and signer CN=namazso.eu, O=namazso)
        //   --driver fetch           the click's download, signature and signer check, never run: "ready <path> ..." then "removed <folder>"
        //                            (exit 0) or "refused: ..." (exit 1)
        public static int Cli(string[] a, string cfg = null)
        {
            string verb = a.Length > 1 ? a[1] : "check";
            switch (verb)
            {
                case "check":
                    {
                        var s = Check(true);
                        // the note says GPU only only when the CPU temp would come from LibreHardwareMonitor, as in the window
                        s.LhmCpu = LhmCpuFor(cfg);
                        Console.WriteLine($"driver installed={(s.Installed ? (s.InstalledVersion != null ? V(s.InstalledVersion) : "yes") : "no")} latest={(s.Latest?.Version != null ? V(s.Latest.Version) : "none")} state={s.Kind} button={(s.Action.Length > 0 ? s.Action : "none")}");
                        Console.WriteLine("note " + s.Note);
                        return 0;
                    }
                case "verify":
                    {
                        if (a.Length < 3) { Console.Error.WriteLine("usage: --driver verify <file>"); return 2; }
                        var st = VerifyFile(a[2], out var signer);
                        Console.WriteLine("signature " + st);
                        Console.WriteLine("signer " + (signer ?? "none"));
                        return st == "Valid" ? 0 : 1;
                    }
                case "fetch":
                    {
                        var s = Check(true);
                        if (s.Latest == null) { Console.WriteLine("refused: latest release not read (" + s.Error + "); nothing was run"); return 1; }
                        var p = PrepareAsync(s.Latest).GetAwaiter().GetResult();
                        if (p.Error != null) { Console.WriteLine(p.Error); return 1; }
                        bool runRefused = false;
                        using (p.File)
                        {
                            Console.WriteLine("ready " + p.File.Path + " (signature Valid, signer CN=" + SignerCN + ", O=" + SignerO + "; held; not run: the app runs it only on a click)");
                            if (int.TryParse(Env("FANCURVE_PAWNIO_HOLDMS"), out var ms) && ms > 0) System.Threading.Thread.Sleep(Math.Min(ms, 60000));
                            // test runs only: the click's second half (signature, signer and folder checked again); test mode never starts it
                            if (TestMode)
                            {
                                var run = RunElevatedAsync(p.File).GetAwaiter().GetResult();
                                Console.WriteLine("run " + (run ?? "ended with 0"));
                                runRefused = run != null && run.StartsWith("refused", StringComparison.Ordinal);
                            }
                        }
                        Console.WriteLine("removed " + p.File.Dir + (Directory.Exists(p.File.Dir) ? " (still there)" : ""));
                        return Directory.Exists(p.File.Dir) || runRefused ? 1 : 0;
                    }
                default: Console.Error.WriteLine("usage: --driver check|verify <file>|fetch"); return 2;
            }
        }
    }
}
