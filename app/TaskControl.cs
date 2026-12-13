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
        public bool Skipped;   // RestartIfRunning left the task alone: it did not read Running right before the restart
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
        // v1.1.1: first the task is asked to stop (fan-curve.stop next to the config): the running script, which has admin,
        // leaves its loop within one poll and puts every fan header it wrote back to the board default on its way out (the
        // app cannot write LHM fan controls without admin). Only a task that does not end within StopWaitMs is ended with
        // Stop-ScheduledTask. -RestoreAuto then reads the task's own exit restore from the log and says so
        public const int StopWaitMs = 20000;
        public static TaskState Stop()
        {
            bool asked = AskStop();
            TaskState s = null;
            if (asked)
            {
                var sw = Stopwatch.StartNew();
                while (sw.ElapsedMilliseconds < StopWaitMs)
                {
                    Thread.Sleep(500);
                    var q = Query();
                    if (!q.Running && q.State != "Queued") { s = q; break; }
                }
            }
            bool byItself = s != null && s.State != "Error";
            if (!byItself)
            {
                s = Act("Stop-ScheduledTask", "Ready");
                // an unread request (a script that predates it, or one stuck) must not stop the next start
                try { var c0 = Program.FindConfig(); if (c0 != null) File.Delete(Path.Combine(Path.GetDirectoryName(Path.GetFullPath(c0)) ?? "", "fan-curve.stop")); } catch { }
                if (s.State == "Error" || s.Running) return s;
            }
            WaitLockFree(15000);   // a killed script holds its lock for about a second after the task reads Ready
            var err = RestoreAuto(null);
            if (err != null) return new TaskState { State = "Error", Detail = "the task stopped, but fan auto is not confirmed: " + err };
            s.Detail = byItself ? "the fan task put the fans back to board control as it stopped" : "fan back to auto";
            return s;
        }

        // the stop request the running script reads every poll; false when there is no config or the folder is not writable
        static bool AskStop()
        {
            try
            {
                var cfg = Program.FindConfig();
                if (cfg == null || !File.Exists(cfg)) return false;
                if (!Query().Running) return false;
                File.WriteAllText(Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfg)) ?? "", "fan-curve.stop"), "stop");
                return true;
            }
            catch { return false; }
        }

        // Save's restart: the new script takes the fan over at once, so no auto restore in between; when the task does not
        // come back (start failed, or it ended at once) the fan goes back to auto instead of staying at its last rpm
        // (--task restart: an explicit restart, it starts a task that is off too)
        public static TaskState Restart()
        {
            var s = Act("Stop-ScheduledTask", "Ready");
            if (s.State == "Error") return s;
            WaitLockFree(15000);   // else the new script finds the old lock and exits at once
            return AfterStart(Start());
        }

        // the restart of Save and of the first start after an update: ONE powershell call reads the task state and runs
        // Stop and Start only while Get-ScheduledTask reads Running right there, so a task turned off in Task Scheduler after
        // the app last read it (that read plus the spawn of a powershell take about a second) stays off; a separate read
        // and then a Stop call left that gap open, and the Start turned the stopped task back on. Between Stop and Start it
        // waits for the old script to free its lock (as WaitLockFree). __TASK__ and __MUTEX__ are filled in; the text holds
        // no double quote, so a test can lift it from this file and run it against stub cmdlets.
        internal const string RestartIfRunningPs =
            "$ErrorActionPreference='Stop'; $n='__TASK__'; " +
            "$s=[string](Get-ScheduledTask -TaskName $n).State; " +
            "if ($s -ne 'Running') { 'restart:skipped ' + $s; exit 0 }; " +
            "Stop-ScheduledTask -TaskName $n; 'restart:stopped'; " +
            "for ($i=0; $i -lt 20 -and [string](Get-ScheduledTask -TaskName $n).State -eq 'Running'; $i++) { Start-Sleep -Milliseconds 250 }; " +
            "$sw=[Diagnostics.Stopwatch]::StartNew(); " +
            "while ($sw.ElapsedMilliseconds -lt 15000) { $m=$null; $held=$true; try { $held=[Threading.Mutex]::TryOpenExisting('__MUTEX__', [ref]$m); if ($held) { $m.Dispose() } } catch [UnauthorizedAccessException] { $held=$true }; if (-not $held) { break }; Start-Sleep -Milliseconds 200 }; " +
            "Start-ScheduledTask -TaskName $n; 'restart:started'";

        public static TaskState RestartIfRunning()
        {
            var r = Ps(RestartIfRunningPs.Replace("__TASK__", TaskName).Replace("__MUTEX__", LockName().Replace("'", "''")));
            var outp = (r.Output ?? "").Trim();
            int skip = outp.IndexOf("restart:skipped ", StringComparison.Ordinal);
            if (r.Code == 0 && skip >= 0)
            {
                var now = Query(); now.Skipped = true;
                now.Detail = (now.Detail.Length > 0 ? now.Detail + "; " : "") + "not restarted: the task read "
                    + FirstLine(outp.Substring(skip + "restart:skipped ".Length)) + " right before the restart (turned off meanwhile), so it was left as is";
                return now;
            }
            int stop = outp.IndexOf("restart:stopped", StringComparison.Ordinal);
            if (r.Code != 0)
            {
                // nothing stopped yet: nothing changed; stopped but not started again: the fan goes back to auto below
                if (stop < 0) return outp.Contains("No MSFT_ScheduledTask") ? NotFound() : new TaskState { State = "Error", Detail = "restart failed: " + FirstLine(outp) };
                return AfterStart(new TaskState { State = "Error", Detail = "Start-ScheduledTask failed: " + FirstLine(outp.Substring(stop + "restart:stopped".Length).Trim()) });
            }
            TaskState s = Query();
            for (int i = 0; i < 20 && s.State != "Running" && s.State != "Queued"; i++) { Thread.Sleep(250); s = Query(); }
            return AfterStart(s);
        }

        // after a restart's Start: a task that ended at once (or never started) puts the fan back to auto
        static TaskState AfterStart(TaskState st)
        {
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

        // the script's single-instance lock name (same rule as fan-curve.ps1)
        static string LockName()
        {
            var t = Environment.GetEnvironmentVariable("FANCURVE_TEST_MUTEX");
            return string.IsNullOrEmpty(t) ? @"Global\RazerFanCurve" : @"Global\FanCurveTest-" + t;
        }

        // true once no process holds the script's single-instance lock (same name rule as fan-curve.ps1), or after ms
        public static bool WaitLockFree(int ms)
        {
            var name = LockName();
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
