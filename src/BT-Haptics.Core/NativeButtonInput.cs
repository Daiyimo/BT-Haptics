using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace KP70Studio.Core;

public sealed record NativeButtonState(string DeviceId, bool Available, int Mask, string Message);

internal static class NativeButtonInput
{
    internal static Task<NativeButtonState> ReadAsync(DeviceInfo device, CancellationToken token) =>
        Task.Run(() => Read(device, token), CancellationToken.None);

    private static NativeButtonState Read(DeviceInfo device, CancellationToken token)
    {
        if (!device.NativeRhythm) return new(device.Id, false, 0, "当前型号尚未验证独立多功能键协议。");
        using SafeFileHandle handle = Open(device);
        using CancellationTokenSource timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
        timeout.CancelAfter(600);
        using PendingIo input = new(handle);
        input.Begin(read: true);
        using PendingIo output = new(handle);
        byte[] query = new byte[64]; query[0] = 2; query[1] = 0x25;
        output.Begin(read: false, query);
        output.Complete(timeout.Token);
        for (int attempt = 0; attempt < 24; attempt++)
        {
            byte[] report = input.Complete(timeout.Token);
            if (TryDecode(report, out int mask)) return new(device.Id, true, mask, "M1–M6 物理输入");
            input.Begin(read: true);
        }
        return new(device.Id, false, 0, "未收到物理按键报告。");
    }

    private static SafeFileHandle Open(DeviceInfo device)
    {
        SafeFileHandle handle = CreateFile(device.Path, 0xc0000000, 3, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
        if (handle.IsInvalid) throw new IOException("原生按键接口不可用，请退出北通智控并停止触觉会话。");
        if (!HidD_GetPreparsedData(handle, out IntPtr prep)) { handle.Dispose(); throw new IOException("无法读取原生输入描述。"); }
        IntPtr caps = Marshal.AllocHGlobal(64);
        bool valid;
        try
        {
            valid = HidP_GetCaps(prep, caps) == 0x00110000 && (ushort)Marshal.ReadInt16(caps, 2) == 0xff
                && Marshal.ReadInt16(caps, 0) == 3 && Marshal.ReadInt16(caps, 4) == 64 && Marshal.ReadInt16(caps, 6) == 64;
        }
        finally { Marshal.FreeHGlobal(caps); HidD_FreePreparsedData(prep); }
        if (!valid) { handle.Dispose(); throw new IOException("当前接口未提供已验证的北通原生按键报告。"); }
        HidD_SetNumInputBuffers(handle, 128);
        return handle;
    }

    internal static bool TryDecode(ReadOnlySpan<byte> report, out int mask)
    {
        mask = 0;
        // Official kp70c.js: six axes bytes followed by little-endian button
        // bits. M1–M6 are bits 16–21 of the raw (pre-mapping) buttons.
        if (report.Length < 12 || report[0] != 2 || report[1] != 0x25) return false;
        mask = report[10] & 0x3f;
        return true;
    }

    private sealed class PendingIo : IDisposable
    {
        private readonly SafeFileHandle handle;
        private readonly EventWaitHandle signal = new(false, EventResetMode.ManualReset);
        private readonly IntPtr buffer = Marshal.AllocHGlobal(64);
        private readonly IntPtr overlapped = Marshal.AllocHGlobal(Marshal.SizeOf<Overlapped>());
        private bool pending;

        internal PendingIo(SafeFileHandle handle) { this.handle = handle; }

        internal void Begin(bool read, byte[]? data = null)
        {
            signal.Reset();
            Marshal.StructureToPtr(new Overlapped { Event = signal.SafeWaitHandle.DangerousGetHandle() }, overlapped, false);
            if (data is not null) Marshal.Copy(data, 0, buffer, data.Length);
            bool ok = read ? ReadFile(handle, buffer, 64, out _, overlapped) : WriteFile(handle, buffer, 64, out _, overlapped);
            int error = Marshal.GetLastWin32Error();
            if (!ok && error != 997) throw new IOException("原生输入查询失败。", new Win32Exception(error));
            pending = true;
        }

        internal byte[] Complete(CancellationToken token)
        {
            if (WaitHandle.WaitAny([signal, token.WaitHandle]) == 1) throw new OperationCanceledException(token);
            if (!GetOverlappedResult(handle, overlapped, out uint length, false))
                throw new IOException("原生输入读取失败。", new Win32Exception(Marshal.GetLastWin32Error()));
            pending = false;
            byte[] data = new byte[Math.Min(length, 64)];
            Marshal.Copy(buffer, data, 0, data.Length);
            return data;
        }

        public void Dispose()
        {
            // Completion must be drained before freeing an OVERLAPPED or buffer.
            if (pending) { CancelIoEx(handle, overlapped); GetOverlappedResult(handle, overlapped, out _, true); }
            Marshal.FreeHGlobal(buffer); Marshal.FreeHGlobal(overlapped); signal.Dispose();
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Overlapped { public IntPtr Internal, InternalHigh; public uint Offset, OffsetHigh; public IntPtr Event; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFile(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool ReadFile(SafeFileHandle handle, IntPtr buffer, uint length, out uint read, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool WriteFile(SafeFileHandle handle, IntPtr buffer, uint length, out uint written, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetOverlappedResult(SafeFileHandle handle, IntPtr overlapped, out uint length, bool wait);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool CancelIoEx(SafeFileHandle handle, IntPtr overlapped);
    [DllImport("hid.dll")] private static extern bool HidD_GetPreparsedData(SafeFileHandle handle, out IntPtr data);
    [DllImport("hid.dll")] private static extern bool HidD_FreePreparsedData(IntPtr data);
    [DllImport("hid.dll")] private static extern int HidP_GetCaps(IntPtr data, IntPtr caps);
    [DllImport("hid.dll")] private static extern bool HidD_SetNumInputBuffers(SafeFileHandle handle, uint count);
}
