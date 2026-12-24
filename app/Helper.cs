using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading.Tasks;

namespace FanCurveApp
{
    // v1.2.5: every program the app starts and waits for runs through here, inside its own Windows job object: the job ends
    // the program and everything it started when the call is over, when it takes longer than its limit, and when the app
    // itself ends, also by a crash or a forced end (Windows closes the job handle then). Three are outside it on purpose: the
    // update's swap script (it waits for the app to end, then replaces it), the PawnIO installer (elevated: Windows does not
    // let the app end it) and the restart of the fan task (outlive: it ends by itself within 60 s and always starts the task
    // again after it stopped it, so an app that ends in between never leaves the fans without their task).
    internal static class Helper
    {
        public sealed class Result { public int Code = -1; public string Out = "", Err = ""; public bool TimedOut; }

        // outlive: no job, and past the limit it is left to end by itself (TaskControl.RestartIfRunningPs has its own end)
        public static Result Run(ProcessStartInfo psi, int limitMs, bool outlive = false)
        {
            psi.UseShellExecute = false; psi.CreateNoWindow = true; psi.RedirectStandardOutput = psi.RedirectStandardError = true;
            var r = new Result();
            using (var job = outlive ? null : new Job())
            using (var p = Process.Start(psi))
            {
                bool inJob = job != null && job.Add(p);
                var so = p.StandardOutput.ReadToEndAsync(); var se = p.StandardError.ReadToEndAsync();
                r.TimedOut = !p.WaitForExit(limitMs);
                if (!r.TimedOut) { r.Code = p.ExitCode; Task.WaitAll(new Task[] { so, se }, 3000); }
                // whatever still runs goes: the program itself after its limit, or one it left behind holding its output
                if (!inJob && r.TimedOut && !outlive) try { p.Kill(true); } catch { }
                job?.Dispose();
                if (r.TimedOut && !outlive) p.WaitForExit(5000);
                if (Task.WaitAll(new Task[] { so, se }, 3000)) { r.Out = so.Result; r.Err = se.Result; }
                // Process.Dispose leaves the two pipes to a later collection: closed here, so repeated runs keep no handle
                p.StandardOutput.Dispose(); p.StandardError.Dispose();
            }
            return r;
        }

        // a growing pause before a helper that did not answer is tried again: 10 s, 20 s, 40 s ... at most 5 min
        public static TimeSpan Pause(int failures) => TimeSpan.FromSeconds(failures <= 0 ? 0 : Math.Min(300, 10 * Math.Pow(2, Math.Min(10, failures - 1))));

        sealed class Job : IDisposable
        {
            IntPtr h;
            public Job()
            {
                h = CreateJobObjectW(IntPtr.Zero, null);
                var i = new ExtendedLimits(); i.Basic.LimitFlags = 0x2000;   // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                if (h != IntPtr.Zero && !SetInformationJobObject(h, 9, ref i, Marshal.SizeOf<ExtendedLimits>())) Dispose();
            }
            public bool Add(Process p) { try { return h != IntPtr.Zero && AssignProcessToJobObject(h, p.Handle); } catch { return false; } }
            public void Dispose() { if (h != IntPtr.Zero) { CloseHandle(h); h = IntPtr.Zero; } }
        }
        [StructLayout(LayoutKind.Sequential)]
        struct BasicLimits { public long PerProcessTime, PerJobTime; public uint LimitFlags; public UIntPtr MinWs, MaxWs; public uint Active; public UIntPtr Affinity; public uint Priority, Scheduling; }
        [StructLayout(LayoutKind.Sequential)]
        struct ExtendedLimits { public BasicLimits Basic; public ulong Io0, Io1, Io2, Io3, Io4, Io5; public UIntPtr ProcessMemory, JobMemory, PeakProcess, PeakJob; }
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr attributes, string name);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int infoClass, ref ExtendedLimits info, int size);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool CloseHandle(IntPtr h);
    }
}
