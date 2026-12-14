// SPDX-License-Identifier: GPL-3.0-only
using System.Globalization;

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
