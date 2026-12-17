// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace KP70Studio.Core;

public sealed record BatteryReading(int Percent, bool Charging);
public sealed record DeviceInputRate(string DeviceId, double? Hertz, string State, string Message,
    BatteryReading? Battery = null);

// Counts completed HID input reports, independently of browser frames, XInput polling
// and haptic output. Each reader owns a shared, asynchronous handle and input queue.
internal sealed class InputReportMonitor : IAsyncDisposable
{
    private readonly object gate = new();
    private readonly CancellationTokenSource stop = new();
    private readonly Dictionary<string, Reader> readers = new();
    private readonly Dictionary<string, (long SampledAt, BatteryReading? Value)> batteries = new();
    private readonly Task loop;
    private IReadOnlyList<DeviceInfo> devices = [];
    private DeviceInputRate[] status = [];
    private int disposed;

    internal InputReportMonitor() => loop = Task.Run(RunAsync);

    internal void Observe(IReadOnlyList<DeviceInfo> value) { lock (gate) devices = value; }
    internal IReadOnlyList<DeviceInputRate> Snapshot() { lock (gate) return status; }

    private async Task RunAsync()
    {
        try
        {
            while (!stop.IsCancellationRequested)
            {
                IReadOnlyList<DeviceInfo> current;
                lock (gate) current = devices;
                IReadOnlyList<InputInterface> inputs = current.Count == 0 ? [] : Enumerate();
                foreach (string id in batteries.Keys.Where(id => current.All(d => d.Id != id)).ToArray())
                    batteries.Remove(id);
                bool? vendorRunning = null;
                foreach (string id in readers.Keys.Where(id => current.All(d => d.Id != id)).ToArray())
                {
                    await readers[id].DisposeAsync();
                    readers.Remove(id);
                }
                List<DeviceInputRate> next = [];
                foreach (DeviceInfo device in current)
                {
                    string id = device.Id;
                    if (device.SessionAttached || device.Access != "ready")
                        batteries.Remove(id);
                    else if (!batteries.TryGetValue(id, out var cached)
                        || Stopwatch.GetElapsedTime(cached.SampledAt) >= TimeSpan.FromSeconds(15))
                    {
                        // A shared control handle has its own queue. Keep the query off the
                        // status HTTP path and out of the gamepad report count.
                        stop.Token.ThrowIfCancellationRequested();
                        vendorRunning ??= DeviceScanner.VendorAppRunning();
                        var value = vendorRunning.Value ? null : NativeButtonInput.ReadBattery(device, stop.Token);
                        batteries[id] = (Stopwatch.GetTimestamp(), value);
                    }
                    var battery = batteries.GetValueOrDefault(id).Value;
                    InputInterface? input = Match(device, current, inputs);
                    // Some XInput drivers omit the gamepad from the Raw Input list.
                    // Use only a verified gamepad collection from this same scan.
                    if (input is null && device.ReportPath is { } path && !inputs.Any(i => i.Pid == device.Pid))
                        input = new(path, device.Pid, null);
                    readers.TryGetValue(device.Id, out Reader? reader);
                    if (reader is not null && reader.Finished)
                    {
                        next.Add(reader.Sample() with { Battery = battery });
                        await reader.DisposeAsync();
                        readers.Remove(device.Id);
                        continue;
                    }
                    if (reader is not null && !string.Equals(reader.Path, input?.Path, StringComparison.OrdinalIgnoreCase))
                    {
                        await reader.DisposeAsync();
                        readers.Remove(device.Id);
                        reader = null;
                    }
                    if (reader is null && input is not null)
                        readers[device.Id] = reader = new Reader(device.Id, input.Path, stop.Token);
                    var rate = reader?.Sample() ?? new DeviceInputRate(device.Id, null, "unavailable",
                        "未找到可读取的原生手柄输入接口；设备隐藏或当前驱动可能未公开 HID 输入。");
                    next.Add(rate with { Battery = battery });
                }
                lock (gate) status = next.ToArray();
                await Task.Delay(1000, stop.Token);
            }
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        finally
        {
            foreach (Reader reader in readers.Values) await reader.DisposeAsync();
        }
    }

    internal sealed record InputInterface(string Path, string Pid, Guid? Container);

    internal static InputInterface? Match(DeviceInfo device, IReadOnlyList<DeviceInfo> devices,
        IReadOnlyList<InputInterface> inputs) => Match(device, devices, inputs, ContainerId(device.Path));

    internal static InputInterface? Match(DeviceInfo device, IReadOnlyList<DeviceInfo> devices,
        IReadOnlyList<InputInterface> inputs, Guid? container)
    {
        InputInterface[] candidates = inputs.Where(input => input.Pid.Equals(device.Pid, StringComparison.OrdinalIgnoreCase)).ToArray();
        if (container.HasValue)
        {
            InputInterface[] exact = candidates.Where(input => input.Container == container).ToArray();
            if (exact.Length > 0) return exact.Length == 1 ? exact[0] : null;
            // A known different container belongs to a different physical controller.
            candidates = candidates.Where(input => !input.Container.HasValue).ToArray();
        }
        return candidates.Length == 1 && devices.Count(d => d.Pid.Equals(device.Pid, StringComparison.OrdinalIgnoreCase)) == 1
            ? candidates[0] : null;
    }

    private static IReadOnlyList<InputInterface> Enumerate()
    {
        List<InputInterface> result = [];
        uint count = 0, size = (uint)(IntPtr.Size == 8 ? 16 : 8);
        if (GetRawInputDeviceList(IntPtr.Zero, ref count, size) == uint.MaxValue || count > 16384) return result;
        IntPtr list = Marshal.AllocHGlobal(checked((int)(count * size)));
        try
        {
            uint got = GetRawInputDeviceList(list, ref count, size);
            if (got == uint.MaxValue || got > count) return result;
            for (int i = 0; i < got; i++)
            {
                IntPtr entry = IntPtr.Add(list, (int)(i * size));
                if (Marshal.ReadInt32(entry, IntPtr.Size) != 2) continue;
                IntPtr handle = Marshal.ReadIntPtr(entry);
                IntPtr info = Marshal.AllocHGlobal(32);
                try
                {
                    uint length = 32;
                    Marshal.WriteInt32(info, 32);
                    if (GetRawInputDeviceInfo(handle, 0x2000000b, info, ref length) == uint.MaxValue) continue;
                    // Generic Desktop joystick/gamepad only; exclude vendor control,
                    // keyboard and mouse collections on composite receivers.
                    if (Marshal.ReadInt32(info, 8) != 0x20bc || Marshal.ReadInt16(info, 20) != 1
                        || Marshal.ReadInt16(info, 22) is not (4 or 5)) continue;
                    string pid = Marshal.ReadInt32(info, 12).ToString("X4");
                    length = 0;
                    if (GetRawInputDeviceInfo(handle, 0x20000007, IntPtr.Zero, ref length) == uint.MaxValue
                        || length is 0 or > 32768) continue;
                    IntPtr name = Marshal.AllocHGlobal(checked((int)((length + 1) * 2)));
                    try
                    {
                        if (GetRawInputDeviceInfo(handle, 0x20000007, name, ref length) == uint.MaxValue) continue;
                        string? path = Marshal.PtrToStringUni(name);
                        if (path is not null) result.Add(new(path, pid, ContainerId(path)));
                    }
                    finally { Marshal.FreeHGlobal(name); }
                }
                finally { Marshal.FreeHGlobal(info); }
            }
        }
        finally { Marshal.FreeHGlobal(list); }
        return result;
    }

    internal static Guid? ContainerId(string path)
    {
        string[] parts = path.Split('#');
        if (parts.Length < 3 || !parts[0].StartsWith(@"\\?\", StringComparison.Ordinal)) return null;
        string instance = parts[0][4..] + "\\" + parts[1] + "\\" + parts[2];
        if (CM_Locate_DevNodeW(out uint node, instance, 0) != 0) return null;
        DevicePropertyKey key = new() { Format = new("8c7ed206-3f8a-4827-b3ab-ae9e1faefc6c"), Id = 2 };
        byte[] value = new byte[16];
        uint length = 16;
        return CM_Get_DevNode_PropertyW(node, ref key, out uint type, value, ref length, 0) == 0
            && type == 0x0d && length == 16 && new Guid(value) != Guid.Empty ? new Guid(value) : null;
    }

    internal static double? CalculateRate(long reports, double seconds) =>
        reports >= 0 && seconds >= .5 && double.IsFinite(seconds) ? reports / seconds : null;

    private sealed class Reader : IAsyncDisposable
    {
        private readonly string id;
        private readonly CancellationTokenSource cancel;
        private readonly Task task;
        private readonly Stopwatch clock = Stopwatch.StartNew();
        private long total, previous;
        private double sampledAt;
        private string? error;
        internal string Path { get; }
        internal bool Finished => task.IsCompleted;

        internal Reader(string id, string path, CancellationToken parent)
        {
            this.id = id; Path = path;
            cancel = CancellationTokenSource.CreateLinkedTokenSource(parent);
            task = Task.Run(ReadAsync);
        }

        internal DeviceInputRate Sample()
        {
            if (Volatile.Read(ref error) is string message) return new(id, null, "unavailable", message);
            double now = clock.Elapsed.TotalSeconds;
            long count = Interlocked.Read(ref total);
            double? hz = CalculateRate(count - previous, now - sampledAt);
            if (hz.HasValue) { previous = count; sampledAt = now; }
            return new(id, hz, hz.HasValue ? "measuring" : "starting",
                "Windows HID 实收输入报告／秒（约 1 秒窗口）。转动摇杆观察；静止时驱动可能减少上报。此值不等于无线链路标称速率。");
        }

        private async Task ReadAsync()
        {
            try
            {
                using SafeFileHandle handle = CreateFile(Path, 0x80000000, 3, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
                if (handle.IsInvalid) throw new IOException("无法读取手柄输入接口，可能被隐藏或占用。");
                if (!HidD_GetPreparsedData(handle, out IntPtr prep)) throw new IOException("无法读取 HID 输入描述。");
                int length;
                IntPtr caps = Marshal.AllocHGlobal(64);
                try
                {
                    if (HidP_GetCaps(prep, caps) != 0x00110000) throw new IOException("HID 输入描述无效。");
                    length = (ushort)Marshal.ReadInt16(caps, 4);
                }
                finally { Marshal.FreeHGlobal(caps); HidD_FreePreparsedData(prep); }
                if (length == 0) throw new IOException("该接口未公开输入报告。");
                // Per-handle queue: tolerate scheduling pauses without changing device settings.
                HidD_SetNumInputBuffers(handle, 512);
                using FileStream stream = new(handle, FileAccess.Read, 1, isAsync: true);
                byte[] report = new byte[length];
                while (await stream.ReadAsync(report, cancel.Token) > 0) Interlocked.Increment(ref total);
                Volatile.Write(ref error, "输入接口已断开，正在重新检测。");
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            { Volatile.Write(ref error, "输入接口不可用，正在重新检测；设备可能断开、被隐藏或占用。"); }
        }

        public async ValueTask DisposeAsync() { cancel.Cancel(); await task; cancel.Dispose(); }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        stop.Cancel(); await loop; stop.Dispose();
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct DevicePropertyKey { public Guid Format; public uint Id; }
    [DllImport("user32.dll", SetLastError = true)]
    private static extern uint GetRawInputDeviceList(IntPtr list, ref uint count, uint size);
    [DllImport("user32.dll", EntryPoint = "GetRawInputDeviceInfoW", SetLastError = true)]
    private static extern uint GetRawInputDeviceInfo(IntPtr device, uint command, IntPtr data, ref uint size);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFile(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
    [DllImport("hid.dll")] private static extern bool HidD_GetPreparsedData(SafeFileHandle handle, out IntPtr data);
    [DllImport("hid.dll")] private static extern bool HidD_FreePreparsedData(IntPtr data);
    [DllImport("hid.dll")] private static extern int HidP_GetCaps(IntPtr data, IntPtr caps);
    [DllImport("hid.dll")] private static extern bool HidD_SetNumInputBuffers(SafeFileHandle handle, uint count);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Locate_DevNodeW(out uint node, string instance, uint flags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_DevNode_PropertyW(uint node, ref DevicePropertyKey key, out uint type, [Out] byte[] value, ref uint length, uint flags);
}
