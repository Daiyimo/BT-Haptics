using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Linq;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;

namespace KP70Studio;

public partial class MainWindow
{
	private record DsProfile(int[] Gains, bool[] Enabled);

	private const int DsMotionOffset = 28;

	private readonly (System.Windows.Controls.CheckBox Toggle, Slider Gain)[] dsMotors = new(System.Windows.Controls.CheckBox, Slider)[4];

	private bool dsMode;

	private bool dsSession;

	private bool loadingDs;

	private Mutex? dsInstance;

	private string DsProfilePath => Path.Combine(ProfileDirectory, SelectedDevice.Pid + ".dualsense.json");

	private static string ExplainDualSenseError(string error)
	{
		if (error.Contains("HIDHIDE_RESTORE", StringComparison.Ordinal))
		{
			return "未能解除实体手柄的隐藏。请在 HidHide 中检查这只手柄的隐藏设置。\n" + error;
		}
		if (error.Contains("USB_RESTORE ", StringComparison.Ordinal))
		{
			return "已解除隐藏，但实体手柄重新连接失败。请重新插拔这只手柄或接收器。\n" + error;
		}
		if (error.Contains("USB_RECONNECT 1223"))
		{
			return "已取消连接。启动兼容需要允许 Windows 授权。";
		}
		switch (error)
		{
		case "USB_RECONNECT 3010":
			return "Windows 需要重启才能恢复手柄输入。重启后再启用兼容。";
		case "USB_RECONNECT 1167":
			return "USB 重连后未找到手柄。请检查数据线或接收器，再启用兼容。";
		case "USB_RECONNECT 1460":
			return "Windows 手柄重连超时，兼容已停止。重连细节已写入日志。";
		default:
			if (error.Contains("USB_RECONNECT "))
			{
				return "原手柄重新连接失败，兼容已停止。\n" + error;
			}
			if (error == "HIDHIDE_MISSING")
			{
				return "缺少原手柄隐藏驱动。点「安装 HidHide」。";
			}
			if (error.StartsWith("Could not reconnect the Kunpeng"))
			{
				return "鲲鹏输入接口重连失败。启动兼容时请允许 Windows 管理员授权。";
			}
			if (error.StartsWith("HidHide control unavailable"))
			{
				return "无法打开隐藏驱动。请退出占用驱动配置接口的程序后重试。\n" + error;
			}
			if (error.StartsWith("A USB/IP virtual DualSense"))
			{
				return "系统里已有 USB/IP 虚拟 DualSense。退出旧桥接后重试。如果仍显示此提示，请重启 Windows 清理残留设备。";
			}
			if (error == "The previous DualSense session is still stopping.")
			{
				return "上一轮兼容仍在退出，请稍后重试。";
			}
			if (error.StartsWith("The physical Xbox slot was not released") || error.StartsWith("Windows did not expose the virtual Xbox controller"))
			{
				return "未能分配虚拟 Xbox 槽位。退出其他虚拟手柄软件后重试。\n" + error;
			}
			if (error.StartsWith("No supported Kunpeng"))
			{
				return "未找到可用的鲲鹏 70 控制接口。确认接收器和手柄已连接，若北通智控正在占用设备，退出后再试。";
			}
			if (error.StartsWith("Could not pair"))
			{
				return "无法识别鲲鹏的输入接口，请确认手柄处在 XInput 模式。";
			}
			if (error.Contains("virtual USB bus") || error.Contains("usbip-win2"))
			{
				return "虚拟 USB 手柄创建失败。请确认已安装并启用 usbip-win2 UDE 驱动。\n" + error;
			}
			if (error.StartsWith("Kunpeng input disconnected"))
			{
				return "鲲鹏已断开，重新连接后可再次启动兼容。";
			}
			return error;
		}
	}

	private void InitializeDualSense()
	{
		AddDsMotor(DsShoulderLevels, 0, "左肩键");
		AddDsMotor(DsShoulderLevels, 1, "右肩键");
		AddDsMotor(DsGripLevels, 2, "左握把 · 大马达");
		AddDsMotor(DsGripLevels, 3, "右握把 · 小马达");
		System.Windows.Controls.ComboBox closePicker = ClosePicker;
		string text = closeAction;
		int selectedIndex = ((text == "tray") ? 1 : ((text == "exit") ? 2 : 0));
		closePicker.SelectedIndex = selectedIndex;
		RefreshDriverButton();
	}

	private void AddDsMotor(System.Windows.Controls.Panel panel, int index, string title)
	{
		DockPanel dockPanel = new DockPanel();
		System.Windows.Controls.CheckBox checkBox = new System.Windows.Controls.CheckBox
		{
			Style = (Style)FindResource("Switch"),
			IsChecked = true
		};
		AutomationProperties.SetName(checkBox, title + "开关");
		DockPanel.SetDock(checkBox, Dock.Right);
		dockPanel.Children.Add(checkBox);
		dockPanel.Children.Add(new TextBlock
		{
			Text = title,
			VerticalAlignment = VerticalAlignment.Center
		});
		TextBlock amount = new TextBlock
		{
			HorizontalAlignment = System.Windows.HorizontalAlignment.Right,
			Margin = new Thickness(0.0, 10.0, 0.0, 2.0),
			Text = "65%"
		};
		amount.SetResourceReference(TextBlock.ForegroundProperty, "Accent");
		Slider slider = new Slider
		{
			Minimum = 0.0,
			Maximum = ((index >= 2) ? 200 : 100),
			Value = 65.0,
			IsSnapToTickEnabled = true,
			TickFrequency = 1.0,
			Margin = new Thickness(0.0, 0.0, 0.0, 24.0)
		};
		AutomationProperties.SetName(slider, title + ((index >= 2) ? "增益" : "强度"));
		panel.Children.Add(dockPanel);
		panel.Children.Add(amount);
		panel.Children.Add(slider);
		dsMotors[index] = (Toggle: checkBox, Gain: slider);
		slider.ValueChanged += delegate
		{
			amount.Text = $"{slider.Value:0}%";
			DsSettingsChanged(slider, new RoutedEventArgs());
		};
		checkBox.Checked += DsSettingsChanged;
		checkBox.Unchecked += DsSettingsChanged;
	}

	private void LoadDsProfile()
	{
		loadingDs = true;
		DsProfile? dsProfile = (persistProfile && selected is not null ? ReadJson<DsProfile>(DsProfilePath) : null);
		for (int i = 0; i < 4; i++)
		{
			Slider item = dsMotors[i].Gain;
			int[]? array = dsProfile?.Gains;
			item.Value = ((array != null && array.Length == 4) ? Math.Clamp(array[i], 0, (int)dsMotors[i].Gain.Maximum) : 65);
			System.Windows.Controls.CheckBox item2 = dsMotors[i].Toggle;
			bool[]? array2 = dsProfile?.Enabled;
			item2.IsChecked = array2 == null || array2.Length != 4 || array2[i];
			dsMotors[i].Gain.IsEnabled = dsMotors[i].Toggle.IsChecked == true;
		}
		loadingDs = false;
		Border dsShoulderCard = DsShoulderCard;
		Device? device = TuningDevice;
		dsShoulderCard.Visibility = ((device is null || !device.Shoulders) ? Visibility.Collapsed : Visibility.Visible);
		Visibility visibility = ((device is null || !device.ForceTriggers) ? Visibility.Collapsed : Visibility.Visible);
		TextBlock dsTouchpadHint = DsTouchpadHint;
		Visibility visibility2 = (DualSenseMode.Visibility = visibility);
		dsTouchpadHint.Visibility = demoMode ? Visibility.Collapsed : visibility2;
		AudioMode.IsChecked = true;
		RefreshMode();
	}

	private void SaveDsProfile()
	{
		if (!persistProfile || selected is null || loadingDs)
		{
			return;
		}
		try
		{
			StoreJson(DsProfilePath, new DsProfile(dsMotors.Select(((System.Windows.Controls.CheckBox Toggle, Slider Gain) m) => (int)m.Gain.Value).ToArray(), dsMotors.Select(((System.Windows.Controls.CheckBox Toggle, Slider Gain) m) => m.Toggle.IsChecked == true).ToArray()));
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
		{
			StatusLine.Text = "兼容设置未能保存。";
		}
	}

	private void DsSettingsChanged(object sender, RoutedEventArgs args)
	{
		if (loadingDs || dsMotors.Any(motor => motor.Toggle is null))
		{
			return;
		}

		for (int index = 0; index < dsMotors.Length; index++)
		{
			var (toggle, gain) = dsMotors[index];
			gain.IsEnabled = toggle.IsChecked == true;
			if (dsSession && settings is { } view)
			{
				bool supported = index >= 2 || selected?.Shoulders == true;
				view.Write((index + 1) * sizeof(int), supported && gain.IsEnabled ? (int)gain.Value : 0);
			}
		}
	}

	private void ChangeMode(object sender, RoutedEventArgs args)
	{
		if (base.IsInitialized && TuningDevice is not null && worker == null)
		{
			if (!SaveProfile()) return;
			SaveDsProfile();
			RefreshMode();
		}
	}

	private void RefreshMode()
	{
		dsMode = DualSenseMode.IsChecked == true && (TuningDevice?.ForceTriggers ?? false);
		UpdateEngineLabel();
		AudioPanel.Visibility = (dsMode ? Visibility.Collapsed : Visibility.Visible);
		DualSensePanel.Visibility = ((!dsMode) ? Visibility.Collapsed : Visibility.Visible);
		TuneButton.Visibility = (dsMode ? Visibility.Collapsed : Visibility.Visible);
		ModePicker.IsEnabled = worker == null;
		if (worker == null)
		{
			RunButton.IsEnabled = !demoMode && !managingDriver;
			RunButton.Content = demoMode ? "设备输出已禁用" : dsMode ? "启动兼容" : "启动音频震动";
			StatusLine.Text = demoMode ? "修改只在此处预览，不会保存或应用到实际手柄。" : "";
			StatusPill.Text = demoMode ? "仅供演示" : "待启动";
		}
		DriverNotice.Visibility = ((!dsMode || demoMode || (InstalledHidHide() is not null && UsbReady())) ? Visibility.Collapsed : Visibility.Visible);
		RefreshDriverButton();
	}

	private async void StartDualSense()
	{
		Device? device = selected;
		if (device is null || worker != null)
		{
			return;
		}
		if (InstalledHidHide() is null || !UsbReady())
		{
			DriverNotice.Visibility = Visibility.Visible;
			return;
		}
		bool releasedCleanly = false;
		try
		{
			try
			{
				dsInstance = new Mutex(initiallyOwned: false, "Local\\KunpengDS5.Control", out var createdNew);
				if (!createdNew)
				{
					dsInstance.Dispose();
					dsInstance = null;
					StatusLine.Text = "请先退出独立的鲲鹏 DualSense 程序。";
					return;
				}
				string text = App.EnsureBridge();
				string text2 = "Local\\AudioRumble-DS-" + Guid.NewGuid().ToString("N");
				map = MemoryMappedFile.CreateNew(text2, 32L);
				settings = map.CreateViewAccessor();
				dsSession = true;
				settings.Write(20L, device.ForceTriggers ? 1 : 0);
				settings.Write(DsMotionOffset, device.ForceTriggers ? 1 : 0);
				DsSettingsChanged(this, new RoutedEventArgs());
				ProcessStartInfo processStartInfo = new ProcessStartInfo(text)
				{
					UseShellExecute = false,
					CreateNoWindow = true,
					RedirectStandardOutput = true,
					RedirectStandardError = true,
					StandardOutputEncoding = Encoding.UTF8,
					StandardErrorEncoding = Encoding.UTF8
				};
				processStartInfo.ArgumentList.Add(text2);
				processStartInfo.ArgumentList.Add(Environment.ProcessId.ToString());
				processStartInfo.ArgumentList.Add(device.Pid);
				processStartInfo.ArgumentList.Add(device.Path);
				processStartInfo.ArgumentList.Add("--share-buttons");
				processStartInfo.ArgumentList.Add("--motion-settings");
				if (Environment.GetCommandLineArgs().Contains("--no-controller-queries"))
				{
					processStartInfo.ArgumentList.Add("--no-controller-queries");
				}
				Process process = new Process
				{
					StartInfo = processStartInfo
				};
				try
				{
					Directory.CreateDirectory(LogDirectory);
					StreamWriter log = new StreamWriter(Path.Combine(LogDirectory, $"dualsense-{DateTime.Now:yyyyMMdd-HHmmss-fff}.log"))
					{
						AutoFlush = true
					};
					try
					{
						log.WriteLine("START " + text + " " + device.Pid);
						process.OutputDataReceived += delegate(object _, DataReceivedEventArgs entry)
						{
							string? line = entry.Data;
							if (line != null)
							{
								lock (log)
								{
									log.WriteLine($"{DateTime.Now:O} {line}");
								}
								if (!(line != "USB_RESTORING") || !(line != "ISOLATING") || line.StartsWith("READY ") || line.StartsWith("AUDIO_WARNING "))
								{
									base.Dispatcher.BeginInvoke((Action)delegate
									{
										if (worker == process)
										{
											if (line == "USB_RESTORING")
											{
												StatusPill.Text = "正在恢复";
												StatusLine.Text = "正在重新连接实体手柄…";
											}
											if (!stopping)
											{
												if (line == "ISOLATING")
												{
													StatusPill.Text = "连接中";
												}
												if (line.StartsWith("READY "))
												{
													running = true;
													StatusPill.Text = "已连接";
													StatusLine.Text = "";
												}
												if (line.StartsWith("AUDIO_WARNING "))
												{
													StatusLine.Text = "请检查 Windows 默认播放设备。";
												}
											}
										}
									});
								}
							}
						};
						process.Start();
						worker = process;
						Task<string> errors = process.StandardError.ReadToEndAsync();
						process.BeginOutputReadLine();
						StackPanel modePicker = ModePicker;
						bool isEnabled = (BackButton.IsEnabled = false);
						modePicker.IsEnabled = isEnabled;
						RunButton.Content = "停止兼容";
						StatusPill.Text = "连接中";
						StatusLine.Text = "";
						RefreshDriverButton();
						await process.WaitForExitAsync();
						string value = (await errors).Trim();
						lock (log)
						{
							log.WriteLine($"EXIT {process.ExitCode} {value}");
						}
						releasedCleanly = process.ExitCode == 0;
						StatusPill.Text = (releasedCleanly ? "已停止" : "未连接");
						StatusLine.Text = ((process.ExitCode == 0) ? "" : ExplainDualSenseError(value));
					}
					finally
					{
						if (log != null)
						{
							((IDisposable)log).Dispose();
						}
					}
				}
				finally
				{
					if (process != null)
					{
						((IDisposable)process).Dispose();
					}
				}
			}
			catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception or InvalidOperationException)
			{
				StatusPill.Text = "未连接";
				StatusLine.Text = ex.Message;
			}
		}
		finally
		{
			SaveDsProfile();
			if (!closing && worker != null)
			{
				await ScanDevices(afterReconnect: true);
			}
			ReleaseSession(releasedCleanly);
			if (closing)
			{
				Close();
			}
		}
	}
}
