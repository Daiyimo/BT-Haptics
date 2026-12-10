using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;

namespace KP70Studio;

public partial class MainWindow
{
	private sealed record Device(string Pid, string Transport, string Access, bool Input, string Path, bool Shoulders)
	{
		private (string? Code, string Name, string? Art) Model { get; } = Pid switch
		{
			"5126" or "5128" => ("KP20A", "北通鲲鹏20 智控游戏手柄", "kp20"),
			"5158" or "5159" => ("KP20D", "北通鲲鹏20 绝尘白", "kp20jcb"),
			"516F" or "5170" => ("KP20DL", "北通鲲鹏20 战双帕弥什联名款", "kp20zhs"),
			"5190" or "5191" => ("KP20EB", "北通鲲鹏20 精英版 · 丁未", "kp20eb"),
			"5125" or "5127" => ("KP40A", "北通鲲鹏40 智控游戏手柄", "kp40"),
			"5146" or "5145" => (null, "北通鲲鹏40", "kp40"),
			"5155" or "5154" => ("KP40D", "北通鲲鹏40 明末联动款", "kp40mm"),
			"515B" or "515C" => ("KP40D", "北通鲲鹏40 御铠白", "kp40ymh"),
			"515D" or "515E" => ("KP40F", "北通鲲鹏40 风驰白", "kp40fcb"),
			"5169" or "516A" => ("KP40F", "北通鲲鹏40 电掣黑", "kp40dch"),
			"5164" or "5163" => ("KP40MCK", "北通鲲鹏40 鸣潮联名款", "kp40bxy"),
			"5166" or "5165" => ("KP40MCF", "北通鲲鹏40 鸣潮联名款", "kp40hfl"),
			"5195" or "5194" => ("KP40E", "北通鲲鹏40 精英版", "kp40e"),
			"5134" or "5133" => ("KP50B", "北通鲲鹏50 云翼白", "kp50B"),
			"5149" or "514A" => ("KP50C", "北通鲲鹏50 星穹紫", "kp50C"),
			"5150" or "5151" => ("KP50D", "北通鲲鹏50 解限机联名款", "kp50jxjb"),
			"5153" or "5152" => ("KP50E", "北通鲲鹏50 解限机联名款", "kp50jxjf"),
			"512F" or "5130" => ("KP70A", "北通鲲鹏70 AI旗舰", "kp70"),
			"516D" or "516E" => ("KP70A1", "北通鲲鹏70 午马限定款", "kp70a1"),
			"515F" or "5160" => ("KP70B", "北通鲲鹏70 AI智控旗舰手柄", "kp70"),
			"5174" or "5173" => ("KP70C", "北通鲲鹏70 6D升级款", "kp70c"),
			"518B" or "518A" => ("KP70C1", "北通鲲鹏70 异环联名款 · 薄荷", "kp70cbh"),
			"518C" or "518D" => ("KP70C2", "北通鲲鹏70 异环联名款 · 安魂曲", "kp70cah"),
			"519B" or "519C" => ("KP70C3", "北通鲲鹏70 异环联名款 · 娜娜莉", "kp70cnh"),
			"519D" or "519E" => ("KP70C4", "北通鲲鹏70 异环联名款 · 小吱", "kp70cxh"),
			"5196" or "5161" or "5177" or "5197" or "519A" or "5162" => ("PG01A", "北通盘古 智控游戏手柄", "pangu"),
			_ => (null, "北通手柄", null)
		};

		public string Name => Model.Name;

		public string? ModelCode => Model.Code;

		public Uri? Thumbnail
		{
			get
			{
				string? item = Model.Art;
				if (item == null)
				{
					return null;
				}
				return new Uri("pack://application:,,,/DeviceArt/" + item + ".png");
			}
		}

		public bool Direct => Access != "grip";

		public bool SharedTriggers
		{
			get
			{
				bool flag = Direct;
				if (flag)
				{
					bool flag2;
					switch (Pid)
					{
					case "5158":
					case "5159":
					case "5169":
					case "516F":
					case "5170":
					case "5150":
					case "5154":
					case "5164":
					case "5155":
					case "5165":
					case "515B":
					case "515C":
					case "515D":
					case "515E":
					case "516A":
					case "519A":
					case "5163":
					case "5153":
					case "5166":
					case "5196":
					case "5151":
					case "5161":
					case "5152":
					case "5162":
					case "5177":
					case "5197":
						flag2 = true;
						break;
					default:
						flag2 = false;
						break;
					}
					flag = flag2;
				}
				return flag;
			}
		}

		public bool LinearEffects
		{
			get
			{
				bool flag = Direct;
				if (flag)
				{
					string pid = Pid;
					bool flag2 = ((pid == "5194" || pid == "5195") ? true : false);
					flag = flag2;
				}
				return flag;
			}
		}

		public bool Linear
		{
			get
			{
				if (!SharedTriggers)
				{
					return LinearEffects;
				}
				return true;
			}
		}

		public bool ForceTriggers
		{
			get
			{
				bool flag = Direct;
				if (flag)
				{
					bool flag2;
					switch (Pid)
					{
					case "5173":
					case "5174":
					case "518A":
					case "518B":
					case "519B":
					case "518C":
					case "519C":
					case "518D":
					case "519D":
					case "516D":
					case "519E":
					case "516E":
					case "512F":
					case "515F":
					case "5130":
					case "5160":
						flag2 = true;
						break;
					default:
						flag2 = false;
						break;
					}
					flag = flag2;
				}
				return flag;
			}
		}

		public string Details
		{
			get
			{
				string? item = Model.Code;
				string text = ((item != null) ? (item + "  ·  ") : "");
				string pid = Pid;
				string transport = Transport;
				string pid2 = Pid;
				bool flag = ((pid2 == "5177" || pid2 == "519A") ? true : false);
				string text2 = (flag ? "USB（扩展肩键）" : (transport switch
				{
					"receiver" => "USB 接收器", 
					"bluetooth" => "蓝牙", 
					"usb" => "USB", 
					_ => "连接方式未识别", 
				}));
				return text + "20BC:" + pid + "  ·  " + text2;
			}
		}

		public string Status
		{
			get
			{
				if (Access == "open")
				{
					return "控制接口暂不可写";
				}
				bool flag;
				switch (Access)
				{
				case "metadata":
				case "interface":
				case "length":
					flag = true;
					break;
				default:
					flag = false;
					break;
				}
				return flag ? "控制接口需要检查" : ((!Input) ? "已检测到设备，等待 XInput 输入" : (Linear ? "握把震动 · 扳机震动" : (Shoulders ? "肩键震动 · 握把震动 · 扳机力反馈" : (Direct ? "握把震动 · 扳机力反馈" : "仅握把震动（XInput）"))));
			}
		}

	}

	private Device? selected;
	private static readonly Device DemoDevice = new("5173", "receiver", "ready", Input: true, "-", Shoulders: true);
	private bool demoMode;
	private Device? TuningDevice => demoMode ? DemoDevice : selected;

	private bool scanning;

	private static ProcessStartInfo EngineStartInfo(string? executable = null)
	{
		return new ProcessStartInfo(executable ?? App.EnginePath ?? throw new IOException("触觉引擎尚未就绪。"))
		{
			UseShellExecute = false,
			CreateNoWindow = true,
			RedirectStandardOutput = true,
			RedirectStandardError = true
		};
	}

	private static bool SameDeviceInterface(Device a, Device b)
	{
		if (a.Pid == b.Pid)
		{
			return string.Equals(a.Path, b.Path, StringComparison.OrdinalIgnoreCase);
		}
		return false;
	}

	private static bool ScanNeedsConfirmation(IReadOnlyList<Device> previous, IReadOnlyList<Device> current)
	{
		if (current.Count != 0 && !current.Any(delegate(Device d)
		{
			bool flag = !d.Input;
			if (!flag)
			{
				bool flag2;
				switch (d.Access)
				{
				case "open":
				case "metadata":
				case "interface":
				case "length":
					flag2 = true;
					break;
				default:
					flag2 = false;
					break;
				}
				flag = flag2;
			}
			return flag;
		}))
		{
			return previous.Any((Device old) => !current.Any((Device d) => SameDeviceInterface(old, d)));
		}
		return true;
	}

	private static List<Device> ParseDeviceScan(string output)
	{
		List<Device> list = new List<Device>();
		string[] array = output.Split('\n');
		foreach (string obj in array)
		{
			string[] array2 = obj.TrimEnd('\r').Split('\t');
			int num = array2.Length;
			bool flag = (uint)(num - 7) <= 1u;
			if (flag && !(array2[0] != "DEVICE") && ushort.TryParse(array2[1], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var result))
			{
				Device device = new Device(result.ToString("X4", CultureInfo.InvariantCulture), array2[2], array2[3], array2[4] == "1", array2[5], array2[6] == "1");
				int num2 = list.FindIndex((Device existing) => SameDeviceInterface(existing, device));
				if (num2 < 0)
				{
					list.Add(device);
					continue;
				}
				Device device2 = list[num2];
				Device device3 = ((device.Access == "ready") ? device : device2);
				list[num2] = device3 with
				{
					Input = (device2.Input || device.Input)
				};
			}
		}
		return list;
	}

	private static async Task<List<Device>> ReadDeviceScan()
	{
		ProcessStartInfo processStartInfo = EngineStartInfo();
		processStartInfo.ArgumentList.Add("--devices");
		using Process process = Process.Start(processStartInfo) ?? throw new IOException("设备扫描未能启动。");
		using CancellationTokenSource timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5.0));
		Task<string> output = process.StandardOutput.ReadToEndAsync();
		Task<string> stderr = process.StandardError.ReadToEndAsync();
		try
		{
			await process.WaitForExitAsync(timeout.Token);
		}
		catch (OperationCanceledException) when (timeout.IsCancellationRequested)
		{
			if (!process.HasExited)
			{
				process.Kill();
			}
			throw new IOException("设备扫描超时，请点击刷新设备重试。");
		}
		if (process.ExitCode != 0)
		{
			throw new IOException("设备扫描失败，请点击刷新设备重试。" + await stderr);
		}
		return ParseDeviceScan(await output);
	}

	private async Task ScanDevices(bool afterReconnect = false)
	{
		if (scanning)
		{
			return;
		}
		scanning = true;
		RefreshButton.IsEnabled = false;
		DeviceMessage.Text = "正在查找北通手柄…";
		try
		{
			Device[] previous = DeviceList.Items.OfType<Device>().ToArray();
			if (afterReconnect)
			{
				await Task.Delay(200);
			}
			List<Device> list = await ReadDeviceScan();
			int[] array = new int[3] { 150, 300, 450 };
			foreach (int millisecondsDelay in array)
			{
				if (!ScanNeedsConfirmation(previous, list))
				{
					break;
				}
				await Task.Delay(millisecondsDelay);
				list = await ReadDeviceScan();
			}
			DeviceList.ItemsSource = list;
			if (afterReconnect)
			{
				Device? old = selected;
				if (old is not null)
				{
					Device? device = list.FirstOrDefault((Device d) => SameDeviceInterface(old, d));
					if (device is not null)
					{
						selected = device;
					}
				}
			}
			DeviceMessage.Text = list.Count == 0 ? "未连接手柄。可以先试调参数，或连接手柄后刷新。" : $"检测到 {list.Count} 台设备。请选择要控制的手柄。";
			if (VendorAppRunning())
			{
				DeviceMessage.Text += " 北通智控正在运行，输出异常时可从托盘退出后重试。";
			}
		}
		catch (Exception ex) when (ex is IOException or Win32Exception or InvalidOperationException)
		{
			DeviceMessage.Text = ex.Message;
		}
		finally
		{
			scanning = false;
			RefreshButton.IsEnabled = true;
		}
	}

	private static bool VendorAppRunning()
	{
		bool result = false;
		string[] array = new string[3] { "aipan70", "newAIPan", "betopgame" };
		for (int i = 0; i < array.Length; i++)
		{
			Process[] processesByName = Process.GetProcessesByName(array[i]);
			foreach (Process obj in processesByName)
			{
				result = true;
				obj.Dispose();
			}
		}
		return result;
	}

	private async void RefreshDevices(object sender, RoutedEventArgs args)
	{
		await ScanDevices();
	}

	private void OpenDevice(object sender, RoutedEventArgs args)
	{
		if (!switchingMode && !demoMode && sender is FrameworkElement { DataContext: Device dataContext })
		{
			ShowSettings(dataContext);
		}
	}

	private void ShowSettings(Device device)
	{
		selected = device;
		ShowTuning(device);
	}

	private void OpenDemo(object sender, RoutedEventArgs args)
	{
		if (TuningDevice is null && !switchingMode)
		{
			demoMode = true;
			ShowTuning(DemoDevice);
		}
	}

	private void ShowTuning(Device device)
	{
		DeviceHeader.DataContext = device;
		DeviceTitle.Text = demoMode ? "离线演示" : device.Name;
		DeviceDetails.Text = demoMode ? $"示例设备 · {device.Name}" : device.Details;
		ShoulderCard.Visibility = ((!device.Shoulders) ? Visibility.Collapsed : Visibility.Visible);
		TriggerCard.Visibility = ((!device.Direct) ? Visibility.Collapsed : Visibility.Visible);
		FitAudioOutputs(OutputCards.ActualWidth);
		GripDetails.IsExpanded = false;
		TriggerDetails.IsExpanded = false;
		ShoulderDetails.IsExpanded = false;
		AudioProcessing.IsExpanded = false;
		StackPanel forceBase = ForceBase;
		Visibility visibility = (ForceFrequencyAndStart.Visibility = (device.Linear ? Visibility.Collapsed : Visibility.Visible));
		forceBase.Visibility = visibility;
		TriggerPressRow.Visibility = ((!device.Linear) ? Visibility.Collapsed : Visibility.Visible);
		TriggerStrengthLabel.Text = (device.Linear ? "输出强度" : "反冲强度");
		TriggerKick.Maximum = (device.Linear ? 100 : 60);
		Profile profile = demoMode ? new Profile(Grip: true, AudioGrip: true, Trigger: true)
			: persistProfile ? LoadProfile(device) : new Profile(Shoulder: true, 65, Grip: true, !device.Direct);
		Apply(profile);
		PresetsCard.Visibility = demoMode ? Visibility.Collapsed : Visibility.Visible;
		SignalWindowLabel.Text = demoMode ? "示例波形" : "最近 8 秒";
		if (demoMode)
		{
			SetPlaybackCalibration(name: "演示信号");
			PlaybackGain.IsEnabled = true;
			ShowSampleSignal();
		}
		else
		{
			LoadPresets();
		}
		RefreshControls();
		StatusPill.Text = "待启动";
		StatusLine.Text = device.Details + "  ·  " + device.Status;
		DevicePage.Visibility = Visibility.Collapsed;
		ScrollViewer settingsPage = SettingsPage;
		visibility = (SettingsFooter.Visibility = Visibility.Visible);
		settingsPage.Visibility = visibility;
		SettingsPage.ScrollToTop();
		LoadDsProfile();
	}

	private async void BackToDevices(object sender, RoutedEventArgs args)
	{
		if (worker == null && !switchingMode)
		{
			if (!SaveProfile()) return;
			SaveDsProfile();
			selected = null;
			if (demoMode)
			{
				demoMode = false;
				SetPlaybackCalibration();
				InputHistory.Clear();
				InputValue.Text = "0%";
				InputMeter.Value = ShoulderL.Value = ShoulderR.Value = GripL.Value = GripR.Value = TriggerL.Value = TriggerR.Value = 0;
			}
			ScrollViewer settingsPage = SettingsPage;
			Visibility visibility = (SettingsFooter.Visibility = Visibility.Collapsed);
			settingsPage.Visibility = visibility;
			DevicePage.Visibility = Visibility.Visible;
			if (persistProfile)
			{
				await ScanDevices();
			}
		}
	}

	public void PreviewDevice(string mode)
	{
		bool flag = mode.StartsWith("ds");
		bool flag2 = mode == "appsettings";
		if (flag)
		{
			string text = mode;
			mode = text.Substring(2, text.Length - 2);
		}
		if (flag2)
		{
			mode = "70";
		}
		Device[] array = new Device[5]
		{
			new Device("5128", "receiver", "grip", Input: true, "-", Shoulders: false),
			new Device("519C", "receiver", "ready", Input: true, "-", Shoulders: true),
			new Device("5130", "receiver", "ready", Input: true, "-", Shoulders: false),
			new Device("5195", "receiver", "ready", Input: true, "-", Shoulders: false),
			new Device("5162", "receiver", "ready", Input: true, "-", Shoulders: false)
		};
		switch (mode)
		{
		case "offline":
			DeviceMessage.Text = "未连接手柄。可以先试调参数，或连接手柄后刷新。";
			break;
		case "demo":
			OpenDemo(this, new RoutedEventArgs());
			break;
		case "20":
			ShowSettings(array[0]);
			break;
		case "70":
			ShowSettings(array[1]);
			break;
		case "70a":
			ShowSettings(array[2]);
			break;
		case "40e":
			ShowSettings(array[3]);
			break;
		default:
			DeviceMessage.Text = $"检测到 {array.Length} 台设备。请选择要控制的手柄。";
			DeviceList.ItemsSource = new Device[5]
			{
				array[1],
				array[3],
				array[4],
				array[0],
				array[2]
			};
			break;
		}
		if (flag)
		{
			DualSenseMode.IsChecked = true;
		}
		if (flag2)
		{
			ShowAppSettings(this, new RoutedEventArgs());
		}
		if (!persistProfile && selected is not null && !flag && !flag2)
		{
			PlaybackName.Text = "模拟输入";
			ShowSampleSignal();
			StatusPill.Text = "预览";
		}
	}

	private void ShowSampleSignal()
	{
		InputHistory.SetPreviewData([10, 17, 13, 37, 23, 58, 43, 64, 37, 32, 51, 29, 54, 69, 46, 36, 57, 42]);
		InputValue.Text = "42%";
		InputMeter.Value = 42;
		ShoulderL.Value = ShoulderOn.IsChecked == true ? 50 : 0;
		ShoulderR.Value = ShoulderOn.IsChecked == true ? 37 : 0;
		bool audioGrip = GripOn.IsChecked == true && GripAudio.IsChecked == true;
		GripL.Value = audioGrip ? 53 : 0;
		GripR.Value = audioGrip ? 38 : 0;
		TriggerL.Value = TriggerOn.IsChecked == true ? 34 : 0;
		TriggerR.Value = TriggerOn.IsChecked == true ? 24 : 0;
	}
}
