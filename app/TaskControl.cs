using System;
using System.Diagnostics;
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
        public static TaskState Stop() => Act("Stop-ScheduledTask", "Ready");

        public static TaskState Restart()
        {
            var s = Stop();
            return s.State == "Error" ? s : Start();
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
