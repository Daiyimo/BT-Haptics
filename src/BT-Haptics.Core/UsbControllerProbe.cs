// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Runtime.InteropServices;

namespace KP70Studio.Core;

internal static class UsbControllerProbe
{
    // usbip-win2's VHCI interface, also used by libusbip when opening the bus.
    private static readonly Guid InterfaceClass = new("b4030c06-dc5f-4fcc-87eb-e5515a0935c0");

    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_Device_Interface_List_SizeW(out uint length, ref Guid interfaceClass,
        string? deviceId, uint flags);

    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_Device_Interface_ListW(ref Guid interfaceClass, string? deviceId,
        [Out] char[] buffer, uint length, uint flags);

    internal static int? ActiveCount()
    {
        Guid guid = InterfaceClass;
        // PRESENT (0) includes active interfaces, excluding disabled/stale devnodes.
        for (int attempt = 0; attempt < 3; attempt++)
        {
            if (CM_Get_Device_Interface_List_SizeW(out uint length, ref guid, null, 0) != 0
                || length > 1_048_576) return null;
            if (length <= 1) return 0;
            char[] buffer = new char[length];
            uint result = CM_Get_Device_Interface_ListW(ref guid, null, buffer, length, 0);
            if (result == 0x1a) continue; // CR_BUFFER_SMALL: an interface arrived between calls.
            if (result != 0) return null;
            return new string(buffer).Split('\0', StringSplitOptions.RemoveEmptyEntries)
                .Distinct(StringComparer.OrdinalIgnoreCase).Count();
        }
        return null;
    }

    internal static string Describe(int? count) => count switch
    {
        1 => "驱动已就绪",
        > 1 => $"检测到 {count} 个 USB/IP 虚拟控制器，存在冲突。请在设备管理器中仅保留一个启用的 USBip 虚拟主控制器。",
        0 => "USB/IP 虚拟控制器未启用。若刚安装驱动，请先重启 Windows。",
        _ => "无法读取 USB/IP 虚拟控制器状态，请检查设备管理器。"
    };
}
