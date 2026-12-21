// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using Microsoft.Win32.SafeHandles;
using System.Globalization;
using System.Runtime.InteropServices;

namespace KP70Studio.Core;

internal static class NativeDeviceDiscovery
{
    private const uint BufferSmall = 0x1a;
    private const uint GenericReadWrite = 0xc0000000;
    private const uint OpenExisting = 3;
    private const int HidpStatusSuccess = 0x110000;

    internal static DeviceScan Scan(CancellationToken token)
    {
        HidD_GetHidGuid(out Guid hidClass);
        List<DeviceInfo> items = [];
        List<InputReportMonitor.InputInterface> inputs = [];
        HashSet<string> sleeping = [], controls = [];
        bool seen = false, blocked = false, metadata = false, wrongLength = false;
        foreach (string path in Enumerate(hidClass, token))
        {
            token.ThrowIfCancellationRequested();
            if (path.StartsWith(@"\\?\hid#vid_20dd&pid_", StringComparison.OrdinalIgnoreCase))
            {
                if (SupportedPid(path.Replace("vid_20dd", "vid_20bc", StringComparison.OrdinalIgnoreCase)) is { } standby)
                    sleeping.Add(standby);
                continue;
            }
            string? pid = SupportedPid(path);
            if (pid is null) continue;
            seen = true;
            using var writable = CreateFileW(path, GenericReadWrite, 3, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero);
            // A composite receiver also exposes unrelated, often read-protected
            // collections. Check their usage before diagnosing a busy output.
            using var probe = writable.IsInvalid
                ? CreateFileW(path, 0, 3, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero) : null;
            var handle = probe ?? writable;
            if (handle.IsInvalid) { metadata = true; continue; }
            var ids = new HidAttributes { Size = (uint)Marshal.SizeOf<HidAttributes>() };
            if (HidD_GetAttributes(handle, ref ids) == 0 || ids.Vendor != 0x20BC ||
                !string.Equals(ids.Product.ToString("X4", CultureInfo.InvariantCulture), pid, StringComparison.Ordinal)
                || HidD_GetPreparsedData(handle, out IntPtr preparsed) == 0) { metadata = true; continue; }
            try
            {
                ushort[] caps = new ushort[32];
                if (HidP_GetCaps(preparsed, caps) != HidpStatusSuccess) { metadata = true; continue; }
                if (caps[1] == 1 && caps[0] is 4 or 5 && caps[2] > 0)
                    inputs.Add(new(path, pid, InputReportMonitor.ContainerId(path)));
                if (caps[0] != 3 || caps[1] != 0xFF) continue;
                controls.Add(pid);
                if (!ValidOutput(caps)) { wrongLength = true; continue; }
                if (writable.IsInvalid) { blocked = true; continue; }
                // Only label transport variants with known receiver or cable IDs.
                string transport = DeviceInfo.SupportsReceiverRestart(pid) ? "receiver" : pid == "5173" ? "usb" : "unknown";
                items.Add(new DeviceInfo(pid, transport, "ready", XInputInterop.HasUniqueDevice(pid), path,
                    Shoulders: DeviceCatalog.Find(pid).SixChannel) { ProductCode = ReadProductCode(handle, pid) });
            }
            finally { HidD_FreePreparsedData(preparsed); }
        }
        // Some older firmware exposes only the standard gamepad. Never send
        // native commands to it, or bypass an occupied control collection.
        foreach (var input in inputs)
        {
            if (!controls.Contains(input.Pid) && !DeviceCatalog.Find(input.Pid).SixChannel &&
                inputs.Count(i => i.Pid == input.Pid) == 1 && XInputInterop.HasUniqueDevice(input.Pid))
                items.Add(new DeviceInfo(input.Pid, "unknown", "grip", true, input.Path, false));
        }
        string? issue = items.Count > 0 ? null
            : !seen ? StandbyHint(sleeping)
            : blocked ? "已发现北通鲲鹏，但控制接口被占用或拒绝访问。请退出北通智控后刷新。"
            : wrongLength ? "已发现北通鲲鹏，但输出报告长度不匹配。请切换 XInput 模式后重新连接。"
            : metadata ? "已发现北通鲲鹏，无法读取接口信息。请检查占用并重新连接。"
            : "已发现北通鲲鹏，但未找到匹配的控制接口。请检查连接和手柄模式。";
        var devices = items.DistinctBy(d => d.Id).ToArray();
        return new(devices.Select(d => d with
        {
            Input = d.Input && devices.Count(other => other.Pid == d.Pid) == 1,
            ReportPath = InputReportMonitor.Match(d, devices, inputs)?.Path
        }).ToArray(), issue);
    }

    internal static string? StandbyHint(IReadOnlyCollection<string> pids)
    {
        if (pids.Count == 0) return null;
        const string wake = "请按 Home 键唤醒手柄，再刷新设备列表。";
        if (pids.Count != 1 || !DeviceInfo.SupportsReceiverRestart(pids.First())) return wake;
        return "已检测到 USB 接收器。" + wake + "若仍无法连接，可在托盘菜单中尝试重启 USB 接收器（需管理员授权）。";
    }

    internal static string? SupportedPid(string path)
    {
        const string prefix = @"\\?\hid#vid_20bc&pid_";
        if (!path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase) || path.Length <= prefix.Length + 4)
            return null;
        if (path[prefix.Length + 4] is not ('&' or '#')) return null;
        if (!ushort.TryParse(path.AsSpan(prefix.Length, 4), NumberStyles.AllowHexSpecifier,
            CultureInfo.InvariantCulture, out ushort product)) return null;
        string pid = product.ToString("X4", CultureInfo.InvariantCulture);
        return DeviceCatalog.Find(pid).Kunpeng ? pid : null;
    }

    private static string? ReadProductCode(SafeFileHandle handle, string pid)
    {
        if (pid is not ("5125" or "5127" or "5145" or "5146")) return null;
        byte[] buffer = new byte[256];
        if (HidD_GetProductString(handle, buffer, buffer.Length) == 0) return null;
        return MatchProductCode(pid, System.Text.Encoding.Unicode.GetString(buffer).Split('\0')[0]);
    }

    internal static string? MatchProductCode(string pid, string product)
    {
        string[] codes = pid switch
        {
            "5125" or "5127" => ["KP20A", "KP40A"],
            "5145" or "5146" => ["KP40A", "KP40B"],
            _ => []
        };
        return codes.FirstOrDefault(code => product.Contains(code, StringComparison.OrdinalIgnoreCase));
    }

    [DllImport("hid.dll")]
    private static extern byte HidD_GetProductString(SafeFileHandle handle, [Out] byte[] data, int length);

    // Read only on explicit request. Never substitute a Windows path or PID for a serial.
    internal static string? ReadSerial(DeviceInfo device)
    {
        var serial = ReadHidSerial(device.Path, device.Pid);
        // A composite receiver can expose the USB string on the input collection only.
        // Never enumerate by PID here, there may be two identical receivers.
        if (serial is not null || device.ReportPath is not { } input || input == device.Path) return serial;
        return ReadHidSerial(input, device.Pid);
    }

    private static string? ReadHidSerial(string path, string pid)
    {
        using var handle = CreateFileW(path, 0, 3, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero);
        var ids = new HidAttributes { Size = (uint)Marshal.SizeOf<HidAttributes>() };
        if (handle.IsInvalid || HidD_GetAttributes(handle, ref ids) == 0 || ids.Vendor != 0x20BC ||
            ids.Product.ToString("X4", CultureInfo.InvariantCulture) != pid) return null;
        byte[] buffer = new byte[512];
        if (HidD_GetSerialNumberString(handle, buffer, buffer.Length) == 0) return null;
        string serial = System.Text.Encoding.Unicode.GetString(buffer).Split('\0')[0].Trim();
        return serial.Length == 0 || serial.All(c => c == '0') || serial.Any(char.IsControl) ? null : serial;
    }

    [DllImport("hid.dll")]
    private static extern byte HidD_GetSerialNumberString(SafeFileHandle handle, [Out] byte[] data, int length);

    internal static bool ValidOutput(ushort[] caps) => caps.Length >= 4 &&
        caps[0] == 3 && caps[1] == 0xFF && caps[3] == 64;

    private static string[] Enumerate(Guid guid, CancellationToken token)
    {
        for (int attempt = 0; attempt < 3; attempt++)
        {
            token.ThrowIfCancellationRequested();
            uint result = CM_Get_Device_Interface_List_SizeW(out uint chars, ref guid, null, 0);
            if (result != 0 || chars > 1_048_576)
                throw new IOException($"无法读取 Windows HID 列表 ({result:X})。");
            if (chars <= 1) return [];
            char[] buffer = new char[chars];
            result = CM_Get_Device_Interface_ListW(ref guid, null, buffer, chars, 0);
            if (result == BufferSmall) continue;
            if (result != 0) throw new IOException($"无法枚举 Windows HID 接口 ({result:X})。");
            return new string(buffer).Split('\0', StringSplitOptions.RemoveEmptyEntries);
        }
        throw new IOException("HID 列表正在变化，请刷新重试。");
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct HidAttributes
    {
        public uint Size;
        public ushort Vendor, Product, Version;
    }

    [DllImport("hid.dll")] private static extern void HidD_GetHidGuid(out Guid guid);
    [DllImport("hid.dll")] private static extern byte HidD_GetAttributes(SafeFileHandle handle, ref HidAttributes attributes);
    [DllImport("hid.dll")] private static extern byte HidD_GetPreparsedData(SafeFileHandle handle, out IntPtr preparsed);
    [DllImport("hid.dll")] private static extern byte HidD_FreePreparsedData(IntPtr preparsed);
    [DllImport("hid.dll")] private static extern int HidP_GetCaps(IntPtr preparsed, [Out] ushort[] caps);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_Device_Interface_List_SizeW(out uint chars, ref Guid guid, string? device, uint flags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_Device_Interface_ListW(ref Guid guid, string? device, [Out] char[] buffer, uint chars, uint flags);
}
