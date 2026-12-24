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
                // released by hand, not left to a collection: this runs every 3 s
                object folder = s.GetFolder("\\"), task = null;
                int st;
                try { task = ((dynamic)folder).GetTask(TaskName); st = (int)((dynamic)task).State; }
                finally { if (task != null) Marshal.FinalReleaseComObject(task); Marshal.FinalReleaseComObject(folder); }
                return new TaskState { State = st >= 0 && st < Names.Length ? Names[st] : "Unknown" };
            }
            catch (COMException ex) when ((uint)ex.HResult == 0x80070002) { return NotFound(); }
            catch (Exception) { return QueryPs(); }
            finally { if (svc != null) try { Marshal.FinalReleaseComObject(svc); } catch { } }
        }

        static TaskState NotFound() =>
            new TaskState { State = "NotFound", Detail = $"no scheduled task named {TaskName}; run install-task.ps1 in an admin shell once" };

        // the slow way round, polled like the COM read: when it does not answer it is left alone for a growing pause
        static readonly object psLock = new object(); static int psFails; static DateTime psNext; static TaskState psLast;
        static TaskState QueryPs()
        {
            lock (psLock)
            {
                if (psLast != null && DateTime.UtcNow < psNext) return psLast;
                psLast = QueryPsNow(out bool answered);
                psFails = answered ? 0 : psFails + 1;
                psNext = DateTime.UtcNow + Helper.Pause(psFails);
                return psLast;
            }
        }
        static TaskState QueryPsNow(out bool answered)
        {
            answered = true;
            var r = Ps($"$ErrorActionPreference='Stop'; [string](Get-ScheduledTask -TaskName '{TaskName}').State");
            if (r.Code == 0 && r.Output.Length > 0) return new TaskState { State = r.Output.Trim() };
            if (r.Output.Contains("No MSFT_ScheduledTask")) return NotFound();
            answered = false;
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
            // a restart still under way (its app was ended by force) would start the task again after this stop: it ends first
            WaitLockFree(65000, ".restart");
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
        public static TaskState Restart() => RunRestart(true);

        // the restart of Save and of the first start after an update: ONE powershell call reads the task state and runs
        // Stop and Start only while Get-ScheduledTask reads Running right there, so a task turned off in Task Scheduler after
        // the app last read it (that read plus the spawn of a powershell take about a second) stays off; a separate read
        // and then a Stop call left that gap open, and the Start turned the stopped task back on. Between Stop and Start it
        // waits for the old script to free its lock (as WaitLockFree). __TASK__ and __MUTEX__ are filled in; the text holds
        // no double quote, so a test can lift it from this file and run it against stub cmdlets.
        // v1.2.5: it runs outside the app's job (Helper.Run outlive), so an app ended by force between Stop and Start no longer
        // leaves the task stopped. It says nothing before it is done (nobody may be reading any more); whatever fails after the
        // Stop, the Start still comes: tried twice a second until it is accepted, up to 58 s from the start of this program. A
        // Stop is only sent in its first 20 s (Windows slower than that: the task is left running), and one that takes effect
        // late is waited for, since a Start before it would be undone by it. A cmdlet that hangs: from 40 s on a second thread
        // starts the task whenever it is found stopped, and after 60 s (64 s while that has not worked yet) the program ends
        // itself. While it runs it holds <lock name>.restart (Stop waits for it).
        internal const string RestartIfRunningPs =
            "$ErrorActionPreference='Stop'; $n='__TASK__'; $out=@(); $err=$null; $f=[hashtable]::Synchronized(@{ n=$n; off=$false; on=$false }); $t=[Diagnostics.Stopwatch]::StartNew(); " +
            "$late=[powershell]::Create().AddScript('param($f) Start-Sleep 40; while ($true) { if ($f.off) { try { if (-not $f.on -or [string](Get-ScheduledTask -TaskName $f.n).State -ne ''Running'') { Start-ScheduledTask -TaskName $f.n; $f.on=$true } } catch { } }; Start-Sleep -Milliseconds 500 }').AddArgument($f); [void]$late.BeginInvoke(); " +
            "$end=[powershell]::Create().AddScript('param($f) Start-Sleep 60; for ($i=0; $i -lt 16 -and $f.off -and -not $f.on; $i++) { Start-Sleep -Milliseconds 250 }; [Diagnostics.Process]::GetCurrentProcess().Kill()').AddArgument($f); [void]$end.BeginInvoke(); " +
            "$k=$null; try { $k=New-Object Threading.Mutex($false, '__MUTEX__.restart') } catch { }; $down=$false; " +
            "try { $s=[string](Get-ScheduledTask -TaskName $n).State; " +
            "if ($s -ne 'Running') { $out+=('restart:skipped ' + $s) } else { " +
            "if ($t.Elapsed.TotalSeconds -gt 20) { throw 'Windows took too long to answer, so the task was left running as it is' }; " +
            "$f.off=$true; try { Stop-ScheduledTask -TaskName $n } catch { if ([string](Get-ScheduledTask -TaskName $n).State -eq 'Running') { $f.off=$false; throw } }; $out+='restart:stopped'; " +
            "while ($t.Elapsed.TotalSeconds -lt 40) { if ([string](Get-ScheduledTask -TaskName $n).State -ne 'Running') { $down=$true; break }; Start-Sleep -Milliseconds 250 }; " +
            "$sw=[Diagnostics.Stopwatch]::StartNew(); " +
            "while ($sw.ElapsedMilliseconds -lt 15000) { $m=$null; $held=$true; try { $held=[Threading.Mutex]::TryOpenExisting('__MUTEX__', [ref]$m); if ($held) { $m.Dispose() } } catch [UnauthorizedAccessException] { $held=$true }; if (-not $held) { break }; Start-Sleep -Milliseconds 200 } } " +
            "} catch { $err=$_ }; " +
            "while ($f.off) { $s=''; try { $s=[string](Get-ScheduledTask -TaskName $n).State } catch { }; " +
            "if ($s -eq 'Running') { if ($down) { $f.off=$false } } else { $down=$true; try { Start-ScheduledTask -TaskName $n; $f.off=$false } catch { $err=$_ } }; " +
            "if (-not $f.off) { $err=$null; $out+='restart:started'; break }; " +
            "if ($t.Elapsed.TotalSeconds -ge 58) { if (-not $err) { $err='the task did not stop' }; break }; Start-Sleep -Milliseconds 500 }; " +
            "[void]$late.BeginStop($null, $null); [void]$end.BeginStop($null, $null); if ($k) { $k.Dispose() }; $out; if ($err) { throw $err }";

        public static TaskState RestartIfRunning() => RunRestart(false);

        // always: also a task that is off
        static TaskState RunRestart(bool always)
        {
            var text = RestartIfRunningPs.Replace("__TASK__", TaskName).Replace("__MUTEX__", LockName().Replace("'", "''"));
            if (always) text = text.Replace("if ($s -ne 'Running')", "if ($false)");
            var r = Ps(text, 75000);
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
                // it ended itself at its limit (a cmdlet hung) and said nothing: a task that is not back puts the fan to auto
                if (r.TimedOut || outp.Length == 0)
                {
                    var q = Query(); var late = new TaskState { State = "Error", Detail = "restart failed: Windows did not answer in a minute" };
                    return q.Running || q.State == "Queued" ? late : AfterStart(late);
                }
                // nothing stopped yet: nothing changed; stopped but not started again: the fan goes back to auto below
                if (stop < 0) return !always && outp.Contains("No MSFT_ScheduledTask") ? NotFound() : new TaskState { State = "Error", Detail = "restart failed: " + FirstLine(outp) };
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
            var psi = new ProcessStartInfo("powershell.exe");
            foreach (var a in new[] { "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", script, "-RestoreAuto" })
                psi.ArgumentList.Add(a);
            if (cfg != null && File.Exists(cfg)) { psi.ArgumentList.Add("-Config"); psi.ArgumentList.Add(Path.GetFullPath(cfg)); }
            for (int attempt = 0; ; attempt++)
            {
                var p = Helper.Run(psi, LimitMs);
                if (p.TimedOut) return "fan-curve.ps1 -RestoreAuto did not finish in " + LimitMs / 1000 + " s";
                if (p.Code == 0) return null;
                if (p.Code == 4) { if (attempt < 3) { WaitLockFree(5000); continue; } return "another fan-curve.ps1 still holds the fan (the task, or a calibrate run)"; }
                var outp = (p.Out + "\n" + p.Err).Trim();
                var fail = outp.IndexOf("restore failed", StringComparison.OrdinalIgnoreCase);
                return $"fan-curve.ps1 -RestoreAuto exit {p.Code}: " + FirstLine(fail >= 0 ? outp.Substring(fail) : outp);
            }
        }

        // the script's single-instance lock name (same rule as fan-curve.ps1)
        static string LockName()
        {
            var t = Environment.GetEnvironmentVariable("FANCURVE_TEST_MUTEX");
            return string.IsNullOrEmpty(t) ? @"Global\RazerFanCurve" : @"Global\FanCurveTest-" + t;
        }

        // true once no process holds the script's single-instance lock (same name rule as fan-curve.ps1), or after ms
        // (which ".restart": the lock a restart holds while it runs)
        public static bool WaitLockFree(int ms, string which = "")
        {
            var name = LockName() + which;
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

        // how long a helper powershell may take (FANCURVE_TEST_HELPERMS: tests)
        static int LimitMs => int.TryParse(Environment.GetEnvironmentVariable("FANCURVE_TEST_HELPERMS"), out var ms) && ms > 0 ? ms : 60000;
        // outliveMs over 0: outside the app's job, waited for that long (the restart, which has its own end)
        static (int Code, string Output, bool TimedOut) Ps(string command, int outliveMs = 0)
        {
            var psi = new ProcessStartInfo("powershell.exe");
            foreach (var a in new[] { "-NoProfile", "-NonInteractive", "-Command", command }) psi.ArgumentList.Add(a);
            int limit = outliveMs > 0 ? outliveMs : LimitMs;
            var p = Helper.Run(psi, limit, outliveMs > 0);
            return (p.Code, (p.TimedOut ? "powershell did not answer in " + limit / 1000 + " s\n" : "") + (p.Out + "\n" + p.Err).Trim(), p.TimedOut);
        }
    }
}
