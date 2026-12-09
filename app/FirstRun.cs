using System;
using System.IO;
using System.Text;

namespace FanCurveApp
{
    // First run: no fan-curve.json yet, so the app writes the generic defaults (the same as fan-curve.ps1's built-in ones):
    // backend auto (razer-cli, then LibreHardwareMonitor board fans, else monitor-only), CPU temp from LibreHardwareMonitor,
    // no machine paths, no device id, no place (the hero then asks for a city; the room-temp floor stays off until one is set).
    public static class FirstRun
    {
        public const string DefaultConfig = @"{
    ""backend"":  ""auto"",
    ""onExit"":  ""auto"",
    ""intervalSec"":  3,
    ""avgSamples"":  4,
    ""hysteresisC"":  3,
    ""minRpm"":  2600,
    ""maxRpm"":  5000,
    ""fallbackRpm"":  4000,
    ""verifyEveryLoops"":  5,
    ""curve"":  [
                  [
                      50,
                      2600
                  ],
                  [
                      60,
                      3000
                  ],
                  [
                      68,
                      3500
                  ],
                  [
                      74,
                      4000
                  ],
                  [
                      80,
                      4600
                  ],
                  [
                      86,
                      5000
                  ]
              ],
    ""cpuSource"":  ""lhm"",
    ""hwinfoEnabled"":  false
}
";

        // true when it wrote the defaults; an existing config is never touched
        public static bool EnsureConfig(string cfg)
        {
            try
            {
                if (File.Exists(cfg)) return false;
                Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(cfg)));
                File.WriteAllText(cfg, DefaultConfig, new UTF8Encoding(false));
                return true;
            }
            catch { return false; }
        }
    }

    // PawnIO: the kernel driver LibreHardwareMonitor needs to read the CPU temp. The app only checks for it (its service
    // key) and links the official installer; it never installs a driver. env FANCURVE_PAWNIO_STUB=installed|missing for tests.
    public static class PawnIo
    {
        public const string InstallUrl = "https://pawnio.eu/";

        public static bool Installed()
        {
            var stub = Environment.GetEnvironmentVariable("FANCURVE_PAWNIO_STUB");
            if (!string.IsNullOrEmpty(stub)) return stub == "installed";
            try { using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\PawnIO")) return k != null; }
            catch { return false; }
        }
    }
}
