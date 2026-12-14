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

    internal static IReadOnlyList<DeviceInfo> Scan(CancellationToken token)
    {
        HidD_GetHidGuid(out Guid hidClass);
        List<DeviceInfo> items = [];
        foreach (string path in Enumerate(hidClass, token))
        {
            token.ThrowIfCancellationRequested();
            string? pid = SupportedPid(path);
            if (pid is null) continue;
            using SafeFileHandle handle = CreateFileW(path, GenericReadWrite, 3, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero);
            if (handle.IsInvalid) continue; // Never present an unvalidated interface as writable.
            var ids = new HidAttributes { Size = (uint)Marshal.SizeOf<HidAttributes>() };
            if (HidD_GetAttributes(handle, ref ids) == 0 || ids.Vendor != 0x20BC ||
                !string.Equals(ids.Product.ToString("X4", CultureInfo.InvariantCulture), pid, StringComparison.Ordinal)) continue;
            if (HidD_GetPreparsedData(handle, out IntPtr preparsed) == 0) continue;
            try
            {
                ushort[] caps = new ushort[32];
                if (HidP_GetCaps(preparsed, caps) != HidpStatusSuccess || !ValidOutput(caps)) continue;
                // Derive no transport label from an unverified PID convention.
                string transport = "unknown";
                items.Add(new DeviceInfo(pid, transport, "ready", XInputInterop.HasUniqueDevice(pid), path, Shoulders: true));
            }
            finally { HidD_FreePreparsedData(preparsed); }
        }
        return items.DistinctBy(d => d.Id).ToArray();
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
        return DeviceCatalog.Find(pid).Code?.StartsWith("KP70C", StringComparison.Ordinal) == true ? pid : null;
    }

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
