using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Security;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using Microsoft.Win32;

namespace KP70Studio;

public partial class MainWindow
{
	private sealed record UsbInstallation(Version? Version, string? Uninstaller);

	private sealed record HidHideInstallation(Guid Product, string? Location);

	private bool managingDriver;

	private bool driverOperationOverdue;

	private const string UsbKey = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{199505b0-b93d-4521-a8c7-897818e0205a}_is1";

	private static readonly Version BundledUsbVersion = new Version(0, 9, 8, 1);

	private static readonly Version UsbUnloadBugVersion = new Version(0, 9, 8, 0);

	private static UsbInstallation? InstalledUsb()
	{
		RegistryView[] array = new RegistryView[2]
		{
			RegistryView.Registry64,
			RegistryView.Registry32
		};
		foreach (RegistryView view in array)
		{
			using RegistryKey registryKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view);
			using RegistryKey? registryKey2 = registryKey.OpenSubKey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{199505b0-b93d-4521-a8c7-897818e0205a}_is1");
			if (registryKey2 == null)
			{
				continue;
			}
			Version.TryParse(registryKey2.GetValue("DisplayVersion") as string, out Version? result);
			string? text = (registryKey2.GetValue("UninstallString") as string)?.Trim();
			if (text != null && text.StartsWith('"'))
			{
				int num = text.IndexOf('"', 1);
				text = ((num > 1) ? text.Substring(1, num - 1) : null);
			}
			return new UsbInstallation(result, (text != null && Path.IsPathFullyQualified(text) && File.Exists(text)) ? text : null);
		}
		return null;
	}

	private static bool UsbReady()
	{
		using RegistryKey? registryKey = Registry.LocalMachine.OpenSubKey("SYSTEM\\CurrentControlSet\\Services\\usbip2_ude");
		return registryKey != null;
	}

	private static HidHideInstallation? InstalledHidHide()
	{
		RegistryView[] array = new RegistryView[2]
		{
			RegistryView.Registry64,
			RegistryView.Registry32
		};
		foreach (RegistryView view in array)
		{
			using RegistryKey registryKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view);
			using RegistryKey? registryKey2 = registryKey.OpenSubKey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall");
			if (registryKey2 == null)
			{
				continue;
			}
			string[] subKeyNames = registryKey2.GetSubKeyNames();
			foreach (string text in subKeyNames)
			{
				if (!Guid.TryParse(text, out var result))
				{
					continue;
				}
				using RegistryKey? registryKey3 = registryKey2.OpenSubKey(text);
				if (!(registryKey3?.GetValue("DisplayName") as string == "HidHide") || !(registryKey3.GetValue("Publisher") is string text2) || !text2.StartsWith("Nefarius Software Solutions", StringComparison.OrdinalIgnoreCase))
				{
					continue;
				}
				object? value = registryKey3.GetValue("WindowsInstaller");
				if (value is int && (int)value == 1)
				{
					string? text3 = registryKey3.GetValue("InstallLocation") as string;
					if (!Directory.Exists(text3))
					{
						text3 = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Nefarius Software Solutions", "HidHide");
					}
					return new HidHideInstallation(result, Directory.Exists(text3) ? text3 : null);
				}
			}
		}
		return null;
	}

	private void RefreshDriverButton()
	{
		HidHideInstallation? hidHideInstallation = InstalledHidHide();
		DriverButton.Content = ((hidHideInstallation is not null) ? "卸载 HidHide" : "安装 HidHide");
		DriverButton.IsEnabled = worker == null && !managingDriver;
		HidHideLocationButton.IsEnabled = hidHideInstallation?.Location != null && !managingDriver;
		UsbInstallation? usbInstallation = InstalledUsb();
		UsbDriverButton.Content = ((usbInstallation is null) ? "安装 USB/IP" : "卸载 USB/IP");
		UsbDriverButton.IsEnabled = DriverButton.IsEnabled;
		UsbLocationButton.IsEnabled = usbInstallation?.Uninstaller != null && !managingDriver;
		System.Windows.Controls.Button usbUpgradeButton = UsbUpgradeButton;
		Version? version = usbInstallation?.Version;
		usbUpgradeButton.Visibility = ((version is null || !(version < BundledUsbVersion)) ? Visibility.Collapsed : Visibility.Visible);
		UsbUpgradeButton.IsEnabled = DriverButton.IsEnabled;
		if (dsMode && !demoMode && worker == null && !managingDriver && StatusLine.Text.Length == 0)
		{
			StatusLine.Text = ((hidHideInstallation is null || !UsbReady()) ? "缺少驱动，请到设置安装。" : "");
		}
	}

	private void OpenDriverLocation(object sender, RoutedEventArgs args)
	{
		try
		{
			if (sender == UsbLocationButton)
			{
				string text = InstalledUsb()?.Uninstaller ?? throw new IOException("找不到 USB/IP 卸载器。");
				Process.Start(new ProcessStartInfo("explorer.exe")
				{
					UseShellExecute = true,
					Arguments = "/select,\"" + text + "\""
				})?.Dispose();
			}
			else
			{
				Process.Start(new ProcessStartInfo(InstalledHidHide()?.Location ?? throw new IOException("找不到 HidHide 安装目录。"))
				{
					UseShellExecute = true
				})?.Dispose();
			}
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception)
		{
			DriverStatus.Text = ex.Message;
		}
	}

	private void OpenLogLocation(object sender, RoutedEventArgs args)
	{
		try
		{
			Directory.CreateDirectory(LogDirectory);
			Process.Start(new ProcessStartInfo(LogDirectory)
			{
				UseShellExecute = true
			})?.Dispose();
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception)
		{
			System.Windows.MessageBox.Show(this, ex.Message, "无法打开日志位置");
		}
	}

	private async void ManageDriver(object sender, RoutedEventArgs args)
	{
		if (worker != null || switchingMode || stopping || managingDriver)
		{
			return;
		}
		bool flag = sender == UsbUpgradeButton;
		bool usb = sender == UsbDriverButton || flag;
		string name = (usb ? "USB/IP" : "HidHide");
		UsbInstallation? usbInstallation = (usb ? InstalledUsb() : null);
		Guid? value = (usb ? ((Guid?)null) : InstalledHidHide()?.Product);
		bool uninstall = !flag && (usbInstallation is not null || value.HasValue);
		string action = (flag ? "升级" : (uninstall ? "卸载" : "安装"));
		bool createdNew;
		using (new Mutex(initiallyOwned: false, "Local\\KunpengDS5.Control", out createdNew))
		{
			if (!createdNew)
			{
				DriverStatus.Text = "请先关闭正在运行的 DS5 兼容模式。";
				return;
			}
			string messageBoxText = ((usb && usbInstallation?.Version == UsbUnloadBugVersion) ? "USB/IP 0.9.8.0 使用过虚拟手柄后可能卡在驱动卸载。请先重启 Windows，再直接回到这里操作，期间别启动虚拟手柄。已重启并确认要继续吗？" : $"继续{action} {name}？请先退出其他使用此驱动的软件。");
			if ((uninstall || flag) && System.Windows.MessageBox.Show(this, messageBoxText, action + " " + name, MessageBoxButton.YesNo, MessageBoxImage.Exclamation, MessageBoxResult.No) != MessageBoxResult.Yes)
			{
				return;
			}
			managingDriver = true;
			RefreshDriverButton();
			RunButton.IsEnabled = false;
			DriverStatus.Text = "正在" + action + " " + name;
			if (!demoMode)
			{
				StatusLine.Text = "";
			}
			string? temporary = null;
			try
			{
				ProcessStartInfo setup = new ProcessStartInfo
				{
					UseShellExecute = true,
					Verb = "runas"
				};
				Directory.CreateDirectory(LogDirectory);
				string log = Path.Combine(LogDirectory, $"driver-{(usb ? "usbip" : "hidhide")}-{Guid.NewGuid():N}.log");
				if (uninstall && usb)
				{
					setup.FileName = usbInstallation?.Uninstaller ?? throw new IOException("找不到 USB/IP 登记的卸载器。");
					setup.Arguments = "/SILENT /NORESTART /LOG=\"" + log + "\"";
				}
				else if (uninstall)
				{
					setup.FileName = Path.Combine(Environment.SystemDirectory, "msiexec.exe");
					setup.Arguments = $"/x {value:B} /passive /norestart /L*v \"{log}\"";
				}
				else
				{
					temporary = Path.Combine(Path.GetTempPath(), $"Kunpeng-{(usb ? "USBip" : "HidHide")}-{Guid.NewGuid():N}.exe");
					using Stream payload = typeof(MainWindow).Assembly.GetManifestResourceStream(usb ? "UsbIpSetup.exe" : "HidHideSetup.exe") ?? throw new IOException("缺少驱动安装包。");
					await using (FileStream destination = File.Create(temporary))
					{
						await payload.CopyToAsync(destination);
					}
					setup.FileName = temporary;
					setup.Arguments = (usb ? ("/SP- /SILENT /NORESTART /RESTARTEXITCODE=3010 /LOG=\"" + log + "\"") : ("/passive /norestart /log \"" + log + "\""));
				}
				using Process process = Process.Start(setup) ?? throw new IOException("无法启动 Windows 安装程序。");
				Task completion = process.WaitForExitAsync();
				if (await Task.WhenAny(completion, Task.Delay(TimeSpan.FromSeconds(90.0))) != completion)
				{
					driverOperationOverdue = true;
					DriverStatus.Text = name + " " + action + "仍在进行，请勿重复操作。";
				}
				await completion;
				int exitCode = process.ExitCode;
				UsbInstallation? usbInstallation2 = (usb ? InstalledUsb() : null);
				bool flag2 = !usb
					? (InstalledHidHide() is not null) != uninstall
					: uninstall ? usbInstallation2 is null : usbInstallation2?.Version >= BundledUsbVersion;
				bool flag3 = ((exitCode == 0 || exitCode == 1641 || exitCode == 3010) ? true : false);
				if (!flag3 || !flag2)
				{
					DriverStatus.Text = $"{name} {action}未完成（{exitCode}）。";
				}
				else
				{
					bool flag4 = usb && uninstall && UsbReady();
					flag3 = ((exitCode == 1641 || exitCode == 3010) ? true : false);
					bool flag5 = flag3;
					DriverStatus.Text = ((flag4 || (uninstall && flag5)) ? (name + " 已卸载，部分清理待重启。") : (flag5 ? (name + " 已" + action + "，Windows 提示重启完成配置。") : ((usb && !uninstall && !UsbReady()) ? (name + " 已" + action + "，驱动尚未就绪。") : (name + " 已" + action + "。"))));
				}
			}
			catch (Win32Exception ex) when (ex.NativeErrorCode == 1223)
			{
				DriverStatus.Text = "已取消" + action;
			}
			catch (Exception ex2) when (((ex2 is IOException || ex2 is UnauthorizedAccessException || ex2 is Win32Exception) ? 1 : 0) != 0)
			{
				DriverStatus.Text = action + "失败 · " + ex2.Message;
			}
			finally
			{
				if (temporary != null)
				{
					try
					{
						File.Delete(temporary);
					}
					catch (IOException)
					{
					}
					catch (UnauthorizedAccessException)
					{
					}
				}
				managingDriver = false;
				driverOperationOverdue = false;
				RefreshDriverButton();
				RunButton.IsEnabled = !demoMode;
			}
		}
	}
}
