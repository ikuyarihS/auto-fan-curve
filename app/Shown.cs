// v1.1.1: one formatter for every number the app shows (owner 2026-12-11: "091829381923 numbers behind the dot"):
// temperatures one decimal, percent and rpm whole numbers. The gauges, the Fans rows, the Temperatures card, the chart
// labels, the status line and every log line the app renders go through it; a raw sensor float such as
// 71.6250076293945 (the script logs LibreHardwareMonitor's value as it reads it) never reaches the screen.
using System;
using System.Globalization;
using System.Text.RegularExpressions;

namespace FanCurveApp
{
    public static class Shown
    {
        static readonly CultureInfo Inv = CultureInfo.InvariantCulture;

        // a temperature: one decimal ("71.6"), rounded half away from zero
        public static string Temp(double v) => Math.Round(v, 1, MidpointRounding.AwayFromZero).ToString("0.0", Inv);
        public static string TempC(double v) => Temp(v) + " °C";
        // a percent or an rpm: a whole number ("83", "1607"); rpm has no thousands separator anywhere (the gauges, the
        // Fans rows, the chart labels and the Now line read the same "1607 rpm")
        public static string Whole(double v) => Math.Round(v, MidpointRounding.AwayFromZero).ToString("0", Inv);
        public static string Rpm(double v) => Whole(v);
        public static string Pct(double v) => Whole(v) + "%";
        // a setting shown back in a sentence (seconds, a factor): at most one decimal ("15", "2.5")
        public static string Short(double v) => Math.Round(v, 1, MidpointRounding.AwayFromZero).ToString("0.#", Inv);
        // watts (the CPU power card): a whole number ("80" for 79.84375)
        public static string Watts(double v) => Whole(v);

        static bool Num(string s, out double v) => double.TryParse((s ?? "").Trim(), NumberStyles.Float, Inv, out v);
        // the same for a value read from the log as text; anything that is not a number ("-", "") stays as it is
        public static string Temp(string raw) => Num(raw, out var v) ? Temp(v) : raw ?? "";
        public static string Whole(string raw) => Num(raw, out var v) ? Whole(v) : raw ?? "";

        // a log line as the app shows it: every temperature in it to one decimal. A temperature is the value of a temp
        // key (cpu=, gpu=, avg=, room=, outdoor=, indoor ... the keys the script logs) or a number followed by "C" or
        // "°C"; whole numbers (rpm, %, seconds) and short decimals (0.3) are left alone, so nothing else changes meaning
        static readonly Regex TempKey = new Regex(@"(?<k>\b(?:cpu|gpu|avg|room|outdoor|indoor|ambient|temp|max|raw|ema)=)(?<v>-?\d+\.\d+)(?![\d.])", RegexOptions.IgnoreCase | RegexOptions.Compiled);
        static readonly Regex TempUnit = new Regex(@"(?<![\w.])(?<v>-?\d+\.\d+)(?<u>\s?°?C\b)", RegexOptions.Compiled);
        public static string Line(string line)
        {
            if (string.IsNullOrEmpty(line)) return line ?? "";
            string s = TempKey.Replace(line, m => m.Groups["k"].Value + Temp(m.Groups["v"].Value));
            return TempUnit.Replace(s, m => Temp(m.Groups["v"].Value) + m.Groups["u"].Value);
        }
    }
}
