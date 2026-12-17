// SPDX-License-Identifier: GPL-3.0-only
namespace KP70Studio.Core;

public sealed record OutputSnapshot(int[] Peaks, long[] Counts, int[] Reasons, int[][] History);

// Access under the session gate. Snapshots are non-destructive for multiple tabs.
internal sealed class OutputDiagnostics
{
    private readonly Queue<(long Time, int[] Peaks, int[] Reasons)> frames = new();
    private long[] counts = new long[6];

    internal void Clear() => frames.Clear();

    internal void Accept(string line, long now)
    {
        string[] fields = line.Split(' ');
        if (fields.Length != 19 || fields[0] != "D6") return;
        long[] next = new long[6];
        int[] peaks = new int[6], reasons = new int[6];
        for (int i = 0; i < 6; i++)
        {
            if (!int.TryParse(fields[1+i], out peaks[i]) || peaks[i] is < 0 or > 100
                || !long.TryParse(fields[7+i], out next[i]) || next[i] is < 0 or > uint.MaxValue
                || !int.TryParse(fields[13+i], out reasons[i]) || reasons[i] is < 0 or > 6) return;
        }
        counts = next;
        frames.Enqueue((now, peaks, reasons));
        while (frames.Count > 48) frames.Dequeue();
    }

    internal OutputSnapshot? Read(long now)
    {
        while (frames.TryPeek(out var first) && now - first.Time > 1500) frames.Dequeue();
        if (frames.Count == 0 || now - frames.Last().Time > 250) return null;
        int[] peaks = new int[6], reasons = new int[6];
        foreach (var frame in frames)
        {
            if (now - frame.Time > 250) continue;
            for (int i = 0; i < 6; i++)
            {
                if (frame.Peaks[i] < peaks[i]) continue;
                peaks[i] = frame.Peaks[i];
                reasons[i] = frame.Reasons[i];
            }
        }
        return new(peaks, counts, reasons, frames.Select(f => f.Peaks).ToArray());
    }
}
