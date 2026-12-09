using System.ComponentModel;
using System.Diagnostics;
using System.Security;
using Microsoft.Win32;

namespace KP70Studio.Core;

public sealed class DriverManager(EngineResources resources)
{
    private const string UsbKey = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{199505b0-b93d-4521-a8c7-897818e0205a}_is1";
    private static readonly Version BundledUsbVersion = new(0, 9, 8, 1);
    private static readonly Version UsbUnloadBugVersion = new(0, 9, 8, 0);
    private bool managing;
    private bool overdue;

    public bool IsManaging => managing;
    public bool IsOverdue => overdue;

    public DriverStatus GetStatus()
    {
        HidHideInstallation? hidHide = InstalledHidHide();
        UsbInstallation? usb = InstalledUsb();
        bool usbReady = UsbReady();
        string message = hidHide is not null && usbReady
            ? "DualSense 驱动已就绪。"
            : "DualSense 兼容需要 HidHide 和 USB/IP。";
        return new DriverStatus(
            hidHide is not null,
            hidHide?.Location,
            usb is not null,
            usb?.Version?.ToString(),
            usb?.Uninstaller,
            usbReady,
            !managing,
            message);
    }

    public async Task<string> ManageAsync(string driver, string action, bool confirm)
    {
        if (!confirm) throw new InvalidOperationException("驱动操作需要明确确认。");
        if (driver is not ("usb" or "hidhide")) throw new ArgumentException("未知驱动。", nameof(driver));
        if (action is not ("install" or "uninstall" or "upgrade")) throw new ArgumentException("未知操作。", nameof(action));
        if (managing) throw new InvalidOperationException("另一个驱动操作仍在进行。");
        bool usb = driver == "usb";
        string name = usb ? "USB/IP" : "HidHide";
        UsbInstallation? usbInstallation = usb ? InstalledUsb() : null;
        Guid? hidHideProduct = usb ? null : InstalledHidHide()?.Product;
        bool uninstall = action == "uninstall" || (action == "install" && (usbInstallation is not null || hidHideProduct.HasValue));
        string operation = action == "upgrade" ? "升级" : uninstall ? "卸载" : "安装";
        using (new Mutex(false, "Local\\KunpengDS5.Control", out bool createdNew))
        {
            if (!createdNew) throw new InvalidOperationException("请先关闭正在运行的 DS5 兼容模式。");
            managing = true;
            string? temporary = null;
            try
            {
                ProcessStartInfo start = new() { UseShellExecute = true, Verb = "runas" };
                Directory.CreateDirectory(AppPaths.LogDirectory);
                string log = Path.Combine(AppPaths.LogDirectory,
                    $"driver-{(usb ? "usbip" : "hidhide")}-{Guid.NewGuid():N}.log");
                if (uninstall && usb)
                {
                    start.FileName = usbInstallation?.Uninstaller ?? throw new IOException("找不到 USB/IP 卸载器。");
                    start.Arguments = $"/SILENT /NORESTART /LOG=\"{log}\"";
                }
                else if (uninstall)
                {
                    start.FileName = Path.Combine(Environment.SystemDirectory, "msiexec.exe");
                    start.Arguments = $"/x {hidHideProduct:B} /passive /norestart /L*v \"{log}\"";
                }
                else
                {
                    temporary = Path.Combine(Path.GetTempPath(), $"Kunpeng-{(usb ? "USBip" : "HidHide")}-{Guid.NewGuid():N}.exe");
                    File.Copy(resources.EnsureInstaller(usb), temporary, overwrite: true);
                    start.FileName = temporary;
                    start.Arguments = usb
                        ? $"/SP- /SILENT /NORESTART /RESTARTEXITCODE=3010 /LOG=\"{log}\""
                        : $"/passive /norestart /log \"{log}\"";
                }
                using Process process = Process.Start(start) ?? throw new IOException("无法启动 Windows 安装程序。");
                Task completion = process.WaitForExitAsync();
                if (await Task.WhenAny(completion, Task.Delay(TimeSpan.FromSeconds(90))) != completion)
                {
                    overdue = true;
                    throw new TimeoutException($"{name} {operation}仍在进行，请勿重复操作。");
                }
                await completion;
                int exitCode = process.ExitCode;
                bool succeeded = exitCode is 0 or 1641 or 3010;
                bool installed = usb
                    ? uninstall ? InstalledUsb() is null : InstalledUsb()?.Version >= BundledUsbVersion
                    : (InstalledHidHide() is not null) != uninstall;
                if (!succeeded || !installed) return $"{name} {operation}未完成（{exitCode}）。";
                return exitCode is 1641 or 3010
                    ? $"{name} 已{operation}，Windows 提示重启完成配置。"
                    : $"{name} 已{operation}。";
            }
            catch (Win32Exception ex) when (ex.NativeErrorCode == 1223)
            {
                return $"已取消{operation}。";
            }
            finally
            {
                if (temporary is not null)
                {
                    try { File.Delete(temporary); } catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
                }
                managing = false;
                overdue = false;
            }
        }
    }

    private static bool UsbReady()
    {
        using RegistryKey? key = Registry.LocalMachine.OpenSubKey("SYSTEM\\CurrentControlSet\\Services\\usbip2_ude");
        return key is not null;
    }

    private static UsbInstallation? InstalledUsb()
    {
        foreach (RegistryView view in new[] { RegistryView.Registry64, RegistryView.Registry32 })
        {
            using RegistryKey hive = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view);
            using RegistryKey? key = hive.OpenSubKey(UsbKey);
            if (key is null) continue;
            Version.TryParse(key.GetValue("DisplayVersion") as string, out Version? version);
            string? uninstaller = (key.GetValue("UninstallString") as string)?.Trim();
            if (uninstaller?.StartsWith('"') == true)
            {
                int end = uninstaller.IndexOf('"', 1);
                uninstaller = end > 1 ? uninstaller[1..end] : null;
            }
            return new UsbInstallation(version,
                uninstaller is not null && Path.IsPathFullyQualified(uninstaller) && File.Exists(uninstaller)
                    ? uninstaller : null);
        }
        return null;
    }

    private static HidHideInstallation? InstalledHidHide()
    {
        foreach (RegistryView view in new[] { RegistryView.Registry64, RegistryView.Registry32 })
        {
            using RegistryKey hive = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view);
            using RegistryKey? uninstall = hive.OpenSubKey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall");
            if (uninstall is null) continue;
            foreach (string subKey in uninstall.GetSubKeyNames())
            {
                if (!Guid.TryParse(subKey, out Guid product)) continue;
                using RegistryKey? key = uninstall.OpenSubKey(subKey);
                if (key?.GetValue("DisplayName") as string != "HidHide"
                    || key.GetValue("Publisher") is not string publisher
                    || !publisher.StartsWith("Nefarius Software Solutions", StringComparison.OrdinalIgnoreCase))
                {
                    continue;
                }
                if (key.GetValue("WindowsInstaller") is not 1) continue;
                string? location = key.GetValue("InstallLocation") as string;
                if (!Directory.Exists(location))
                    location = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
                        "Nefarius Software Solutions", "HidHide");
                return new HidHideInstallation(product, Directory.Exists(location) ? location : null);
            }
        }
        return null;
    }

    private sealed record UsbInstallation(Version? Version, string? Uninstaller);
    private sealed record HidHideInstallation(Guid Product, string? Location);
}
