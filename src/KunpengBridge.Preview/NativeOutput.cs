// SPDX-License-Identifier: GPL-3.0-only
using System.Buffers.Binary;
using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

[SupportedOSPlatform("windows")]
internal sealed class NativeOutput : IDisposable
{
    private const int AckOffset = 32;
    private const int AckSequenceOffset = 40;
    private const int RequestSequenceOffset = 48;
    internal const long AckTimeoutMs = 1000;
    private readonly string name = @"Local\BTHaptics.Feedback.v2." + Guid.NewGuid().ToString("N");
    private readonly MemoryMappedFile map;
    private readonly MemoryMappedViewAccessor view;
    private readonly EventWaitHandle stop;
    private readonly Mutex gate;
    private readonly byte[] frame = new byte[25];
    private Process? worker;
    private long requestSequence;
    private bool receivedTriggerBlock;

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

    public long Send(Feedback feedback, ReadOnlySpan<int> gains, bool triggers, byte lt = 0, byte rt = 0, bool motion = false)
    {
        receivedTriggerBlock = feedback.ReceivedTriggerBlock;
        frame[24] = motion ? (byte)1 : (byte)0;
        feedback.WriteLevels(frame.AsSpan(8, 14), gains, triggers, Stopwatch.GetTimestamp(), lt, rt);
        requestSequence++;
        Publish();
        return requestSequence;
    }

    public void CheckAlive()
    {
        if (worker?.HasExited == true) throw new IOException("Native feedback stopped unexpectedly.");
        // Read the acknowledgement before now so a concurrent worker update is
        // always newer than the sampled tick instead of yielding a negative age.
        long acknowledged = view.ReadInt64(AckOffset);
        long now = Environment.TickCount64;
        if (acknowledged <= 0 || now - acknowledged >= AckTimeoutMs)
            throw new IOException("Native feedback worker stopped responding.");
    }

    private long ReadAckSequence() => view.ReadInt64(AckSequenceOffset);
    private static void WaitForAck(NativeOutput output, long request)
    {
        long until = Environment.TickCount64 + 1000;
        while (output.ReadAckSequence() != request)
        {
            if (Environment.TickCount64 >= until) throw new InvalidDataException("Feedback acknowledgement timed out.");
            Thread.Sleep(1);
        }
    }

    public string Telemetry(bool motion) =>
        $"BRIDGE_LEVELS {frame[8]} {frame[9]} {frame[10]} {frame[11]} {frame[16]} {frame[20]} {(motion ? 1 : 0)} {(receivedTriggerBlock ? 1 : 0)}";

    private void Publish()
    {
        if (worker?.HasExited == true) throw new IOException("Native feedback stopped unexpectedly.");
        if (!gate.WaitOne(20)) throw new TimeoutException("Native feedback lock timeout.");
        try
        {
            BinaryPrimitives.WriteInt64LittleEndian(frame, Environment.TickCount64);
            view.WriteArray(0, frame, 0, frame.Length);
            view.Write(RequestSequenceOffset, requestSequence);
        }
        finally { gate.ReleaseMutex(); }
    }

    public void Dispose()
    {
        try
        {
            stop.Set();
            if (worker is null) return;
            if (!worker.WaitForExit(1500))
            {
                try { worker.Kill(entireProcessTree: true); } catch (InvalidOperationException) when (worker.HasExited) { }
                worker.WaitForExit(1000);
                throw new IOException("Native feedback cleanup unconfirmed: worker killed after stop timeout.");
            }
            string[] lines = worker.StandardOutput.ReadToEnd().Split('\n', StringSplitOptions.TrimEntries);
            foreach (string line in lines.Where(line => line.StartsWith("PERF ", StringComparison.Ordinal)))
                Console.WriteLine(line);
            if (worker.ExitCode != 0 || !lines.Contains("FEEDBACK_CLOSED v1"))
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
            long request = output.Send(feedback, [100, 100, 100, 100], false);
            if (output.worker!.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(1)).GetAwaiter().GetResult()
                != "SAMPLE [0, 0, 255, 0, 0, 0]") throw new InvalidDataException("Feedback sample mismatch.");
            WaitForAck(output, request);
            Thread.Sleep(60);
            if (output.ReadAckSequence() != request)
                throw new InvalidDataException("Feedback acknowledgement advanced without a new request.");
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
                != "SAMPLE [50, 100, 100, 200, 255, 255]" || output.Telemetry(true) != "BRIDGE_LEVELS 50 100 100 200 8 10 1 1")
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

        var hung = new NativeOutput();
        List<IntPtr> suspended = [];
        bool disposed = false;
        try
        {
            hung.Start(engine, 0, "-");
            hung.Send(new Feedback(), [0, 0, 0, 0], false);
            suspended = Suspend(hung.worker!);
            if (suspended.Count == 0 || hung.worker!.HasExited)
                throw new InvalidDataException("Could not suspend the owned feedback worker.");
            Thread.Sleep((int)AckTimeoutMs + 200);
            IOException? primary = null;
            try { hung.CheckAlive(); }
            catch (IOException error) when (error.Message.Contains("stopped responding")) { primary = error; }
            if (primary is null) throw new InvalidDataException("A suspended feedback worker was not detected.");
            int workerId = hung.worker!.Id;
            List<Exception> cleanup = ManagedLoopback.DisposeAll(null, hung);
            disposed = true;
            if (cleanup.Count == 0) throw new InvalidDataException("Suspended worker cleanup unexpectedly confirmed.");
            bool alive = true;
            try { using var leftover = Process.GetProcessById(workerId); alive = !leftover.HasExited; }
            catch (ArgumentException) { alive = false; }
            if (alive) throw new InvalidDataException("A stopped feedback worker was not killed.");
            if (!primary.Message.Contains("stopped responding"))
                throw new InvalidDataException("The acknowledgement failure was not preserved.");
        }
        finally
        {
            Resume(suspended);
            if (!disposed) { try { hung.Dispose(); } catch (IOException) { /* stale frame after resume */ } }
        }
        try { ManagedLoopback.ReportCleanup(true, [new IOException("cleanup")], new IOException("neutral")); }
        catch { throw new InvalidDataException("Cleanup after failure replaced the primary error."); }
        bool cleanupReported = false;
        try { ManagedLoopback.ReportCleanup(false, [new IOException("cleanup")], new IOException("neutral")); }
        catch (IOException error) when (error.Message == "cleanup") { cleanupReported = true; }
        if (!cleanupReported) throw new InvalidDataException("Cleanup error was not reported on success.");
        Console.WriteLine("PASS: native IPC dry run, channel order, close and expiry, stalled worker acknowledgement");
    }

    public static void Benchmark(string engine)
    {
        const int targetHz = 250;
        using var output = new NativeOutput();
        output.Start(engine, 0, "-");
        var feedback = new Feedback();
        int[] gains = [100, 100, 100, 100];
        var ack = new TimingWindow();
        var period = new TimingWindow();
        long periodTicks = Stopwatch.Frequency / targetHz;
        long started = Stopwatch.GetTimestamp(), next = started + periodTicks, previous = 0;
        int frames = 0;
        while (Stopwatch.GetElapsedTime(started).TotalSeconds < 3)
        {
            while (Stopwatch.GetTimestamp() < next) Thread.SpinWait(64);
            long sent = Stopwatch.GetTimestamp();
            long request = output.Send(feedback, gains, false);
            long limit = sent + Stopwatch.Frequency;
            while (output.ReadAckSequence() != request)
            {
                if (Stopwatch.GetTimestamp() > limit) throw new IOException("Feedback acknowledgement timeout.");
                Thread.SpinWait(64);
            }
            long done = Stopwatch.GetTimestamp();
            ack.AddMicroseconds(Stopwatch.GetElapsedTime(sent, done).TotalMicroseconds);
            if (previous != 0) period.AddMicroseconds(Stopwatch.GetElapsedTime(previous, sent).TotalMicroseconds);
            previous = sent;
            frames++;
            output.CheckAlive();
            next += periodTicks;
            if (next < done) next = done + periodTicks;
        }
        Console.WriteLine(FormattableString.Invariant(
            $"BRIDGE_BENCH mode=feedback-dry-run frames={frames} elapsed_ms={Stopwatch.GetElapsedTime(started).TotalMilliseconds:0} target_period_us={1000000 / targetHz} {ack.Fields("ack_roundtrip")} {period.Fields("send_period")}"));
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenThread(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint id);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint SuspendThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr handle);

    private static List<IntPtr> Suspend(Process worker)
    {
        List<IntPtr> suspended = [];
        foreach (ProcessThread thread in worker.Threads)
        {
            IntPtr handle = OpenThread(0x0002, false, (uint)thread.Id);
            if (handle == IntPtr.Zero) continue;
            if (SuspendThread(handle) == uint.MaxValue)
            {
                CloseHandle(handle);
                continue;
            }
            suspended.Add(handle);
        }
        return suspended;
    }

    private static void Resume(List<IntPtr> suspended)
    {
        foreach (IntPtr handle in suspended)
        {
            uint remaining = ResumeThread(handle);
            while (remaining > 0 && remaining != uint.MaxValue) remaining = ResumeThread(handle);
            if (remaining == uint.MaxValue) Console.Error.WriteLine("ResumeThread failed for a suspended feedback worker thread.");
            CloseHandle(handle);
        }
        suspended.Clear();
    }
}
