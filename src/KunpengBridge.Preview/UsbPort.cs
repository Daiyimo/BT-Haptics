// SPDX-License-Identifier: GPL-3.0-only
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

internal sealed partial class Isolation
{
    private static void VerifyTarget(string[] allowed, string[] current)
    {
        if (current.Length == 0 || current.Except(allowed, Eq).Any())
            throw new InvalidDataException("接收器或输入接口已改变，已停止隔离。");
    }

    private static void WaitForReturn(string[] allowed, Func<string[]> scan, int timeoutMs = 6000)
    {
        long until = Environment.TickCount64 + timeoutMs;
        while (Environment.TickCount64 < until)
        {
            Thread.Sleep(150);
            string[] current;
            try { current = scan(); }
            catch (InvalidDataException) { continue; } // composite tree still being populated
            VerifyTarget(allowed, current);
            return;
        }
        throw new TimeoutException("接收器重连超时，请检查 USB 连接。");
    }

    // Port identity is scoped to the exact hub and revalidated on every cycle.
    // No search by VID/PID, no hub reset and no privilege elevation.
    private sealed record UsbPort(string Receiver, string Hub, uint Number)
    {
        private static readonly Guid HubClass = new("F18A0E88-C30C-11D0-8815-00A0C906BED8");
        private const uint Address = 0x1d; // CM_DRP_ADDRESS
        private const uint CyclePort = 0x00220444; // IOCTL_USB_HUB_CYCLE_PORT

        [DllImport("cfgmgr32.dll", ExactSpelling = true)]
        private static extern uint CM_Get_DevNode_Registry_PropertyW(uint node, uint property,
            out uint type, out uint value, ref uint size, uint flags);
        [DllImport("cfgmgr32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
        private static extern uint CM_Get_Device_Interface_List_SizeW(out uint size, in Guid guid, string id, uint flags);
        [DllImport("cfgmgr32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
        private static extern uint CM_Get_Device_Interface_ListW(in Guid guid, string id, [Out] char[] buffer, uint size, uint flags);
        [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security,
            uint disposition, uint flags, nint template);
        [StructLayout(LayoutKind.Sequential)]
        private struct CycleParams { public uint ConnectionIndex, StatusReturned; }
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool DeviceIoControl(SafeFileHandle handle, uint code,
            in CycleParams input, uint inputSize, out CycleParams output, uint outputSize,
            out uint returned, nint overlapped);

        internal static UsbPort Resolve(string receiver)
        {
            uint size = sizeof(uint);
            if (CM_Locate_DevNodeW(out uint node, receiver, 0) != 0 || !Eq.Equals(Instance(node), receiver)
                || CM_Get_Parent(out uint parent, node, 0) != 0
                || CM_Get_DevNode_Registry_PropertyW(node, Address, out var type, out var number, ref size, 0) != 0
                || type != 4 || size != sizeof(uint) || number is 0 or > 255)
                throw new InvalidDataException("无法定位接收器 USB 端口。");
            var hub = Instance(parent);
            if (CM_Get_Device_Interface_List_SizeW(out var length, HubClass, hub, 0) != 0 || length is < 2 or > 32768)
                throw new InvalidDataException("无法定位接收器 USB 集线器。");
            char[] buffer = new char[length];
            if (CM_Get_Device_Interface_ListW(HubClass, hub, buffer, length, 0) != 0
                || new string(buffer).Split('\0', StringSplitOptions.RemoveEmptyEntries) is not [var path])
                throw new InvalidDataException("接收器 USB 集线器不唯一。");
            return new(receiver, path, number);
        }

        internal void Cycle()
        {
            using var handle = CreateFileW(Hub, 0x40000000, 3, 0, 3, 0, 0);
            if (handle.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error(), "无法打开 USB 集线器，请检查管理员权限。");
            if (Resolve(Receiver) != this) throw new InvalidDataException("接收器端口已改变。");
            var request = new CycleParams { ConnectionIndex = Number };
            if (!DeviceIoControl(handle, CyclePort, request, 8, out var result, 8, out _, 0))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "端口重连失败。");
            if (result.StatusReturned != 0) throw new IOException("USB 集线器未确认端口重连。");
        }
    }
}
