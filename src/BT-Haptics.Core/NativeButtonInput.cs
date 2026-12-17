// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace KP70Studio.Core;

public sealed record NativeButtonState(string DeviceId, bool Available, int Mask, string Message, int? Buttons = null,
    double[]? Axes = null, int[]? Triggers = null, int? ExtraButtons = null);

internal static class NativeButtonInput
{
    // Do not accumulate native buffers if a disconnected driver never completes cancellation.
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<(string Id, IntPtr Request), byte> Draining = new();
    private const byte ReportId = 2;
    private const byte QueryBattery = 0x15;
    private const byte QueryKeys = 0x25;
    private const byte QueryStatus = 0x21;
    private const int OutputReportSize = 64;
    private const int PhysicalReportLength = 12;

    // Beitong 0x02/0x15 status report, also used by Octans (engine/family_request.c).
    // Only query the verified control collection, never a generic XInput slot.
    internal static BatteryReading? ReadBattery(DeviceInfo device, CancellationToken token)
    {
        if (!device.NativeButtons || device.Access != "ready" || device.SessionAttached) return null;
        try
        {
            using var handle = Open(device, out int inputLength);
            var report = Exchange(handle, device.Id, inputLength, QueryBattery, 180, token);
            return DecodeBattery(report);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { return null; }
    }

    internal static BatteryReading? DecodeBattery(ReadOnlySpan<byte> report)
    {
        if (!HasHeader(report, QueryBattery, 5) || report[2] > 100 || report[4] is not (0x50 or 0x51))
            return null;
        return new(report[2], report[4] == 0x51);
    }

    internal static Task<NativeButtonState> ReadAsync(DeviceInfo device, CancellationToken token) =>
        Task.Run(() => Read(device, token), token);

    private static NativeButtonState Read(DeviceInfo device, CancellationToken token)
    {
        if (!device.NativeButtons) return new(device.Id, false, 0, "当前型号尚未验证独立多功能键协议。");
        using SafeFileHandle handle = Open(device, out int inputLength);
        byte[]? report = Exchange(handle, device.Id, inputLength, QueryKeys, 120, token);
        if (report is null)
        {
            // The official USB/receiver client polls status with app channel 1 before
            // continuing to query keys. Retry after that status exchange when no key report arrives.
            Exchange(handle, device.Id, inputLength, QueryStatus, 120, token);
            report = Exchange(handle, device.Id, inputLength, QueryKeys, 240, token);
        }
        return DecodeState(device.Id, report);
    }

    private static byte[]? Exchange(SafeFileHandle handle, string id, int inputLength, byte command, int milliseconds, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (!Draining.IsEmpty && Draining.Keys.Any(key => key.Id == id)) throw new IOException("正在等待手柄取消上次按键查询，请稍后重试。");
        using CancellationTokenSource timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
        timeout.CancelAfter(milliseconds);
        using PendingIo input = new(handle, id, inputLength);
        using PendingIo output = new(handle, id, OutputReportSize);
        byte[] query = new byte[OutputReportSize];
        query[0] = ReportId;
        query[1] = command;
        if (command == QueryStatus) query[3] = 0x10;
        try
        {
            input.Begin(read: true);
            output.Begin(read: false, query);
            output.Complete(timeout.Token);
            while (!timeout.IsCancellationRequested)
            {
                byte[] report = input.Complete(timeout.Token);
                if (HasHeader(report, command, command == QueryKeys ? PhysicalReportLength : 5)) return report;
                input.Begin(read: true);
            }
        }
        catch (OperationCanceledException) when (!token.IsCancellationRequested) { }
        token.ThrowIfCancellationRequested();
        return null;
    }

    private static SafeFileHandle Open(DeviceInfo device, out int inputLength)
    {
        SafeFileHandle handle = CreateFile(device.Path, 0xc0000000, 3, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
        try
        {
            if (handle.IsInvalid) throw new IOException("无法打开原生按键接口，请检查手柄连接。");
            var attributes = new HidAttributes { Size = (uint)Marshal.SizeOf<HidAttributes>() };
            if (!HidD_GetAttributes(handle, ref attributes) || attributes.VendorId != 0x20bc
                || attributes.ProductId.ToString("X4") != device.Pid)
                throw new IOException("原生按键接口与所选手柄不匹配，请重新检测设备。");
            if (!HidD_GetPreparsedData(handle, out IntPtr prep)) throw new IOException("无法读取原生输入描述。");
            IntPtr caps = Marshal.AllocHGlobal(64);
            try
            {
                if (HidP_GetCaps(prep, caps) != 0x00110000 || Marshal.ReadInt16(caps, 0) != 3
                    || Marshal.ReadInt16(caps, 2) != 0xff || Marshal.ReadInt16(caps, 6) != OutputReportSize)
                    throw new IOException("当前接口未提供已验证的北通原生按键报告。");
                inputLength = (ushort)Marshal.ReadInt16(caps, 4);
                if (inputLength < PhysicalReportLength) throw new IOException("原生按键报告的长度不足。");
            }
            finally { Marshal.FreeHGlobal(caps); HidD_FreePreparsedData(prep); }
            HidD_SetNumInputBuffers(handle, 128);
            return handle;
        }
        catch { handle.Dispose(); throw; }
    }

    private static bool HasHeader(ReadOnlySpan<byte> report, byte command, int minimumLength) =>
        report.Length >= minimumLength && report[0] == ReportId && report[1] == command;

    internal static NativeButtonState DecodeState(string deviceId, ReadOnlySpan<byte> report)
    {
        if (!TryDecode(report, out int mask, out int buttons))
            return new(deviceId, false, 0, "未收到映射前的物理按键报告。");

        // KP70C mirrors both X axes around 128, with a one-step correction
        // in the outer quarters. Y already increases downwards on the diagram.
        static double Axis(int value) => (value - 128) / (value < 128 ? 128d : 127d);
        static double Horizontal(int raw)
        {
            int value = 256 - raw;
            if (value is <= 64 or >= 192) value--;
            return Axis(value);
        }
        // FN, PROFILE, AI, AXIS, LTOUCH, RTOUCH. Keep these raw flags
        // separate from the standard gamepad button and M-key masks.
        int extra = ((report[9] & 0x0c) >> 2) | ((report[10] & 0xc0) >> 4) | ((report[11] & 0x0c) << 2);
        return new(deviceId, true, mask, "映射前物理输入已连接。", buttons,
            [Horizontal(report[2]), Axis(report[3]), Horizontal(report[4]), Axis(report[5])],
            [report[6], report[7]], extra);
    }

    internal static bool TryDecode(ReadOnlySpan<byte> report, out int mask, out int buttons)
    {
        mask = 0;
        buttons = 0;
        if (!HasHeader(report, QueryKeys, PhysicalReportLength)) return false;
        // The first block contains six axes and four physical button bytes. The
        // mapped game output starts at byte 12. Translate to the diagram's indices.
        mask = report[10] & 0x3f;
        buttons = (report[8] & 0x0f) << 12; // D-pad: Up, Down, Left, Right
        buttons |= (report[8] & 0x10) << 5; // Start
        buttons |= (report[8] & 0x20) << 3; // Back
        buttons |= (report[8] & 0xc0) << 4; // LS, RS
        buttons |= (report[9] & 0x03) << 4; // LB, RB
        buttons |= report[9] >> 4;         // A, B, X, Y
        if (report[6] >= 10) buttons |= 1 << 6;
        if (report[7] >= 10) buttons |= 1 << 7;
        return true;
    }

    private sealed class PendingIo(SafeFileHandle handle, string id, int size) : IDisposable
    {
        private readonly EventWaitHandle signal = new(false, EventResetMode.ManualReset);
        private readonly IntPtr buffer = Marshal.AllocHGlobal(size);
        private readonly IntPtr overlapped = Marshal.AllocHGlobal(Marshal.SizeOf<Overlapped>());
        private bool pending;

        internal void Begin(bool read, byte[]? data = null)
        {
            signal.Reset();
            Marshal.StructureToPtr(new Overlapped { Event = signal.SafeWaitHandle.DangerousGetHandle() }, overlapped, false);
            if (data is not null) Marshal.Copy(data, 0, buffer, data.Length);
            bool ok = read ? ReadFile(handle, buffer, (uint)size, IntPtr.Zero, overlapped)
                : WriteFile(handle, buffer, (uint)size, IntPtr.Zero, overlapped);
            int error = Marshal.GetLastWin32Error();
            if (!ok && error != 997) throw new IOException("原生输入查询失败。", new Win32Exception(error));
            pending = true;
            if (ok) signal.Set();
        }

        internal byte[] Complete(CancellationToken token)
        {
            if (WaitHandle.WaitAny([signal, token.WaitHandle]) == 1) throw new OperationCanceledException(token);
            if (!GetOverlappedResult(handle, overlapped, out uint length, false))
                throw new IOException("原生输入读取失败。", new Win32Exception(Marshal.GetLastWin32Error()));
            pending = false;
            byte[] data = new byte[Math.Min(length, (uint)size)];
            Marshal.Copy(buffer, data, 0, data.Length);
            return data;
        }

        public void Dispose()
        {
            // Completion must be drained before freeing an OVERLAPPED or buffer.
            if (pending)
            {
                CancelIoEx(handle, overlapped);
                if (!signal.WaitOne(50))
                {
                    // Retain the buffers until Windows signals completion, without blocking sessionStart.
                    Draining.TryAdd((id, overlapped), 0);
                    ThreadPool.RegisterWaitForSingleObject(signal, (_, _) =>
                    {
                        Draining.TryRemove((id, overlapped), out _);
                        Release();
                    }, null, Timeout.Infinite, executeOnlyOnce: true);
                    return;
                }
            }
            Release();
        }

        private void Release()
        {
            Marshal.FreeHGlobal(buffer); Marshal.FreeHGlobal(overlapped); signal.Dispose();
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Overlapped { public IntPtr Internal, InternalHigh; public uint Offset, OffsetHigh; public IntPtr Event; }
    [StructLayout(LayoutKind.Sequential)]
    private struct HidAttributes { public uint Size; public ushort VendorId, ProductId, VersionNumber; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFile(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool ReadFile(SafeFileHandle handle, IntPtr buffer, uint length, IntPtr read, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool WriteFile(SafeFileHandle handle, IntPtr buffer, uint length, IntPtr written, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetOverlappedResult(SafeFileHandle handle, IntPtr overlapped, out uint length, bool wait);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool CancelIoEx(SafeFileHandle handle, IntPtr overlapped);
    [DllImport("hid.dll")] [return: MarshalAs(UnmanagedType.U1)] private static extern bool HidD_GetAttributes(SafeFileHandle handle, ref HidAttributes attributes);
    [DllImport("hid.dll")] [return: MarshalAs(UnmanagedType.U1)] private static extern bool HidD_GetPreparsedData(SafeFileHandle handle, out IntPtr data);
    [DllImport("hid.dll")] [return: MarshalAs(UnmanagedType.U1)] private static extern bool HidD_FreePreparsedData(IntPtr data);
    [DllImport("hid.dll")] private static extern int HidP_GetCaps(IntPtr data, IntPtr caps);
    [DllImport("hid.dll")] [return: MarshalAs(UnmanagedType.U1)] private static extern bool HidD_SetNumInputBuffers(SafeFileHandle handle, uint count);
}
