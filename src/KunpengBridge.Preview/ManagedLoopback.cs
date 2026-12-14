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
        if (args is not ["--web-loopback-v1", var mapName, var pidText, var startText, var libPath]
            || !LoopbackContract.ValidMapName(mapName)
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

        var bridge = new Viiper(libPath);
        Span<byte> neutral = stackalloc byte[33];
        Protocol.WriteInput(neutral, default);
        try
        {
            bridge.Start(autoAttach: false);
            bridge.Send(neutral);
            reason = ExitReason(host, settings);
            if (reason is null) Console.WriteLine(LoopbackContract.Ready);
            long nextPulse = Environment.TickCount64 + 300;
            while (reason is null)
            {
                Thread.Sleep(20);
                reason = ExitReason(host, settings);
                if (reason is null && Environment.TickCount64 >= nextPulse)
                {
                    Console.WriteLine(LoopbackContract.Pulse);
                    nextPulse = Environment.TickCount64 + 300;
                }
            }
            // Nothing is attached to the host. Neutralize the virtual device before removing it.
            bridge.Send(neutral);
        }
        finally { bridge.Stop(); }

        if (reason != "stop") throw new IOException(reason);
        Console.WriteLine(LoopbackContract.Closed);
        return 0;
    }

    private static string? ExitReason(Process host, MemoryMappedViewAccessor settings)
    {
        if (host.HasExited) return "BTH_LOOPBACK_PARENT_LOST";
        if (settings.ReadInt32(LoopbackContract.StopOffset) != 0) return "stop";
        return LoopbackContract.HasLease(Environment.TickCount, settings.ReadInt32(LoopbackContract.LeaseOffset))
            ? null : "BTH_LOOPBACK_LEASE_EXPIRED";
    }
}
