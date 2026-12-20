// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;

namespace KP70Studio.Core;

public sealed record DeviceScan(IReadOnlyList<DeviceInfo> Devices, string? Issue);

public sealed class DeviceScanner
{
    public async Task<IReadOnlyList<DeviceInfo>> ScanAsync(CancellationToken cancellationToken = default) =>
        (await InspectAsync(cancellationToken)).Devices;

    internal static async Task<DeviceScan> InspectAsync(CancellationToken cancellationToken, bool forDisplay = false)
    {
        DeviceScan current = await ReadScanAsync(cancellationToken);
        // The device list can use HID immediately while Windows is still binding XInput.
        // Starting an output session retains the full retry window.
        if (forDisplay && current.Devices.Count > 0) return current;
        int[] delays = [150, 300, 450];
        foreach (int delay in delays)
        {
            if (current.Issue is null && current.Devices.All(device => device.Input)) break;
            await Task.Delay(delay, cancellationToken);
            current = await ReadScanAsync(cancellationToken);
        }
        return current;
    }

    private static Task<DeviceScan> ReadScanAsync(CancellationToken cancellationToken) =>
        Task.Run(() => NativeDeviceDiscovery.Scan(cancellationToken), cancellationToken);

    public static bool VendorAppRunning()
    {
        foreach (string name in new[] { "aipan70", "newAIPan", "betopgame" })
        {
            Process[] instances = Process.GetProcessesByName(name);
            foreach (Process process in instances) process.Dispose();
            if (instances.Length > 0) return true;
        }
        return false;
    }
}
