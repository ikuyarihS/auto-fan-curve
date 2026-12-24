using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;

namespace FanCurveApp
{
    // FanCurveApp.exe --process-test: the app leaves nothing behind (v1.2.5), no window shown. This exe plays the helper that
    // stops answering ("hold": it starts a second one and sleeps) and the app that is ended by force ("owner"). Exit 0 =
    // every check passed; 1 = a check failed (each printed). tests/process.tests.ps1 runs it with the script's side.
    static class ProcessTest
    {
        [DllImport("user32.dll")] static extern int GetGuiResources(IntPtr process, int kind);
        static Process Raw(params string[] a)
        {
            var psi = new ProcessStartInfo(Environment.ProcessPath) { UseShellExecute = false, CreateNoWindow = true };
            foreach (var x in a) psi.ArgumentList.Add(x);
            return Process.Start(psi);
        }
        static ProcessStartInfo Psi(params string[] a) { var p = new ProcessStartInfo(Environment.ProcessPath); foreach (var x in a) p.ArgumentList.Add(x); return p; }
        // a program this run started, by its id and its exact start time (it writes both itself, "<id>-<ticks>.pid"): an id alone
        // can belong to another program by now, the installed app too. The handle taken here keeps the id from moving on
        static string Mark(Process p) => p.Id + "-" + p.StartTime.ToUniversalTime().Ticks;
        static Process Marked(string mark)
        {
            Process p = null;
            try { p = Process.GetProcessById(int.Parse(mark.Split('-')[0])); _ = p.SafeHandle; if (!p.HasExited && Mark(p) == mark) return p; } catch { }
            p?.Dispose(); return null;
        }
        static bool Alive(string mark) { using (var p = Marked(mark)) return p != null; }
        static bool Gone(IEnumerable<string> pids, int ms) { var sw = Stopwatch.StartNew(); while (pids.Any(Alive)) { if (sw.ElapsedMilliseconds > ms) return false; Thread.Sleep(50); } return true; }
        static string[] Pids(string dir, int want, int ms)
        {
            var sw = Stopwatch.StartNew();
            while (true)
            {
                var l = Directory.GetFiles(dir, "*.pid").Select(f => Path.GetFileNameWithoutExtension(f)).ToArray();
                if (l.Length >= want || sw.ElapsedMilliseconds > ms) return l;
                Thread.Sleep(50);
            }
        }
        static (int Handles, int Threads, int Gdi, int User) Count()
        {
            for (int i = 0; i < 3; i++) { GC.Collect(); GC.WaitForPendingFinalizers(); }
            using (var me = Process.GetCurrentProcess()) return (me.HandleCount, me.Threads.Count, GetGuiResources(me.Handle, 0), GetGuiResources(me.Handle, 1));
        }

        public static int Run(string[] a)
        {
            if (a.Length > 2)
            {
                using (var me = Process.GetCurrentProcess()) File.WriteAllText(Path.Combine(a[2], Mark(me) + ".pid"), "");
                switch (a[1])
                {
                    case "hold": Raw("--process-test", "sleep", a[2]).Dispose(); Thread.Sleep(90000); return 0;
                    case "sleep": Thread.Sleep(90000); return 0;
                    case "restart-if-running": { var st = TaskControl.RestartIfRunning(); Console.WriteLine(st.State + (st.Skipped ? " skipped " : " ") + st.Detail); return 0; }   // only against stub cmdlets (tests/faults.tests.ps1)
                    case "owner": Helper.Run(Psi("--process-test", "hold", a[2]), 80000); return 0;
                    case "leave": Raw("--process-test", "sleep", a[2]).Dispose(); Pids(a[2], 2, 10000); Console.WriteLine("left one"); return 0;
                }
                return 2;
            }
            int checks = 0, fails = 0;
            void Check(bool ok, string what) { checks++; if (!ok) fails++; Console.WriteLine((ok ? "PASS " : "FAIL ") + what); }
            string root = Path.Combine(Path.GetTempPath(), "fancurve-process-test-" + Guid.NewGuid().ToString("N"));
            string Dir(string n) { var d = Path.Combine(root, n); Directory.CreateDirectory(d); return d; }
            var all = new List<string>();
            try
            {
                using (var me = Process.GetCurrentProcess())
                {
                    string own = Mark(me), other = me.Id + "-" + (me.StartTime.ToUniversalTime().Ticks - 1);
                    Check(Alive(own) && !Alive(other) && !Alive(me.Id.ToString()), "a program that took over an old id is not counted as one of these, nor ended");
                }
                var d = Dir("hang"); var sw = Stopwatch.StartNew();
                var r = Helper.Run(Psi("--process-test", "hold", d), 4000); var pids = Pids(d, 2, 0); all.AddRange(pids);
                Check(r.TimedOut && sw.ElapsedMilliseconds < 12000 && pids.Length == 2 && Gone(pids, 3000), "a helper that stops answering is ended at its limit with the program it started (" + pids.Length + " programs, " + sw.ElapsedMilliseconds + " ms)");
                d = Dir("left"); r = Helper.Run(Psi("--process-test", "leave", d), 30000); pids = Pids(d, 2, 0); all.AddRange(pids);
                Check(r.Code == 0 && r.Out.Contains("left one") && pids.Length == 2 && Gone(pids, 3000), "a helper that ends but leaves a program behind: its answer is read, the program is ended");
                d = Dir("kill");
                using (var owner = Raw("--process-test", "owner", d))
                {
                    pids = Pids(d, 3, 20000); all.AddRange(pids);
                    bool ran = pids.Length == 3 && pids.All(Alive);
                    owner.Kill(); owner.WaitForExit(5000);
                    Check(ran && Gone(pids, 5000), "the app ended by force while a helper runs: the helper and its program end too (" + pids.Length + " programs)");
                }
                Check(Enumerable.Range(0, 8).Select(i => (int)Helper.Pause(i).TotalSeconds).SequenceEqual(new[] { 0, 10, 20, 40, 80, 160, 300, 300 }), "the pause before a helper is tried again grows: 10, 20, 40 ... at most 300 s");

                d = Dir("quick");
                void Quick() { Helper.Run(Psi("--find-config"), 20000); }
                for (int i = 0; i < 25; i++) Quick();
                var c0 = Count(); for (int i = 0; i < 25; i++) Quick(); var c1 = Count();
                Check(c1.Handles - c0.Handles <= 5 && c1.Threads - c0.Threads <= 3, "25 helper runs: handles " + c0.Handles + " -> " + c1.Handles + ", threads " + c0.Threads + " -> " + c1.Threads);

                var cfg = Path.Combine(Dir("win"), "fan-curve.json"); File.WriteAllText(cfg, "{\"minRpm\":2600,\"maxRpm\":5000,\"curve\":[[50,2600],[86,5000]]}");
                void Win() { var w = new MainWindow(cfg, true, false); w.Close(); }
                for (int i = 0; i < 5; i++) Win();
                c0 = Count(); for (int i = 0; i < 20; i++) Win(); c1 = Count();
                Check(c1.Handles - c0.Handles <= 10 && c1.Threads - c0.Threads <= 3 && c1.Gdi - c0.Gdi <= 5 && c1.User - c0.User <= 5, "20 windows built and closed: handles " + c0.Handles + " -> " + c1.Handles + ", threads " + c0.Threads + " -> " + c1.Threads + ", GDI " + c0.Gdi + " -> " + c1.Gdi + ", USER " + c0.User + " -> " + c1.User);
                MainWindow.UpdateWaitTest(cfg, Dir("update"), Check);
                for (int i = 0; i < 100; i++) TaskControl.Query();
                c0 = Count(); for (int i = 0; i < 300; i++) TaskControl.Query(); c1 = Count();
                Check(c1.Handles - c0.Handles <= 10 && c1.Threads - c0.Threads <= 3, "300 reads of the task state: handles " + c0.Handles + " -> " + c1.Handles + ", threads " + c0.Threads + " -> " + c1.Threads);
            }
            catch (Exception ex) { Check(false, "error: " + ex); }
            finally
            {
                // only programs this run started (Marked)
                foreach (var m in all) try { using (var p = Marked(m)) p?.Kill(); } catch { }
                try { Directory.Delete(root, true); } catch { }
            }
            Console.WriteLine(fails == 0 ? "process-test: " + checks + " checks passed" : "process-test: " + fails + " of " + checks + " checks failed");
            return fails == 0 ? 0 : 1;
        }
    }
}
