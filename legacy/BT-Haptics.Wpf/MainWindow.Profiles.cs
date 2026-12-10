using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;

namespace KP70Studio;

public partial class MainWindow
{
	private record Profile(bool Shoulder = true, int ShoulderGain = 65, bool Grip = false, bool AudioGrip = false, int GripGain = 50, bool Trigger = false, int Base = 9, int Kick = 30, int Start = 12, int Frequency = 20, int Sensitivity = 100, bool ShoulderPress = false, int? ShoulderSensitivity = null, int ShoulderThreshold = 2, int? GripSensitivity = null, int GripThreshold = 5, int? TriggerSensitivity = null, int TriggerThreshold = 20, bool TriggerPress = false, ChannelTuning?[]? Channels = null, string CloseAction = "ask", bool Dialogue = false, int? DialogueStrength = null, bool GripBgm = false, bool ShoulderBgm = false, bool LowLatencyDialogue = false, bool? Bgm = null, bool MixGrip = false)
	{
		public int EffectiveDialogueStrength()
		{
			return Math.Clamp(DialogueStrength ?? (Dialogue ? 60 : 0), 0, 100);
		}

		public bool EffectiveBgm()
		{
			bool? bgm = Bgm;
			if (!bgm.HasValue)
			{
				if (!GripBgm)
				{
					return ShoulderBgm;
				}
				return true;
			}
			return bgm == true;
		}

		public Profile Normalized(Device? device = null) => this with
		{
			ShoulderGain = Math.Clamp(ShoulderGain, 0, 100),
			GripGain = Math.Clamp(GripGain, 0, 100),
			Base = Math.Clamp(Base, 0, device is { Direct: true, Linear: false } ? 36 : 100),
			Kick = Math.Clamp(Kick, 0, device is { Direct: true, Linear: false } ? 60 : 100),
			Start = Math.Clamp(Start, 0, device is { Direct: true, Linear: false } ? 40 : 100),
			Frequency = Math.Clamp(Frequency, device is { Direct: true, Linear: false } ? 1 : 0,
				device is { Direct: true, Linear: false } ? 63 : 100),
			Sensitivity = Math.Clamp(Sensitivity, 10, 250),
			ShoulderSensitivity = ShoulderSensitivity is { } value ? Math.Clamp(value, 10, 250) : null,
			GripSensitivity = GripSensitivity is { } grip ? Math.Clamp(grip, 10, 250) : null,
			TriggerSensitivity = TriggerSensitivity is { } trigger ? Math.Clamp(trigger, 10, 250) : null,
			ShoulderThreshold = Math.Clamp(ShoulderThreshold, 0, 100),
			GripThreshold = Math.Clamp(GripThreshold, 0, 100),
			TriggerThreshold = Math.Clamp(TriggerThreshold, 0, 100),
			CloseAction = CloseAction is "tray" or "exit" ? CloseAction : "ask",
			Channels = Channels is { Length: 6 } values
				? values.Select((value, index) => value?.Normalized(device is { Direct: true, Linear: false } && index >= 4)).ToArray()
				: null
		};
	}

	private record NamedPreset(string Name, Profile Settings);

	private record PresetPack(int Version, string Model, string? ModelCode, string ProductId, List<NamedPreset> Presets);

	private readonly ChannelTuning?[] channels = new ChannelTuning[6];

	private static readonly string ProfileDirectory = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "BT-Haptics");

	private bool applying;

	private bool selectingPreset;

	private List<NamedPreset> presets = new List<NamedPreset>();

	private Profile? workingSettings;

	private string PresetsPath => Path.Combine(ProfileDirectory, SelectedDevice.Pid + ".presets.json");

	private int PresetIndex => PresetList.SelectedIndex - 1;

	private static string ProfilePath(Device device)
	{
		return Path.Combine(ProfileDirectory, device.Pid + ".json");
	}

	private static Profile LoadProfile(Device device)
	{
		Profile fallback = new Profile(Shoulder: true, 65, !device.Direct).Normalized(device);
		try
		{
			string path = ProfilePath(device);
			if (device.Direct && !File.Exists(path))
			{
				path = Path.Combine(ProfileDirectory, "profile.json");
			}
			return (JsonSerializer.Deserialize<Profile>(File.ReadAllText(path)) ?? fallback).Normalized(device);
		}
		catch (IOException)
		{
			return fallback;
		}
		catch (JsonException)
		{
			return fallback;
		}
		catch (UnauthorizedAccessException)
		{
			return fallback;
		}
	}

	private bool SaveProfile()
	{
		if (!persistProfile) return true;
		Device? device = selected;
		if (device is null) return true;
		try
		{
			Directory.CreateDirectory(ProfileDirectory);
			StoreJson(ProfilePath(device), Read().Normalized(device));
			return true;
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
		{
			StatusLine.Text = "配置保存失败：" + ex.Message;
			return false;
		}
	}

	private void Apply(Profile p)
	{
		applying = true;
		Array.Clear(channels);
		if (p.Channels is { Length: ChannelCount } overrides)
		{
			overrides.CopyTo(channels, 0);
		}
		ShoulderOn.IsChecked = p.Shoulder;
		ShoulderGain.Value = p.ShoulderGain;
		ShoulderPress.IsChecked = p.ShoulderPress;
		GripOn.IsChecked = p.Grip;
		GripAudio.IsChecked = p.AudioGrip;
		GripNative.IsChecked = !p.AudioGrip;
		GripGain.Value = p.GripGain;
		TriggerOn.IsChecked = p.Trigger;
		TriggerPress.IsChecked = p.TriggerPress;
		TriggerBase.Value = p.Base;
		TriggerKick.Value = p.Kick;
		TriggerStart.Value = p.Start;
		TriggerFrequency.Value = p.Frequency;
		ShoulderSensitivity.Value = p.ShoulderSensitivity ?? p.Sensitivity;
		ShoulderThreshold.Value = p.ShoulderThreshold;
		GripSensitivity.Value = p.GripSensitivity ?? p.Sensitivity;
		GripThreshold.Value = p.GripThreshold;
		TriggerSensitivity.Value = p.TriggerSensitivity ?? p.Sensitivity;
		TriggerThreshold.Value = p.TriggerThreshold;
		BgmSuppression.IsChecked = p.EffectiveBgm();
		DialogueStrength.Value = p.EffectiveDialogueStrength();
		DialogueLowLatency.IsChecked = p.LowLatencyDialogue;
		applying = false;
	}

	private Profile Read()
	{
		return new Profile(ShoulderOn.IsChecked == true, (int)ShoulderGain.Value, GripOn.IsChecked == true, GripAudio.IsChecked == true, (int)GripGain.Value, TriggerOn.IsChecked == true, (int)TriggerBase.Value, (int)TriggerKick.Value, (int)TriggerStart.Value, (int)TriggerFrequency.Value, 100, ShoulderPress.IsChecked == true, (int)ShoulderSensitivity.Value, (int)ShoulderThreshold.Value, (int)GripSensitivity.Value, (int)GripThreshold.Value, (int)TriggerSensitivity.Value, (int)TriggerThreshold.Value, TriggerPress.IsChecked == true, (ChannelTuning[])channels.Clone(), closeAction, DialogueStrength.Value > 0.0, (int)DialogueStrength.Value, GripBgm: false, ShoulderBgm: false, DialogueLowLatency.IsChecked == true, BgmSuppression.IsChecked == true);
	}

	private static ChannelTuning CommonTuning(Profile p, int index)
	{
		return (index / 2) switch
		{
			0 => new ChannelTuning(p.ShoulderGain, p.ShoulderSensitivity ?? p.Sensitivity, p.ShoulderThreshold), 
			1 => new ChannelTuning(p.GripGain, p.GripSensitivity ?? p.Sensitivity, p.GripThreshold), 
			_ => new ChannelTuning(p.Kick, p.TriggerSensitivity ?? p.Sensitivity, p.TriggerThreshold, null, p.Base, p.Kick, p.Start, p.Frequency), 
		};
	}

	private int[] AvailableChannels()
	{
		Device? device = TuningDevice;
		return (from index in Enumerable.Range(0, 6)
			where (index / 2) switch
			{
				0 => device?.Shoulders ?? false, 
				1 => true, 
				_ => device?.Direct ?? false, 
			}
			select index).ToArray();
	}

	internal ChannelTuningWindow CreateTuningWindow()
	{
		ChannelTuning[] common = (from i in Enumerable.Range(0, 6)
			select CommonTuning(Read(), i)).ToArray();
		Device? device = TuningDevice;
		return new ChannelTuningWindow(AvailableChannels(), common, channels, device?.Linear ?? false, device?.LinearEffects ?? false, delegate
		{
			WriteSettings();
		}, demoMode);
	}

	private void EditChannels(object sender, RoutedEventArgs args)
	{
		if (TuningDevice is not null)
		{
			ChannelTuningWindow channelTuningWindow = CreateTuningWindow();
			channelTuningWindow.Owner = this;
			channelTuningWindow.ShowDialog();
			SaveProfile();
		}
	}

	private void SettingsChanged(object sender, RoutedEventArgs args)
	{
		if (base.IsLoaded && !applying)
		{
			RefreshControls();
			WriteSettings();
			if (running && !dsSession && !stopping && error == null)
			{
				RefreshRunningStatus();
			}
		}
	}

	private void RefreshControls()
	{
		Profile profile = Read();
		ShoulderGain.IsEnabled = profile.Shoulder;
		Slider shoulderSensitivity = ShoulderSensitivity;
		bool isEnabled = (ShoulderThreshold.IsEnabled = profile.Shoulder);
		shoulderSensitivity.IsEnabled = isEnabled;
		ShoulderPress.IsEnabled = profile.Shoulder;
		Slider gripGain = GripGain;
		Slider gripSensitivity = GripSensitivity;
		bool flag = (GripThreshold.IsEnabled = profile.Grip && profile.AudioGrip);
		isEnabled = (gripSensitivity.IsEnabled = flag);
		gripGain.IsEnabled = isEnabled;
		bool trigger = profile.Trigger;
		TriggerPress.IsEnabled = trigger;
		DialogueLowLatency.IsEnabled = profile.EffectiveDialogueStrength() > 0;
		Slider triggerBase = TriggerBase;
		Slider triggerKick = TriggerKick;
		Slider triggerStart = TriggerStart;
		Slider triggerFrequency = TriggerFrequency;
		Slider triggerSensitivity = TriggerSensitivity;
		bool flag4 = (TriggerThreshold.IsEnabled = trigger);
		bool flag6 = (triggerSensitivity.IsEnabled = flag4);
		bool flag8 = (triggerFrequency.IsEnabled = flag6);
		flag = (triggerStart.IsEnabled = flag8);
		isEnabled = (triggerKick.IsEnabled = flag);
		triggerBase.IsEnabled = isEnabled;
		GripHint.Text = !profile.Grip ? "握把输出已关闭。"
			: profile.AudioGrip ? "建议关闭游戏内的握把震动。"
			: "震动强度由游戏控制。";
	}

	private static T? ReadJson<T>(string path)
	{
		try
		{
			return JsonSerializer.Deserialize<T>(File.ReadAllText(path));
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
		{
			return default(T);
		}
	}

	private static void StoreJson<T>(string path, T value)
	{
		string directoryName = Path.GetDirectoryName(Path.GetFullPath(path))!;
		string text = Path.Combine(directoryName, Guid.NewGuid().ToString("N") + ".tmp");
		try
		{
			Directory.CreateDirectory(directoryName);
			File.WriteAllText(text, JsonSerializer.Serialize(value));
			File.Move(text, path, overwrite: true);
		}
		finally
		{
			File.Delete(text);
		}
	}

	private void LoadPresets()
	{
		List<NamedPreset> loaded = persistProfile ? (ReadJson<List<NamedPreset>>(PresetsPath) ?? new List<NamedPreset>()) : new List<NamedPreset>();
		presets = loaded
			.Where(preset => preset is not null && preset.Settings is not null
				&& !string.IsNullOrWhiteSpace(preset.Name))
			.Select(preset => preset with { Name = preset.Name.Trim(), Settings = preset.Settings.Normalized(SelectedDevice) })
			.ToList();
		workingSettings = Read();
		ShowPresets(-1);
	}

	private void ShowPresets(int index)
	{
		selectingPreset = true;
		PresetList.ItemsSource = new NamedPreset[1]
		{
			new NamedPreset("当前设置", workingSettings ?? Read())
		}.Concat(presets).ToArray();
		PresetList.SelectedIndex = index + 1;
		selectingPreset = false;
		System.Windows.Controls.Button savePresetButton = SavePresetButton;
		System.Windows.Controls.Button renamePresetButton = RenamePresetButton;
		bool flag = (DeletePresetButton.IsEnabled = index >= 0);
		bool isEnabled = (renamePresetButton.IsEnabled = flag);
		savePresetButton.IsEnabled = isEnabled;
		ExportPresetButton.IsEnabled = presets.Count != 0;
	}

	private void PresetChanged(object sender, SelectionChangedEventArgs args)
	{
		if (selectingPreset || selected is null)
		{
			return;
		}
		int presetIndex = PresetIndex;
		System.Windows.Controls.Button savePresetButton = SavePresetButton;
		System.Windows.Controls.Button renamePresetButton = RenamePresetButton;
		bool flag = (DeletePresetButton.IsEnabled = presetIndex >= 0);
		bool isEnabled = (renamePresetButton.IsEnabled = flag);
		savePresetButton.IsEnabled = isEnabled;
		if (PresetList.SelectedItem is NamedPreset namedPreset)
		{
			if (args.RemovedItems.Count > 0 && args.RemovedItems[0] is NamedPreset { Name: "当前设置" })
			{
				workingSettings = Read();
			}
			Apply((presetIndex < 0) ? (workingSettings ?? namedPreset.Settings) : namedPreset.Settings);
			RefreshControls();
			WriteSettings();
			if (running && !stopping)
			{
				RefreshRunningStatus();
			}
			SaveProfile();
		}
	}

	private static List<NamedPreset> NormalizePresets(Device device, List<NamedPreset> presets, List<NamedPreset> current)
	{
		if (presets.Count > 200 && presets.Count >= current.Count)
			throw new InvalidDataException("预设数量过多，请先删除部分预设。");
		HashSet<string> existingNames = current.Select(preset => preset.Name).ToHashSet(StringComparer.Ordinal);
		List<NamedPreset> normalized = presets.Select((preset, index) =>
		{
			if (preset is null || preset.Settings is null || string.IsNullOrWhiteSpace(preset.Name))
				throw new InvalidDataException($"第 {index + 1} 个预设名称无效。");
			string name = preset.Name.Trim();
			if (name.Length > 40 && !existingNames.Contains(preset.Name))
				throw new InvalidDataException($"第 {index + 1} 个预设名称不能超过 40 个字符。");
			return preset with { Name = name, Settings = preset.Settings.Normalized(device) };
		}).ToList();
		if (normalized.Select(preset => preset.Name).Distinct(StringComparer.OrdinalIgnoreCase).Count() != normalized.Count)
			throw new InvalidDataException("预设名称不能重复。");
		return normalized;
	}

	private void ChangePresets(List<NamedPreset> updated, int index)
	{
		if (selected is null) return;
		List<NamedPreset> normalized;
		try
		{
			normalized = NormalizePresets(SelectedDevice, updated, presets);
			StoreJson(PresetsPath, normalized);
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or InvalidDataException)
		{
			System.Windows.MessageBox.Show(this, "保存预设失败：" + ex.Message, "预设");
			return;
		}
		presets = normalized;
		ShowPresets(index);
		SaveProfile();
	}

	private void SavePreset(object sender, RoutedEventArgs args)
	{
		int presetIndex = PresetIndex;
		if (presetIndex >= 0)
		{
			List<NamedPreset> list = presets.ToList();
			list[presetIndex] = list[presetIndex] with
			{
				Settings = Read()
			};
			ChangePresets(list, presetIndex);
		}
	}

	private void AddPreset(object sender, RoutedEventArgs args)
	{
		string? text = AskPresetName("另存为", "", -1);
		if (text != null)
		{
			var updated = new List<NamedPreset>(presets) { new NamedPreset(text, Read()) };
			ChangePresets(updated, presets.Count);
		}
	}

	private void ImportPresets(object sender, RoutedEventArgs args)
	{
		if (selected is null)
		{
			return;
		}
		Microsoft.Win32.OpenFileDialog openFileDialog = new Microsoft.Win32.OpenFileDialog
		{
			Filter = "预设文件 (*.json)|*.json",
			Title = "导入预设"
		};
		if (openFileDialog.ShowDialog(this) != true)
		{
			return;
		}
		try
		{
			using FileStream fileStream = File.OpenRead(openFileDialog.FileName);
			if (fileStream.Length > 2097152)
			{
				throw new InvalidDataException("预设文件过大。");
			}
			using StreamReader streamReader = new StreamReader(fileStream);
			using JsonDocument jsonDocument = JsonDocument.Parse(streamReader.ReadToEnd());
			JsonElement rootElement = jsonDocument.RootElement;
			PresetPack? presetPack = null;
			List<NamedPreset>? list;
			if (rootElement.ValueKind == JsonValueKind.Array)
			{
				list = rootElement.Deserialize<List<NamedPreset>>();
			}
			else
			{
				presetPack = rootElement.Deserialize<PresetPack>();
				if (presetPack is null || presetPack.Version != 1)
				{
					throw new InvalidDataException("不支持此预设文件的版本。");
				}
				list = presetPack.Presets;
			}
			if (list == null || list.Count == 0 || list.Any((NamedPreset preset) => preset?.Settings is null || string.IsNullOrWhiteSpace(preset.Name)))
			{
				throw new InvalidDataException("文件里没有有效的工坊预设。");
			}
			int num;
			if (presetPack is not null)
			{
				if (!string.Equals(presetPack.ProductId, selected.Pid, StringComparison.OrdinalIgnoreCase))
				{
					string? modelCode = SelectedDevice.ModelCode;
					num = ((modelCode != null && string.Equals(presetPack.ModelCode, modelCode, StringComparison.OrdinalIgnoreCase)) ? 1 : 0);
				}
				else
				{
					num = 1;
				}
			}
			else
			{
				num = 0;
			}
			bool flag = (byte)num != 0;
			string value = (string.IsNullOrWhiteSpace(presetPack?.Model) ? "未标注型号" : presetPack.Model);
			string value2 = ((presetPack is not null && !flag) ? "\n\n不同型号的震动参数可能需要重新调整。" : "");
			if (System.Windows.MessageBox.Show(this, $"{value} → {selected.Name}\n共 {list.Count} 个预设{value2}", "导入预设", MessageBoxButton.OKCancel) != MessageBoxResult.OK)
			{
				return;
			}
			List<NamedPreset> list2 = presets.ToList();
			int num2 = 0;
			foreach (NamedPreset item in list)
			{
				string name = item.Name.Trim();
				if (!list2.Any((NamedPreset namedPreset) => string.Equals(namedPreset.Name, name, StringComparison.OrdinalIgnoreCase)))
				{
					list2.Add(item with
					{
						Name = name
					});
					num2++;
				}
			}
			if (num2 == 0)
			{
				System.Windows.MessageBox.Show(this, "同名预设已存在。", "导入预设");
				return;
			}
			list2 = NormalizePresets(SelectedDevice, list2, presets);
			StoreJson(PresetsPath, list2);
			presets = list2;
			ShowPresets(PresetIndex);
			int num3 = list.Count - num2;
			System.Windows.MessageBox.Show(this, (num3 == 0) ? $"已导入 {num2} 个预设。" : $"已导入 {num2} 个预设，跳过 {num3} 个同名预设。", "导入预设");
		}
		catch (JsonException)
		{
			System.Windows.MessageBox.Show(this, "文件格式有误。请选择工坊的预设 JSON 文件。", "导入预设");
		}
		catch (Exception ex2) when (((ex2 is IOException || ex2 is UnauthorizedAccessException || ex2 is InvalidDataException) ? 1 : 0) != 0)
		{
			System.Windows.MessageBox.Show(this, ex2.Message, "导入预设");
		}
	}

	private void ExportPresets(object sender, RoutedEventArgs args)
	{
		Device? device = selected;
		if (device is null || presets.Count == 0)
		{
			return;
		}
		Microsoft.Win32.SaveFileDialog saveFileDialog = new Microsoft.Win32.SaveFileDialog
		{
			Title = "导出预设",
			Filter = "预设文件 (*.json)|*.json",
			FileName = (device.ModelCode ?? device.Pid) + "-" + device.Pid + "-预设.json"
		};
		if (saveFileDialog.ShowDialog(this) != true)
		{
			return;
		}
		try
		{
			StoreJson(saveFileDialog.FileName, new PresetPack(1, device.Name, device.ModelCode, device.Pid, presets));
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
		{
			System.Windows.MessageBox.Show(this, ex.Message, "导出预设");
		}
	}

	private void RenamePreset(object sender, RoutedEventArgs args)
	{
		int presetIndex = PresetIndex;
		if (presetIndex >= 0)
		{
			string? text = AskPresetName("重命名", presets[presetIndex].Name, presetIndex);
			if (text != null)
			{
				List<NamedPreset> list = presets.ToList();
				list[presetIndex] = list[presetIndex] with
				{
					Name = text
				};
				ChangePresets(list, presetIndex);
			}
		}
	}

	private void DeletePreset(object sender, RoutedEventArgs args)
	{
		int presetIndex = PresetIndex;
		if (presetIndex >= 0)
		{
			StackPanel panel;
			System.Windows.Controls.Button confirm;
			Window dialog = CreatePresetDialog("删除预设", "删除", "DangerAction", out panel, out confirm);
			panel.Children.Insert(0, new TextBlock
			{
				Text = "删除「" + presets[presetIndex].Name + "」？",
				TextWrapping = TextWrapping.Wrap
			});
			confirm.Click += delegate
			{
				dialog.DialogResult = true;
			};
			if (dialog.ShowDialog() == true)
			{
				List<NamedPreset> list = presets.ToList();
				list.RemoveAt(presetIndex);
				workingSettings = Read();
				ChangePresets(list, -1);
			}
		}
	}

	private string? AskPresetName(string title, string initial, int except)
	{
		StackPanel panel;
		System.Windows.Controls.Button confirm;
		Window dialog = CreatePresetDialog(title, "确定", "Action", out panel, out confirm);
		System.Windows.Controls.TextBox input = new System.Windows.Controls.TextBox
		{
			Text = initial,
			MaxLength = 40,
			Margin = new Thickness(0.0, 8.0, 0.0, 0.0),
			Style = (Style)FindResource("PresetInput")
		};
		AutomationProperties.SetName(input, "预设名称");
		TextBlock status = new TextBlock
		{
			Margin = new Thickness(0.0, 7.0, 0.0, 0.0),
			Visibility = Visibility.Collapsed
		};
		status.SetResourceReference(TextBlock.ForegroundProperty, "Danger");
		panel.Children.Insert(0, new TextBlock
		{
			Text = "预设名称"
		});
		panel.Children.Insert(1, input);
		panel.Children.Insert(2, status);
		dialog.Loaded += delegate
		{
			input.Focus();
			input.SelectAll();
		};
		confirm.Click += delegate
		{
			string name = input.Text.Trim();
			bool flag = name == "当前设置" || presets.Where((NamedPreset namedPreset, int i) => i != except).Any((NamedPreset p) => p.Name.Equals(name, StringComparison.OrdinalIgnoreCase));
			if (name.Length == 0 || flag)
			{
				status.Text = (flag ? "这个名称已存在。" : "请输入名称。");
				status.Visibility = Visibility.Visible;
			}
			else
			{
				dialog.DialogResult = true;
			}
		};
		if (dialog.ShowDialog() != true)
		{
			return null;
		}
		return input.Text.Trim();
	}

	private Window CreatePresetDialog(string title, string action, string style, out StackPanel panel, out System.Windows.Controls.Button confirm)
	{
		Window window = new Window();
		window.Owner = this;
		window.Title = title;
		window.Width = 350.0;
		window.SizeToContent = SizeToContent.Height;
		window.WindowStartupLocation = WindowStartupLocation.CenterOwner;
		window.ResizeMode = ResizeMode.NoResize;
		window.ShowInTaskbar = false;
		window.SetResourceReference(System.Windows.Controls.Control.BackgroundProperty, "Surface");
		window.SetResourceReference(System.Windows.Controls.Control.ForegroundProperty, "Text");
		panel = new StackPanel();
		StackPanel stackPanel = new StackPanel
		{
			Orientation = System.Windows.Controls.Orientation.Horizontal,
			HorizontalAlignment = System.Windows.HorizontalAlignment.Right,
			Margin = new Thickness(0.0, 16.0, 0.0, 0.0)
		};
		System.Windows.Controls.Button element = new System.Windows.Controls.Button
		{
			Content = "取消",
			IsCancel = true,
			Style = (Style)FindResource("SecondaryAction")
		};
		confirm = new System.Windows.Controls.Button
		{
			Content = action,
			IsDefault = (style != "DangerAction"),
			Margin = new Thickness(8.0, 0.0, 0.0, 0.0),
			Style = (Style)FindResource(style)
		};
		stackPanel.Children.Add(element);
		stackPanel.Children.Add(confirm);
		panel.Children.Add(stackPanel);
		window.Content = new Border
		{
			Margin = new Thickness(12.0),
			Child = panel,
			Style = (Style)FindResource("Card")
		};
		return window;
	}
}
