// SPDX-License-Identifier: GPL-3.0-only
using System.Diagnostics;

// The controller may leave this stream silent. Do not synthesize orientation
// from the sticks, retain an old sample, or issue any configuration command.
internal sealed class Motion : IDisposable
{
    private readonly CancellationTokenSource stop = new();
    private readonly byte[] sample = new byte[12];
    private long stamp;
    private Task? reader;
    private readonly string? path;
    private long retryAfter;
    private volatile bool disposed;
    private int unavailableLogged;

    internal Motion(string? path)
    {
        this.path = path;
    }

    private async Task ReadAsync(string path, CancellationToken token)
    {
        try
        {
            await using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite,
                bufferSize: 1, FileOptions.Asynchronous);
            byte[] report = new byte[64];
            while (!token.IsCancellationRequested)
            {
                int n = await stream.ReadAsync(report, token);
                if (n == 0) break;
                Accept(report.AsSpan(0, n), Stopwatch.GetTimestamp());
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException)
        {
            if (Interlocked.Exchange(ref unavailableLogged, 1) == 0) Console.WriteLine("MOTION_UNAVAILABLE");
        }
    }

    internal void Accept(ReadOnlySpan<byte> report, long now)
    {
        if (report.Length != 64 || report[0] != 2 || report[1] != 0x35 || report[22] != 0xe7) return;
        lock (sample)
        {
            report[2..14].CopyTo(sample);
            stamp = sample.AsSpan().IndexOfAnyExcept((byte)0) < 0 ? 0 : now;
            if (stamp != 0) Volatile.Write(ref unavailableLogged, 0);
        }
    }

    internal bool Apply(Span<byte> input, long now)
    {
        if (path is not null && !disposed) EnsureReader(now);
        lock (sample)
        {
            var axes = input[19..31];
            axes.Clear();
            if (stamp == 0 || now < stamp || Stopwatch.GetElapsedTime(stamp, now).TotalMilliseconds >= 120)
                return false;
            // Experimental raw six-word order; axis signs and scale require fixture data.
            sample.CopyTo(axes);
            return true;
        }
    }

    private void EnsureReader(long now)
    {
        if (reader is { IsCompleted: false } || now < retryAfter) return;
        lock (sample) stamp = 0;
        retryAfter = now + Stopwatch.Frequency / 4;
        reader = Task.Run(() => ReadAsync(path!, stop.Token));
    }

    public void Dispose()
    {
        disposed = true;
        stop.Cancel();
        if (reader is not null && !reader.Wait(500)) throw new IOException("Motion reader did not stop.");
        stop.Dispose();
    }

    internal static void SelfTest()
    {
        using var stream = new Motion(null);
        byte[] report = new byte[64], input = new byte[33];
        report[0] = 2; report[1] = 0x35;
        for (int i = 2; i < 14; i++) report[i] = (byte)(i + 127);
        stream.Accept(report, 1);
        if (stream.Apply(input, 1)) throw new InvalidDataException("Bad motion marker accepted.");
        report[22] = 0xe7;
        stream.Accept(report, 1);
        if (!stream.Apply(input, 1) || !input.AsSpan(19,12).SequenceEqual(report.AsSpan(2,12))
            || stream.Apply(input, Stopwatch.Frequency) || input.Any(b => b != 0))
            throw new InvalidDataException("Motion sample order/expiry mismatch.");

        string missing = Path.Combine(Path.GetTempPath(), "bth-motion-" + Guid.NewGuid().ToString("N") + ".bin");
        try
        {
            using var restarted = new Motion(missing);
            Array.Clear(input);
            restarted.Apply(input, Stopwatch.GetTimestamp()); // open fails, reader ends
            if (restarted.reader is null || !restarted.reader.Wait(1000) || !restarted.reader.IsCompleted)
                throw new InvalidDataException("Motion reader did not finish its failed open.");
            File.WriteAllBytes(missing, report);
            long until = Environment.TickCount64 + 2000;
            while (!restarted.Apply(input, Stopwatch.GetTimestamp()) && Environment.TickCount64 < until)
                Thread.Sleep(20);
            if (!input.AsSpan(19,12).SequenceEqual(report.AsSpan(2,12)))
                throw new InvalidDataException("Motion reader did not restart after a failed open.");
        }
        finally { File.Delete(missing); }
    }
}
