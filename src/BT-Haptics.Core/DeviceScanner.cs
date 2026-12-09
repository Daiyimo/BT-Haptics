using System.Diagnostics;
using System.Globalization;

namespace KP70Studio.Core;

public sealed class DeviceScanner(string enginePath)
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

    public static IReadOnlyList<DeviceInfo> Parse(string output)
    {
        List<DeviceInfo> devices = [];
        foreach (string raw in output.Split('\n'))
        {
            string[] fields = raw.TrimEnd('\r').Split('\t');
            if (fields.Length is not (7 or 8) || fields[0] != "DEVICE") continue;
            if (!ushort.TryParse(fields[1], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out ushort pid)) continue;
            var device = new DeviceInfo(
                pid.ToString("X4", CultureInfo.InvariantCulture),
                fields[2],
                fields[3],
                fields[4] == "1",
                fields[5],
                fields[6] == "1");
            int index = devices.FindIndex(existing => Same(existing, device));
            if (index < 0)
            {
                devices.Add(device);
                continue;
            }
            DeviceInfo previous = devices[index];
            devices[index] = (device.Access == "ready" ? device : previous) with
            {
                Input = previous.Input || device.Input
            };
        }
        return devices;
    }

    private async Task<IReadOnlyList<DeviceInfo>> ReadScanAsync(CancellationToken cancellationToken)
    {
        ProcessStartInfo start = new(enginePath)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true
        };
        start.ArgumentList.Add("--devices");
        using Process process = Process.Start(start) ?? throw new IOException("设备扫描未能启动。");
        Task<string> output = process.StandardOutput.ReadToEndAsync(cancellationToken);
        Task<string> errors = process.StandardError.ReadToEndAsync(cancellationToken);
        using CancellationTokenSource timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(5));
        try
        {
            await process.WaitForExitAsync(timeout.Token);
        }
        catch (OperationCanceledException) when (timeout.IsCancellationRequested && !cancellationToken.IsCancellationRequested)
        {
            if (!process.HasExited) process.Kill();
            throw new IOException("设备扫描超时，请重试。");
        }
        if (process.ExitCode != 0) throw new IOException("设备扫描失败。" + await errors);
        return Parse(await output);
    }

    private static bool NeedsConfirmation(IReadOnlyList<DeviceInfo> devices)
    {
        if (devices.Count == 0) return false;
        return devices.Any(device => !device.Input || device.Access is "open" or "metadata" or "interface" or "length");
    }

    private static bool Same(DeviceInfo left, DeviceInfo right) =>
        left.Pid == right.Pid && string.Equals(left.Path, right.Path, StringComparison.OrdinalIgnoreCase);

    public static bool VendorAppRunning()
    {
        foreach (string name in new[] { "aipan70", "newAIPan", "betopgame" })
        {
            foreach (Process process in Process.GetProcessesByName(name))
            {
                process.Dispose();
                return true;
            }
        }
        return false;
    }
}
