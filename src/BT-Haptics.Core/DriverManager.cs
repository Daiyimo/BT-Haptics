// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using Microsoft.Win32;

namespace KP70Studio.Core;

// The preview can inspect existing prerequisites. Neither build manages drivers.
public sealed class DriverManager(LaunchMode mode = LaunchMode.Standard)
{
    private readonly object gate = new();
    private DriverStatus? cached;
    private long sampledAt;

    internal DriverStatus GetPollingStatus()
    {
        long started = Stopwatch.GetTimestamp();
        lock (gate)
        {
            if (cached is not null && Stopwatch.GetElapsedTime(sampledAt) < TimeSpan.FromSeconds(2))
                return cached;
        }
        var snapshot = GetStatus();
        lock (gate)
        {
            if (cached is null || started > sampledAt)
            {
                cached = snapshot;
                sampledAt = started;
            }
            return cached;
        }
    }

    public static bool HasHidHideCli() => BTHaptics.BridgeProtocol.DriverTools.HidHideCli() is not null;

    public DriverStatus GetStatus() => GetStatus(false);

    internal DriverStatus GetStatus(bool isolatePhysical)
    {
        if (EngineResources.BridgeLabEnabled && mode is LaunchMode.Native or LaunchMode.Isolated or LaunchMode.IsolatedCycle)
        {
            int? count = UsbControllerProbe.ActiveCount();
            bool hasCli = HasHidHideCli();
            return PreviewStatus(count, isolatePhysical || mode is LaunchMode.Isolated or LaunchMode.IsolatedCycle, hasCli,
                DriverRegistered("usbip2_ude"), DriverRegistered("HidHide"));
        }
        string message = mode == LaunchMode.Loopback
            ? "软件回环无需驱动。"
            : "普通模式不使用虚拟手柄，无需安装驱动。";
        return new(false, null, false, null, null, false, false, false, message);
    }

    private static bool? DriverRegistered(string service)
    {
        try
        {
            using var key = Registry.LocalMachine.OpenSubKey($@"SYSTEM\CurrentControlSet\Services\{service}");
            return key != null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return null;
        }
    }

    internal static DriverStatus PreviewStatus(int? count, bool isolated, bool hasCli,
        bool? usbRegistered = null, bool? hidHideRegistered = null)
    {
        string usb = count == 1 ? "已检测到 1 个 USB/IP 控制器" : UsbControllerProbe.Describe(count);
        bool canIsolate = hidHideRegistered == true && hasCli;
        string label = isolated ? (!hasCli ? "隔离预览 · 未找到 HidHide CLI" : hidHideRegistered != true
            ? "隔离预览 · 未确认 HidHide 驱动安装" : "隔离预览 · 启动时核验 HidHide 规则")
            : "原生预览 · 实体手柄仍可见";
        return new(hidHideRegistered, null, count > 0 ? true : usbRegistered, null, null, count == 1, false, false,
            $"{label} · {usb}", count, usb, PreviewReady: count == 1 && (!isolated || canIsolate),
            HidHideCliAvailable: hasCli);
    }
}
