using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

namespace FanCurveApp
{
    public sealed class TaskState
    {
        public string State = "Unknown";   // Running | Ready | Queued | Disabled | NotFound | Error | Unknown
        public string Detail = "";
        public bool Running => State == "Running";
        public bool CanToggle => State == "Running" || State == "Ready" || State == "Queued";
    }

    // The RazerFanCurve logon task: state is read through the Task Scheduler COM API (cheap, polled);
    // start and stop use Start-/Stop-ScheduledTask, which work from a non-admin shell for this task. No elevation prompt.
    public static class TaskControl
    {
        public const string TaskName = "RazerFanCurve";
        static readonly string[] Names = { "Unknown", "Disabled", "Queued", "Ready", "Running" };

        public static TaskState Query()
        {
            object svc = null;
            try
            {
                dynamic s = Activator.CreateInstance(Type.GetTypeFromProgID("Schedule.Service", true));
                svc = s;
                s.Connect();
                dynamic folder = s.GetFolder("\\");
                dynamic task = folder.GetTask(TaskName);
                int st = (int)task.State;
                return new TaskState { State = st >= 0 && st < Names.Length ? Names[st] : "Unknown" };
            }
            catch (COMException ex) when ((uint)ex.HResult == 0x80070002) { return NotFound(); }
            catch (Exception) { return QueryPs(); }
            finally { if (svc != null) try { Marshal.FinalReleaseComObject(svc); } catch { } }
        }

        static TaskState NotFound() =>
            new TaskState { State = "NotFound", Detail = $"no scheduled task named {TaskName}; run install-task.ps1 in an admin shell once" };

        static TaskState QueryPs()
        {
            var r = Ps($"$ErrorActionPreference='Stop'; [string](Get-ScheduledTask -TaskName '{TaskName}').State");
            if (r.Code == 0 && r.Output.Length > 0) return new TaskState { State = r.Output.Trim() };
            if (r.Output.Contains("No MSFT_ScheduledTask")) return NotFound();
            return new TaskState { State = "Unknown", Detail = FirstLine(r.Output) };
        }

        public static TaskState Start() => Act("Start-ScheduledTask", "Running");

        // Turn off = the fan back to auto: Stop-ScheduledTask ends the script, so its own exit restore never runs; once the
        // task is stopped, fan-curve.ps1 -RestoreAuto (hidden) puts the backend in its auto mode
        public static TaskState Stop()
        {
            var s = Act("Stop-ScheduledTask", "Ready");
            if (s.State == "Error" || s.Running) return s;
            WaitLockFree(15000);   // the killed script holds its lock for about a second after the task reads Ready
            var err = RestoreAuto(null);
            if (err != null) return new TaskState { State = "Error", Detail = "the task stopped, but fan auto is not confirmed: " + err };
            s.Detail = "fan back to auto";
            return s;
        }

        // Save's restart: the new script takes the fan over at once, so no auto restore in between; when the task does not
        // come back (start failed, or it ended at once) the fan goes back to auto instead of staying at its last rpm
        public static TaskState Restart()
        {
            var s = Act("Stop-ScheduledTask", "Ready");
            if (s.State == "Error") return s;
            WaitLockFree(15000);   // else the new script finds the old lock and exits at once
            var st = Start();
            if (st.State == "Running" || st.State == "Queued")
            {
                // a start that ends at once (lock still held, bad config) reads Running first: look again after 3 s
                Thread.Sleep(3000);
                var again = Query();
                if (again.State == "Running" || again.State == "Queued") return again;
                st = again;
            }
            var err = RestoreAuto(null);
            if (err != null) st.Detail = (st.Detail.Length > 0 ? st.Detail + "; " : "") + "fan auto is not confirmed: " + err;
            else st.Detail = (st.Detail.Length > 0 ? st.Detail + "; " : "") + "the task did not start again, fan back to auto";
            return st;
        }

        // the config the task runs with (the one next to the app) and the fan-curve.ps1 beside it (else next to the exe or
        // up to five folders above it); runs "fan-curve.ps1 -RestoreAuto -Config <cfg>" hidden, at most 60 s.
        // null when the fan is back in auto, else the reason it is not
        public static string RestoreAuto(string cfg)
        {
            try { cfg = cfg ?? Program.FindConfig(); } catch { cfg = null; }
            // without a config the script would write a default one; there is nothing to restore from then
            if (cfg == null || !File.Exists(cfg)) return "no fan-curve.json found, so the fan backend is unknown";
            string script = null;
            if (cfg != null)
            {
                var near = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfg)) ?? "", "fan-curve.ps1");
                if (File.Exists(near)) script = near;
            }
            var dir = new DirectoryInfo(AppContext.BaseDirectory);
            for (int i = 0; script == null && dir != null && i < 6; i++, dir = dir.Parent)
                if (File.Exists(Path.Combine(dir.FullName, "fan-curve.ps1"))) script = Path.Combine(dir.FullName, "fan-curve.ps1");
            if (script == null) return "fan-curve.ps1 not found next to the config or the app";
            var psi = new ProcessStartInfo("powershell.exe")
            {
                UseShellExecute = false, CreateNoWindow = true, WindowStyle = ProcessWindowStyle.Hidden,
                RedirectStandardOutput = true, RedirectStandardError = true,
            };
            foreach (var a in new[] { "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", script, "-RestoreAuto" })
                psi.ArgumentList.Add(a);
            if (cfg != null && File.Exists(cfg)) { psi.ArgumentList.Add("-Config"); psi.ArgumentList.Add(Path.GetFullPath(cfg)); }
            for (int attempt = 0; ; attempt++)
            using (var p = Process.Start(psi))
            {
                var so = p.StandardOutput.ReadToEndAsync();
                var se = p.StandardError.ReadToEndAsync();
                if (!p.WaitForExit(60000)) { try { p.Kill(); } catch { } return "fan-curve.ps1 -RestoreAuto did not finish in 60 s"; }
                p.WaitForExit();
                if (p.ExitCode == 0) return null;
                if (p.ExitCode == 4) { if (attempt < 3) { WaitLockFree(5000); continue; } return "another fan-curve.ps1 still holds the fan (the task, or a calibrate run)"; }
                var outp = (so.Result + "\n" + se.Result).Trim();
                var fail = outp.IndexOf("restore failed", StringComparison.OrdinalIgnoreCase);
                return $"fan-curve.ps1 -RestoreAuto exit {p.ExitCode}: " + FirstLine(fail >= 0 ? outp.Substring(fail) : outp);
            }
        }

        // true once no process holds the script's single-instance lock (same name rule as fan-curve.ps1), or after ms
        public static bool WaitLockFree(int ms)
        {
            var t = Environment.GetEnvironmentVariable("FANCURVE_TEST_MUTEX");
            var name = string.IsNullOrEmpty(t) ? @"Global\RazerFanCurve" : @"Global\FanCurveTest-" + t;
            var sw = Stopwatch.StartNew();
            while (true)
            {
                bool held;
                try { held = Mutex.TryOpenExisting(name, out var m); if (held) m.Dispose(); }
                catch (UnauthorizedAccessException) { held = true; }
                if (!held) return true;
                if (sw.ElapsedMilliseconds >= ms) return false;
                Thread.Sleep(200);
            }
        }

        static TaskState Act(string cmdlet, string want)
        {
            var r = Ps($"$ErrorActionPreference='Stop'; {cmdlet} -TaskName '{TaskName}'");
            if (r.Code != 0) return new TaskState { State = "Error", Detail = $"{cmdlet} failed: {FirstLine(r.Output)}" };
            TaskState s = Query();
            for (int i = 0; i < 20 && s.State != want; i++) { Thread.Sleep(250); s = Query(); }
            return s;
        }

        static string FirstLine(string s)
        {
            s = (s ?? "").Trim();
            int i = s.IndexOf('\n');
            return (i < 0 ? s : s.Substring(0, i)).Trim();
        }

        static (int Code, string Output) Ps(string command)
        {
            var psi = new ProcessStartInfo("powershell.exe")
            {
                UseShellExecute = false, CreateNoWindow = true, WindowStyle = ProcessWindowStyle.Hidden,
                RedirectStandardOutput = true, RedirectStandardError = true,
            };
            foreach (var a in new[] { "-NoProfile", "-NonInteractive", "-Command", command }) psi.ArgumentList.Add(a);
            using (var p = Process.Start(psi))
            {
                var so = p.StandardOutput.ReadToEndAsync();
                var se = p.StandardError.ReadToEndAsync();
                p.WaitForExit();
                return (p.ExitCode, (so.Result + "\n" + se.Result).Trim());
            }
        }
    }
}
