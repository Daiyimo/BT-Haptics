// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;

namespace KP70Studio.Web;

// This action is available from the local tray only. No device ID is supplied
// by HTTP or a saved profile. Standby receivers can lack all HID interfaces.
internal static class ReceiverRecovery
{
    private const uint PresentUsbEnumerator = 0x100 | 1;

    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_Device_ID_List_SizeW(out uint size, string filter, uint flags);

    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Get_Device_ID_ListW(string filter, [Out] char[] buffer, uint size, uint flags);

    internal static string Select(IEnumerable<string> devices)
    {
        // Match only known receiver PIDs and a single USB parent, never MI,
        // HID, a hub, a cable PID, or an arbitrary device with a similar name.
        var candidates = devices.Where(id =>
        {
            var match = Regex.Match(id,
                @"\AUSB\\VID_(20BC|20DD)&PID_([0-9A-F]{4})\\[A-Z0-9&_.-]{1,180}\z",
                RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
            return match.Success && DeviceInfo.SupportsReceiverRestart(match.Groups[2].Value.ToUpperInvariant());
        }).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
        return candidates.Length switch
        {
            1 => candidates[0],
            0 => throw new InvalidOperationException("未找到支持重启的 USB 接收器。请先按手柄的 Home 键，若仍无法连接，请检查接收器或重新插拔。"),
            _ => throw new InvalidOperationException("检测到多个接收器，无法确定目标。请只保留需要重启的接收器。")
        };
    }

    internal static string Detect()
    {
        for (int attempt = 0; attempt < 3; attempt++)
        {
            if (CM_Get_Device_ID_List_SizeW(out uint size, "USB", PresentUsbEnumerator) != 0 || size > 1_048_576) break;
            char[] ids = new char[size];
            uint result = CM_Get_Device_ID_ListW("USB", ids, size, PresentUsbEnumerator);
            if (result == 0x1a) continue;
            if (result != 0) break;
            return Select(new string(ids).Split('\0', StringSplitOptions.RemoveEmptyEntries));
        }
        throw new IOException("读取 USB 设备列表失败，请重试。");
    }

    internal static ProcessStartInfo Command(string confirmed, string current)
    {
        if (!string.Equals(Select([confirmed]), current, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("接收器已改变，请重新确认。");
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "pnputil.exe"))
        {
            UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden,
            WorkingDirectory = Environment.SystemDirectory
        };
        start.ArgumentList.Add("/restart-device");
        start.ArgumentList.Add(current);
        return start;
    }

    internal static async Task RestartAsync(string confirmed)
    {
        using var process = Process.Start(Command(confirmed, Detect()))
            ?? throw new IOException("无法启动 Windows 设备管理工具。");
        await process.WaitForExitAsync();
        if (process.ExitCode != 0)
            throw new IOException($"Windows 未确认接收器重启（代码 {process.ExitCode}）。请关闭占用手柄的应用后重试。");
    }
}
