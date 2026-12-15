// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.ComponentModel;
using System.Diagnostics;
using System.Security;
using Microsoft.Win32;

namespace KP70Studio.Core;

public sealed class DriverManager(EngineResources resources, LaunchMode mode = LaunchMode.Standard)
{
    private const string UsbKey = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{199505b0-b93d-4521-a8c7-897818e0205a}_is1";
    private static readonly Version BundledUsbVersion = new(0, 9, 8, 1);
    private readonly object operationGate = new();
    private DriverStatus? pollingStatus;
    private long sampledAt;
    private volatile bool managing;
    private volatile bool shuttingDown;

    public bool TryBeginShutdown()
    {
        lock (operationGate)
        {
            if (managing) return false;
            shuttingDown = true;
            pollingStatus = null;
            return true;
        }
    }

    // Only the 100 ms dashboard poll may reuse a probe. Explicit checks and DS
    // startup always re-read the registry and active USB/IP controllers.
    internal DriverStatus GetPollingStatus()
    {
        lock (operationGate)
        {
            if (pollingStatus is null || Stopwatch.GetElapsedTime(sampledAt) >= TimeSpan.FromSeconds(2))
                return GetStatus();
            return pollingStatus;
        }
    }

    public DriverStatus GetStatus()
    {
        lock (operationGate)
        {
            pollingStatus = ProbeStatus();
            sampledAt = Stopwatch.GetTimestamp();
            return pollingStatus;
        }
    }

    private DriverStatus ProbeStatus()
    {
        if (EngineResources.BridgeLabEnabled && mode is LaunchMode.Native or LaunchMode.Isolated)
        {
            int? count = UsbControllerProbe.ActiveCount();
            string dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
                "Nefarius Software Solutions", "HidHide");
            bool hasCli = mode == LaunchMode.Isolated && (File.Exists(Path.Combine(dir, "HidHideCLI.exe"))
                || File.Exists(Path.Combine(dir, "x64", "HidHideCLI.exe")));
            return PreviewStatus(count, mode == LaunchMode.Isolated, hasCli);
        }
        if (EngineResources.PublicBuild)
            return new DriverStatus(false, null, false, null, null, false, false, false,
                "公开版未提供 DualSense 桥接，不需要安装驱动。", null, "未随公开版提供");
        HidHideInstallation? hidHide = InstalledHidHide();
        UsbInstallation? usb = InstalledUsb();
        int? controllerCount = UsbControllerProbe.ActiveCount();
        bool usbReady = controllerCount == 1;
        string usbMessage = UsbControllerProbe.Describe(controllerCount);
        string message = managing
            ? "驱动操作仍在进行，请勿重复操作。"
            : hidHide is null ? "DualSense 兼容需要先安装 HidHide。"
            : usbReady ? "DualSense 驱动已就绪。" : usbMessage;
        return new DriverStatus(
            hidHide is not null,
            hidHide?.Location,
            usb is not null,
            usb?.Version?.ToString(),
            usb?.Uninstaller,
            usbReady,
            !managing && !shuttingDown,
            CanUpgradeUsb(usb?.Version),
            message,
            controllerCount,
            usbMessage);
    }

    internal static DriverStatus PreviewStatus(int? count, bool isolated, bool hasCli)
    {
        string usb = count == 1 ? "已检测到 1 个 USB/IP 控制器" : UsbControllerProbe.Describe(count);
        string label = isolated ? (hasCli ? "隔离预览 · 已找到 HidHide CLI，启动时核验规则" : "隔离预览 · 未找到 HidHide CLI")
            : "原生预览 · 实体手柄仍可见";
        return new(false, null, count > 0, null, null, count == 1, false, false,
            $"{label} · {usb}", count, usb, PreviewReady: count == 1 && (!isolated || hasCli));
    }

    public async Task<string> ManageAsync(string driver, string action, bool confirm)
    {
        if (EngineResources.PublicBuild) throw new InvalidOperationException("公开版不安装或管理 DualSense 驱动。");
        if (!confirm) throw new InvalidOperationException("驱动操作需要明确确认。");
        if (driver is not ("usb" or "hidhide")) throw new ArgumentException("未知驱动。", nameof(driver));
        if (action is not ("install" or "uninstall" or "upgrade")) throw new ArgumentException("未知操作。", nameof(action));
        bool usb = driver == "usb";
        string name = usb ? "USB/IP" : "HidHide";
        bool uninstall = action == "uninstall";
        string operation = action switch
        {
            "uninstall" => "卸载",
            "upgrade" => "升级",
            _ => "安装"
        };
        using (new Mutex(false, "Local\\KunpengDS5.Control", out bool createdNew))
        {
            lock (operationGate)
            {
                if (shuttingDown) throw new InvalidOperationException("应用正在退出，无法开始驱动操作。");
                if (managing) throw new InvalidOperationException("另一个驱动操作仍在进行。");
                if (!createdNew) throw new InvalidOperationException("请先关闭正在运行的 DS5 兼容模式。");
                managing = true;
                pollingStatus = null;
            }
            string? temporary = null;
            try
            {
                UsbInstallation? usbInstallation = usb ? InstalledUsb() : null;
                Guid? hidHideProduct = usb ? null : InstalledHidHide()?.Product;
                bool alreadyInstalled = usb ? usbInstallation is not null : hidHideProduct.HasValue;
                if (action == "install" && alreadyInstalled) return $"{name} 已安装，无需重复安装。";
                if (uninstall && !alreadyInstalled) return $"{name} 未安装。";
                if (action == "upgrade" && (!usb || !CanUpgradeUsb(usbInstallation?.Version)))
                    throw new InvalidOperationException("当前没有可升级的 USB/IP 版本，请刷新驱动状态。");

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
                // 必须等提权安装程序退出后再释放协调互斥体，避免超时后重复启动安装程序。
                await process.WaitForExitAsync();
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
                lock (operationGate)
                {
                    managing = false;
                    pollingStatus = null;
                }
            }
        }
    }

    private static bool CanUpgradeUsb(Version? version) => version is not null && version < BundledUsbVersion;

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
