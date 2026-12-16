// SPDX-License-Identifier: GPL-3.0-only
using System.Globalization;
using System.Diagnostics;
using System.Runtime.InteropServices;

// Timer resolution is process-local. Run only for the selected native bridge.
internal sealed class BridgeCadence : IDisposable
{
    [DllImport("winmm.dll")] private static extern uint timeBeginPeriod(uint milliseconds);
    [DllImport("winmm.dll")] private static extern uint timeEndPeriod(uint milliseconds);

    private static readonly long Period = Stopwatch.Frequency / 250;
    private bool acquired = timeBeginPeriod(1) == 0;
    private long deadline = Stopwatch.GetTimestamp();

    public void WaitForNextFrame()
    {
        long now = Stopwatch.GetTimestamp();
        // Skip missed slots. Never send a burst of stale frames to catch up.
        deadline += (1 + Math.Max(0, now - deadline) / Period) * Period;
        while (now < deadline)
        {
            Thread.Sleep((int)Math.Ceiling((deadline - now) * 1000d / Stopwatch.Frequency));
            now = Stopwatch.GetTimestamp();
        }
    }

    public void Dispose()
    {
        if (acquired) timeEndPeriod(1);
        acquired = false;
    }
}

// Small fixed-window summary for the loop cadence and benchmark lines.
internal sealed class TimingWindow
{
    private readonly List<double> samples = [];
    private double max;

    public void AddMicroseconds(double value)
    {
        samples.Add(value);
        max = Math.Max(max, value);
    }

    public string Fields(string name)
    {
        if (samples.Count == 0) return Invariant($"{name}_p50_us=0 {name}_p95_us=0 {name}_p99_us=0 {name}_max_us=0");
        double[] ordered = [.. samples];
        Array.Sort(ordered);
        double Q(double fraction) =>
            ordered[Math.Clamp((int)Math.Ceiling(ordered.Length * fraction) - 1, 0, ordered.Length - 1)];
        return Invariant($"{name}_n={samples.Count} {name}_p50_us={Q(0.5):0} {name}_p95_us={Q(0.95):0} {name}_p99_us={Q(0.99):0} {name}_max_us={max:0}");
    }

    public void Reset()
    {
        samples.Clear();
        max = 0;
    }

    private static string Invariant(FormattableString value) =>
        value.ToString(CultureInfo.InvariantCulture);
}
