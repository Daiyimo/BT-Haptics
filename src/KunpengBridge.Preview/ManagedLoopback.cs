// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Runtime.Versioning;
using BTHaptics.BridgeProtocol;

internal static class ManagedLoopback
{
    [SupportedOSPlatform("windows")]
    public static int Run(string[] args)
    {
        StickTuning tuning = new();
        if (args is ["--web-native-v1", .., "--sticks", var json])
        {
            tuning = System.Text.Json.JsonSerializer.Deserialize<StickTuning>(json)
                ?? throw new ArgumentException("Missing stick settings.");
            if (!tuning.Enabled || tuning != tuning.Normalized()) throw new ArgumentException("Invalid stick settings.");
            args = args[..^2];
        }
        var left = new StickFilter(tuning);
        var right = new StickFilter(tuning.Right ?? tuning);
        bool isolate = args is ["--web-native-v1", _, _, _, _, _, _, _, "--isolate" or "--isolate-cycle"];
        bool native = isolate || args is ["--web-native-v1", _, _, _, _, _, _, _];
        if ((!native && args is not ["--web-loopback-v1", _, _, _, _, _])
            || args is not [_, var mapName, var pidText, var startText, var libPath, ..]
            || !LoopbackContract.ValidMapName(mapName, native)
            || !int.TryParse(pidText, NumberStyles.None, CultureInfo.InvariantCulture, out int pid) || pid <= 0
            || !long.TryParse(startText, NumberStyles.None, CultureInfo.InvariantCulture, out long birth)
            || !Path.IsPathFullyQualified(libPath))
            throw new ArgumentException("Invalid managed loopback arguments.");
        using var host = Process.GetProcessById(pid);
        // Open and hold the original process handle, preventing confusion after PID reuse.
        _ = host.SafeHandle;
        if (host.StartTime.ToFileTimeUtc() != birth) throw new IOException("BTH_LOOPBACK_PARENT_MISMATCH");
        using var map = MemoryMappedFile.OpenExisting(mapName, MemoryMappedFileRights.Read);
        using var settings = map.CreateViewAccessor(0, LoopbackContract.Size, MemoryMappedFileAccess.Read);
        string? reason = ExitReason(host, settings);
        if (reason is not null)
        {
            if (reason == "stop") { Console.WriteLine(LoopbackContract.Closed); return 0; }
            throw new IOException(reason);
        }

        var bridge = new Viiper(libPath, native ? args[7] : args[5]);
        Span<byte> neutral = stackalloc byte[33];
        Protocol.WriteInput(neutral, default);
        Isolation? isolation = null;
        bool stopFailed = false;
        try
        {
            ushort product = native ? ushort.Parse(args[5], NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture) : (ushort)0;
            uint slot = native ? Pad.FindUnique(product) : 0;
            if (isolate)
            {
                isolation = new Isolation(args[5], args[6], args[7], args[8] == "--isolate-cycle");
                slot = WaitForPad(product, host, settings);
            }
            reason = ExitReason(host, settings);
            if (reason == "stop")
            {
                isolation?.Dispose();
                isolation = null;
                Console.WriteLine(LoopbackContract.Closed);
                return 0;
            }
            if (reason is not null) throw new IOException("Bridge startup cancelled: " + reason);
            if (!bridge.Start(autoAttach: native, stillRequested: () => ExitReason(host, settings) is null))
            {
                isolation?.Dispose();
                isolation = null;
                if (ExitReason(host, settings) != "stop") throw new IOException("桥接启动已取消。");
                Console.WriteLine(LoopbackContract.Closed);
                return 0;
            }
            bridge.Send(neutral);
            NativeOutput? output = null;
            Motion? motion = null;
            bool failed = false;
            try
            {
                output = native ? new NativeOutput() : null;
                reason = ExitReason(host, settings);
                if (output is not null && reason is null)
                    output.Start(args[7], product, args[6]);
                motion = native ? new Motion(args[6]) : null;
                bool motionLive = false;
                reason ??= ExitReason(host, settings);
                if (reason is null) Console.WriteLine(LoopbackContract.Ready);
                long nextPulse = Environment.TickCount64 + 300;
                long started = Environment.TickCount64, sent = 0;
                Span<byte> input = stackalloc byte[33];
                Span<int> gains = stackalloc int[4];
                var loopPeriod = new TimingWindow();
                using var cadence = native ? new BridgeCadence() : null;
                long previousLoop = 0, lastInput = 0;
                while (reason is null)
                {
                    long loopStarted = Stopwatch.GetTimestamp();
                    if (native)
                    {
                        if (previousLoop != 0) loopPeriod.AddMicroseconds(Stopwatch.GetElapsedTime(previousLoop, loopStarted).TotalMicroseconds);
                        previousLoop = loopStarted;
                    }
                    if (output is not null)
                    {
                        if (Pad.FindUnique(product) != slot || Pad.GetState(slot, out var state) != 0)
                            throw new IOException("Selected XInput controller disconnected or ambiguous.");
                        int flags = settings.ReadInt32(28);
                        double dt = lastInput == 0 ? 0 : Stopwatch.GetElapsedTime(lastInput, loopStarted).TotalSeconds;
                        lastInput = loopStarted;
                        WriteMapped(input, state.Gamepad, left, right, dt, (flags & 1) != 0);
                        motionLive = (flags & 2) != 0 && motion!.Apply(input, Stopwatch.GetTimestamp());
                        bridge.Send(input);
                        sent++;
                        for (int i = 0; i < 4; i++) gains[i] = settings.ReadInt32(4 + i * 4);
                        output.Send(bridge.Feedback, gains, settings.ReadInt32(20) == 1, state.Gamepad.Lt, state.Gamepad.Rt, (flags & 2) != 0);
                        output.CheckAlive();
                    }
                    long now = Environment.TickCount64;
                    if (now >= nextPulse)
                    {
                        // Software mode has no physical input loop to detect a dead USB host.
                        if (!native) bridge.Send(neutral);
                        isolation?.Check();
                        Console.WriteLine(LoopbackContract.Pulse);
                        if (output is not null) Console.WriteLine(output.Telemetry(motionLive));
                        nextPulse = now + 300;
                        if (native && now - started >= 1000)
                        {
                            Console.WriteLine($"INPUT_RATE elapsed_ms={now - started} ds_writes={sent} {loopPeriod.Fields("loop_period")}");
                            loopPeriod.Reset();
                            started = now;
                            sent = 0;
                        }
                    }
                    if (cadence is null) Thread.Sleep(20);
                    else cadence.WaitForNextFrame();
                    reason = ExitReason(host, settings);
                }
            }
            catch
            {
                failed = true;
                throw;
            }
            finally
            {
                List<Exception> cleanupErrors = DisposeAll(motion, output);
                Exception? neutralError = null;
                try { bridge.Send(neutral); } catch (Exception error) { neutralError = error; }
                ReportCleanup(failed, cleanupErrors, neutralError);
            }
        }
        catch
        {
            stopFailed = true;
            throw;
        }
        finally
        {
            Exception? stopError = null;
            try { bridge.Stop(); } catch (Exception error) { stopError = error; }
            try { isolation?.Dispose(); } catch (Exception error) { stopError ??= error; }
            if (stopError is not null)
            {
                if (!stopFailed) throw stopError;
                Console.Error.WriteLine("Bridge teardown after failure: " + stopError.Message);
            }
        }

        if (reason != "stop") throw new IOException(reason);
        Console.WriteLine(LoopbackContract.Closed);
        return 0;
    }

    // A visibility change can transiently invalidate the XInput slot. Only
    // accept a unique matching controller before the first native output.
    private static uint WaitForPad(ushort product, Process host, MemoryMappedViewAccessor settings)
    {
        long until = Environment.TickCount64 + 4000;
        while (ExitReason(host, settings) is null)
        {
            try { return Pad.FindUnique(product); }
            catch (IOException) when (Environment.TickCount64 < until) { Thread.Sleep(100); }
        }
        return uint.MaxValue;
    }

    internal static void WriteMapped(Span<byte> input, Pad.Controls raw, StickFilter left, StickFilter right,
        double dt, bool touch)
    {
        var pad = raw;
        (pad.Lx, pad.Ly) = left.Apply(raw.Lx, raw.Ly, dt);
        (pad.Lt, pad.Rt) = left.Triggers(raw.Lt, raw.Rt);
        bool gesture = touch && Protocol.TouchActive(raw);
        (pad.Rx, pad.Ry) = gesture ? right.Apply(0, 0, dt) : right.Apply(raw.Rx, raw.Ry, dt);
        Protocol.WriteInput(input, pad, touch ? raw : default);
    }

    [SupportedOSPlatform("windows")]
    internal static List<Exception> DisposeAll(Motion? motion, NativeOutput? output)
    {
        List<Exception> errors = [];
        try { motion?.Dispose(); } catch (Exception error) { errors.Add(error); }
        try { output?.Dispose(); } catch (Exception error) { errors.Add(error); }
        return errors;
    }

    internal static void ReportCleanup(bool failed, List<Exception> cleanupErrors, Exception? neutralError)
    {
        if (failed)
        {
            foreach (Exception error in cleanupErrors)
                Console.Error.WriteLine("Bridge cleanup after failure: " + error.Message);
            if (neutralError is not null)
                Console.Error.WriteLine("Bridge neutral send after failure: " + neutralError.Message);
            return;
        }
        if (cleanupErrors.Count > 0) throw cleanupErrors[0];
        if (neutralError is not null) throw neutralError;
    }

    private static string? ExitReason(Process host, MemoryMappedViewAccessor settings)
    {
        if (host.HasExited) return "BTH_LOOPBACK_PARENT_LOST";
        if (settings.ReadInt32(LoopbackContract.StopOffset) != 0) return "stop";
        int lease = settings.ReadInt32(LoopbackContract.LeaseOffset);
        return LoopbackContract.HasLiveLease(lease, Environment.TickCount)
            ? null : "BTH_LOOPBACK_LEASE_EXPIRED";
    }
}
