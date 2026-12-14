// SPDX-License-Identifier: GPL-3.0-only
using System.Buffers.Binary;
using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Runtime.Versioning;

[SupportedOSPlatform("windows")]
internal sealed class NativeOutput : IDisposable
{
    private readonly string name = @"Local\BTHaptics.Feedback.v2." + Guid.NewGuid().ToString("N");
    private readonly MemoryMappedFile map;
    private readonly MemoryMappedViewAccessor view;
    private readonly EventWaitHandle stop;
    private readonly Mutex gate;
    private readonly byte[] frame = new byte[25];
    private Process? worker;

    public NativeOutput()
    {
        map = MemoryMappedFile.CreateNew(name, 1552);
        view = map.CreateViewAccessor();
        stop = new EventWaitHandle(false, EventResetMode.ManualReset, name + "_stop");
        gate = new Mutex(false, name + "_lock");
        frame[22] = (byte)'B';
        frame[23] = (byte)'2';
    }

    public void Start(string engine, ushort pid, string path)
    {
        var start = new ProcessStartInfo(engine)
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true
        };
        start.ArgumentList.Add("--bridge-feedback-v2");
        start.ArgumentList.Add(name);
        start.ArgumentList.Add(Environment.ProcessId.ToString(CultureInfo.InvariantCulture));
        start.ArgumentList.Add(pid.ToString("X4", CultureInfo.InvariantCulture));
        start.ArgumentList.Add(path);
        Publish();
        worker = Process.Start(start) ?? throw new IOException("Rust feedback worker failed to start.");
        var ready = worker.StandardOutput.ReadLineAsync();
        long began = Stopwatch.GetTimestamp();
        while (!ready.Wait(15))
        {
            if (Stopwatch.GetElapsedTime(began).TotalSeconds > 3) throw new TimeoutException("Feedback startup timeout.");
            Publish();
        }
        if (ready.Result != "FEEDBACK_READY v1") throw new IOException("Native feedback unavailable.");
    }

    public void Send(Feedback feedback, ReadOnlySpan<int> gains, bool triggers, byte lt = 0, byte rt = 0, bool motion = false)
    {
        frame[24] = motion ? (byte)1 : (byte)0;
        feedback.WriteLevels(frame.AsSpan(8, 14), gains, triggers, Stopwatch.GetTimestamp(), lt, rt);
        Publish();
    }

    public string Telemetry(bool motion) =>
        $"BRIDGE_LEVELS {frame[8]} {frame[9]} {frame[10]} {frame[11]} {frame[16]} {frame[20]} {(motion ? 1 : 0)}";

    private void Publish()
    {
        if (worker?.HasExited == true) throw new IOException("Native feedback stopped unexpectedly.");
        if (!gate.WaitOne(20)) throw new TimeoutException("Native feedback lock timeout.");
        try
        {
            BinaryPrimitives.WriteInt64LittleEndian(frame, Environment.TickCount64);
            view.WriteArray(0, frame, 0, frame.Length);
        }
        finally { gate.ReleaseMutex(); }
    }

    public void Dispose()
    {
        try
        {
            stop.Set();
            if (worker is null) return;
            if (!worker.WaitForExit(1500) || worker.ExitCode != 0 ||
                !worker.StandardOutput.ReadToEnd().Split('\n', StringSplitOptions.TrimEntries).Contains("FEEDBACK_CLOSED v1"))
                throw new IOException("Native feedback cleanup unconfirmed.");
        }
        finally
        {
            worker?.Dispose();
            gate.Dispose();
            stop.Dispose();
            view.Dispose();
            map.Dispose();
        }
    }

    public static void SelfTest(string engine)
    {
        using (var output = new NativeOutput())
        {
            output.Start(engine, 0, "-");
            var feedback = new Feedback();
            byte[] frame = new byte[19];
            frame[0] = 2; frame[1] = 16; frame[7] = frame[8] = 255;
            feedback.Accept(frame, Stopwatch.GetTimestamp());
            output.Send(feedback, [100, 100, 100, 100], false);
            if (output.worker!.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(1)).GetAwaiter().GetResult()
                != "SAMPLE [0, 0, 255, 0, 0, 0]") throw new InvalidDataException("Feedback sample mismatch.");
        }
        using (var output = new NativeOutput())
        {
            output.Start(engine, 0, "-");
            var feedback = new Feedback();
            byte[] frame = new byte[33];
            frame[0] = 1; frame[1] = 30; frame[3] = 13; frame[5] = 200; frame[6] = 100;
            frame[8] = 0x26; frame[9] = 1; frame[17] = 50; frame[19] = 0x21; frame[20] = 1;
            feedback.Accept(frame, Stopwatch.GetTimestamp());
            output.Send(feedback, [100, 100, 100, 100], true, motion: true);
            if (output.worker!.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(1)).GetAwaiter().GetResult()
                != "SAMPLE [50, 100, 100, 200, 255, 255]" || output.Telemetry(true) != "BRIDGE_LEVELS 50 100 100 200 2 2 1")
                throw new InvalidDataException("Six-channel feedback mismatch.");
        }
        var stalled = new NativeOutput();
        try
        {
            stalled.Start(engine, 0, "-");
            if (!stalled.worker!.WaitForExit(1500) || stalled.worker.ExitCode == 0)
                throw new InvalidDataException("Expired feedback did not stop the worker.");
        }
        finally
        {
            try { stalled.Dispose(); }
            catch (IOException) when (stalled.worker is not null) { /* expected failure after lease expiry */ }
        }
        Console.WriteLine("PASS: native IPC dry run, channel order, close and expiry");
    }
}
