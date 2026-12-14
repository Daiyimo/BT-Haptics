// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;

namespace KP70Studio.Core;

public sealed class DeviceScanner
{
    public async Task<IReadOnlyList<DeviceInfo>> ScanAsync(CancellationToken cancellationToken = default)
    {
        IReadOnlyList<DeviceInfo> current = await ReadScanAsync(cancellationToken);
        int[] delays = [150, 300, 450];
        foreach (int delay in delays)
        {
            if (!NeedsConfirmation(current)) break;
            await Task.Delay(delay, cancellationToken);
            current = await ReadScanAsync(cancellationToken);
        }
        return current;
    }

    private static Task<IReadOnlyList<DeviceInfo>> ReadScanAsync(CancellationToken cancellationToken) =>
        Task.Run(() => NativeDeviceDiscovery.Scan(cancellationToken), cancellationToken);

    private static bool NeedsConfirmation(IReadOnlyList<DeviceInfo> devices)
    {
        if (devices.Count == 0) return false;
        return devices.Any(device => !device.Input || device.Access is "open" or "metadata" or "interface" or "length");
    }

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
