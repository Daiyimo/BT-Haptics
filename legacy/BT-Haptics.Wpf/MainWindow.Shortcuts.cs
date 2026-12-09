using System;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Numerics;
using System.Runtime.InteropServices;
using System.Security;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Threading;
using Microsoft.Win32;

namespace KP70Studio;

public partial class MainWindow
{
	private sealed class PadChordTrigger
	{
		private bool ready;

		private bool armed;

		private long? pressedAt;

		public void Reset()
		{
			ready = (armed = false);
			pressedAt = null;
		}

		public bool Update(uint? buttons, uint binding, long now)
		{
			if (!buttons.HasValue || binding == 0)
			{
				Reset();
				return false;
			}
			if (buttons == 0)
			{
				bool result = ready && armed;
				Reset();
				ready = true;
				return result;
			}
			if (!ready)
			{
				return false;
			}
			if ((buttons.Value & ~binding) != 0)
			{
				Reset();
				return false;
			}
			if (buttons == binding)
			{
				long valueOrDefault = pressedAt.GetValueOrDefault();
				if (!pressedAt.HasValue)
				{
					valueOrDefault = now;
					pressedAt = valueOrDefault;
				}
				armed |= now - pressedAt.Value >= 450;
			}
			else if (!armed)
			{
				pressedAt = null;
			}
			return false;
		}
	}

	[StructLayout(LayoutKind.Explicit, Size = 16)]
	private struct PadState
	{
		[FieldOffset(4)]
		public uint ButtonsAndTriggers;
	}

	[Flags]
	private enum PlayMode
	{
		Native = 1,
		Audio = 2,
		DualSense = 4
	}

	private record ShortcutOptions(bool Enabled = false, int Modifiers = 6, int VirtualKey = 120, PlayMode Modes = PlayMode.Native | PlayMode.Audio | PlayMode.DualSense, int NativePulses = 1, int AudioPulses = 3, int DualSensePulses = 2, bool PadEnabled = false, uint PadChord = 160u);

	[StructLayout(LayoutKind.Explicit, Size = 32)]
	private struct PadIdentity
	{
		[FieldOffset(20)]
		public ushort Vendor;

		[FieldOffset(22)]
		public ushort Product;
	}

	private const uint PadButtonMask = 62463u;

	private const uint PadLeftTrigger = 65536u;

	private const uint PadRightTrigger = 131072u;

	private const uint DefaultPadChord = 160u;

	private const int ShortcutHoldMs = 450;

	private const int DsButtonOffset = 24;

	private static readonly (uint Mask, string Name)[] PadNames = new(uint, string)[16]
	{
		(1u, "↑"),
		(2u, "↓"),
		(4u, "←"),
		(8u, "→"),
		(16u, "Start"),
		(32u, "Back"),
		(64u, "L3"),
		(128u, "R3"),
		(256u, "LB"),
		(512u, "RB"),
		(65536u, "LT"),
		(131072u, "RT"),
		(4096u, "A"),
		(8192u, "B"),
		(16384u, "X"),
		(32768u, "Y")
	};

	private DispatcherTimer? padShortcutTimer;

	private readonly PadChordTrigger padTrigger = new PadChordTrigger();

	private bool recordingPad;

	private bool recorderReady;

	private uint recordedButtons;

	private long recordDeadline;

	private const int HotkeyId = 1;

	private const int HotkeyMessage = 786;

	private static readonly PlayMode[] ModeOrder = new PlayMode[3]
	{
		PlayMode.Native,
		PlayMode.Audio,
		PlayMode.DualSense
	};

	private ShortcutOptions shortcut = new ShortcutOptions();

	private HwndSource? hotkeySource;

	private bool registeredHotkey;

	private bool loadingShortcut;

	private bool switchingMode;

	private TaskCompletionSource<bool>? waitingForRelease;

	[DllImport("xinput1_4.dll")]
	private static extern uint XInputGetState(uint slot, out PadState state);

	private static uint ShortcutButtons(uint packed)
	{
		return (packed & 0xF3FF) | (uint)((((packed >> 16) & 0xFF) >= 128) ? 65536 : 0) | (uint)((packed >> 24 >= 128) ? 131072 : 0);
	}

	private static string FormatPadChord(uint buttons)
	{
		return string.Join(" + ", from key in PadNames
			where (key.Mask & buttons) != 0
			select key.Name);
	}

	private static bool PadChordAllowed(uint buttons)
	{
		if (buttons != 0 && (buttons & 0xFFFC0C00u) == 0)
		{
			return (buttons & 0x310) != 784;
		}
		return false;
	}

	private void InitializeControllerShortcut()
	{
		PadShortcutEnabled.IsChecked = shortcut.PadEnabled;
		if (!PadChordAllowed(shortcut.PadChord))
		{
			shortcut = shortcut with
			{
				PadChord = 160u
			};
		}
		RecordPadShortcut.Content = FormatPadChord(shortcut.PadChord);
		if (persistProfile)
		{
			padShortcutTimer = new DispatcherTimer(DispatcherPriority.Background)
			{
				Interval = TimeSpan.FromMilliseconds(25.0)
			};
			padShortcutTimer.Tick += delegate
			{
				PollPadShortcut();
			};
		}
	}

	private void UpdateControllerShortcut()
	{
		padShortcutTimer?.Stop();
		padTrigger.Reset();
		if (shortcut.PadEnabled || recordingPad)
		{
			padShortcutTimer?.Start();
		}
		if (!recordingPad)
		{
			RecordPadShortcut.ToolTip = "按住约半秒，松开后切换。点击录制。";
		}
	}

	private async void BeginPadRecording(object sender, RoutedEventArgs args)
	{
		if (switchingMode || stopping)
		{
			return;
		}
		if (recordingPad)
		{
			EndPadRecording();
			return;
		}
		recordingPad = true;
		recorderReady = false;
		recordedButtons = 0u;
		recordDeadline = Environment.TickCount64 + 12000;
		RecordPadShortcut.Content = "录制中 · 点击取消";
		RecordPadShortcut.ToolTip = "先松开所有键，再按住想录的键，最后松开。";
		UpdateControllerShortcut();
		if (selected is null && !scanning && worker == null)
		{
			await ScanDevices();
		}
	}

	private void EndPadRecording()
	{
		if (recordingPad)
		{
			recordingPad = false;
			RecordPadShortcut.Content = FormatPadChord(shortcut.PadChord);
			UpdateControllerShortcut();
		}
	}

	private uint? ReadPadShortcutButtons()
	{
		if (dsSession)
		{
			if (!running || settings == null)
			{
				return null;
			}
			return ShortcutButtons(settings.ReadUInt32(DsButtonOffset));
		}
		Device? device = selected ?? ((DeviceList.Items.Count == 1) ? (DeviceList.Items[0] as Device) : null);
		if (device is null && DeviceList.Items.Count > 1)
		{
			return null;
		}
		if (device is not null && DeviceList.Items.OfType<Device>().Count((Device d) => d.Pid == device.Pid) > 1)
		{
			return null;
		}
		ushort result = 0;
		if (device is not null && !ushort.TryParse(device.Pid, NumberStyles.HexNumber, null, out result))
		{
			return null;
		}
		uint? num = null;
		uint? result2 = null;
		int num2 = 0;
		for (uint num3 = 0u; num3 < 4; num3++)
		{
			if (XInputGetState(num3, out var state) != 0)
			{
				continue;
			}
			num2++;
			PadIdentity identity;
			try
			{
				if (GetPadIdentity(1u, num3, 0u, out identity) != 0)
				{
					identity = default(PadIdentity);
				}
			}
			catch (EntryPointNotFoundException)
			{
				identity = default(PadIdentity);
			}
			if (identity.Vendor == 8380 && (result == 0 || result == identity.Product))
			{
				if (num.HasValue)
				{
					return null;
				}
				num = ShortcutButtons(state.ButtonsAndTriggers);
			}
			else
			{
				ushort vendor = identity.Vendor;
				if ((vendor == 0 || vendor == 1118) ? true : false)
				{
					result2 = ShortcutButtons(state.ButtonsAndTriggers);
				}
			}
		}
		uint? result3 = num;
		if (!result3.HasValue)
		{
			if (num2 != 1 || device is null)
			{
				return null;
			}
			return result2;
		}
		return result3;
	}

	private void PollPadShortcut()
	{
		if (closing || managingDriver || switchingMode || stopping)
		{
			padTrigger.Reset();
			return;
		}
		uint? num = ReadPadShortcutButtons();
		long tickCount = Environment.TickCount64;
		if (recordingPad)
		{
			if (tickCount >= recordDeadline)
			{
				EndPadRecording();
				AnnounceMode("录制超时。请连接并选中要使用的手柄。");
			}
			else if (!num.HasValue)
			{
				recorderReady = false;
				recordedButtons = 0u;
			}
			else if (!recorderReady)
			{
				recorderReady = num == 0;
			}
			else if (num != 0)
			{
				if (BitOperations.PopCount(num.Value) > BitOperations.PopCount(recordedButtons))
				{
					recordedButtons = num.Value;
					RecordPadShortcut.Content = "松开按键保存";
					RecordPadShortcut.ToolTip = FormatPadChord(recordedButtons);
				}
			}
			else if (recordedButtons != 0)
			{
				uint num2 = recordedButtons;
				EndPadRecording();
				if (!PadChordAllowed(num2))
				{
					AnnounceMode("LB + RB + Start 是固件组合。请换一组按键。");
					return;
				}
				shortcut = shortcut with
				{
					PadChord = num2
				};
				RecordPadShortcut.Content = FormatPadChord(num2);
				SaveAppOptions();
			}
		}
		else if (shortcut.PadEnabled && padTrigger.Update(num, shortcut.PadChord, tickCount))
		{
			CycleShortcut();
		}
	}

	[DllImport("user32.dll", SetLastError = true)]
	private static extern bool RegisterHotKey(nint window, int id, uint modifiers, uint key);

	[DllImport("user32.dll")]
	private static extern bool UnregisterHotKey(nint window, int id);

	private void InitializeShortcuts()
	{
		loadingShortcut = true;
		ShortcutEnabled.IsChecked = shortcut.Enabled;
		CycleNative.IsChecked = shortcut.Modes.HasFlag(PlayMode.Native);
		CycleAudio.IsChecked = shortcut.Modes.HasFlag(PlayMode.Audio);
		CycleDs.IsChecked = shortcut.Modes.HasFlag(PlayMode.DualSense);
		System.Windows.Controls.ComboBox[] array = new System.Windows.Controls.ComboBox[3] { NativeCue, AudioCue, DsCue };
		for (int i = 0; i < array.Length; i++)
		{
			array[i].ItemsSource = new string[6] { "关闭", "1 下", "2 下", "3 下", "4 下", "5 下" };
		}
		NativeCue.SelectedIndex = Math.Clamp(shortcut.NativePulses, 0, 5);
		AudioCue.SelectedIndex = Math.Clamp(shortcut.AudioPulses, 0, 5);
		DsCue.SelectedIndex = Math.Clamp(shortcut.DualSensePulses, 0, 5);
		KeyCapture.Text = FormatShortcut();
		InitializeControllerShortcut();
		if (persistProfile)
		{
			try
			{
				using RegistryKey? registryKey = Registry.CurrentUser.OpenSubKey("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
				StartAtLogin.IsChecked = registryKey?.GetValue("BTHaptics") is string;
			}
			catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or SecurityException)
			{
				StartupStatus.Text = "无法读取 Windows 启动项。";
			}
		}
		loadingShortcut = false;
		UpdateShortcut();
		UpdateControllerShortcut();
	}

	private void AttachShortcut(nint window)
	{
		if (persistProfile)
		{
			hotkeySource = HwndSource.FromHwnd(window);
			hotkeySource?.AddHook(HotkeyHook);
			UpdateShortcut();
		}
	}

	private void RemoveShortcut()
	{
		if (registeredHotkey)
		{
			HwndSource? hwndSource = hotkeySource;
			if (hwndSource != null && !hwndSource.IsDisposed)
			{
				UnregisterHotKey(hwndSource.Handle, 1);
			}
		}
		registeredHotkey = false;
	}

	private nint HotkeyHook(nint hwnd, int message, nint wParam, nint lParam, ref bool handled)
	{
		if (message == 786 && ((IntPtr)wParam).ToInt64() == 1)
		{
			handled = true;
			if (registeredHotkey)
			{
				base.Dispatcher.BeginInvoke(DispatcherPriority.Normal, (Action)delegate
				{
					if (registeredHotkey)
					{
						CycleShortcut();
					}
				});
			}
		}
		return IntPtr.Zero;
	}

	private void UpdateShortcut()
	{
		RemoveShortcut();
		KeyCapture.IsEnabled = shortcut.Enabled;
		KeyCapture.ToolTip = "点击录制组合键。按 Esc 取消。";
		if (!shortcut.Enabled || KeyCapture.IsKeyboardFocused)
		{
			return;
		}
		if (ModeOrder.Count((PlayMode mode) => shortcut.Modes.HasFlag(mode)) < 2)
		{
			KeyCapture.ToolTip = "至少选择两种模式才会启用切换。";
			return;
		}
		HwndSource? hwndSource = hotkeySource;
		if (hwndSource == null || hwndSource.IsDisposed)
		{
			return;
		}
		registeredHotkey = RegisterHotKey(hwndSource.Handle, 1, (uint)((shortcut.Modifiers & 7) | 0x4000), (uint)shortcut.VirtualKey);
		if (!registeredHotkey)
		{
			KeyCapture.ToolTip = "这个组合键已被占用或系统保留。请换一个。";
			if (AppSettingsPage.IsVisible)
			{
				AnnounceMode("这个组合键已被占用或系统保留。请换一个。");
			}
		}
	}

	private string FormatShortcut()
	{
		string text = (((shortcut.Modifiers & 2) != 0) ? "Ctrl + " : "") + (((shortcut.Modifiers & 1) != 0) ? "Alt + " : "") + (((shortcut.Modifiers & 4) != 0) ? "Shift + " : "");
		Key key = KeyInterop.KeyFromVirtualKey(shortcut.VirtualKey);
		string text2;
		switch (key)
		{
		case Key.D0:
		case Key.D1:
		case Key.D2:
		case Key.D3:
		case Key.D4:
		case Key.D5:
		case Key.D6:
		case Key.D7:
		case Key.D8:
		case Key.D9:
			text2 = ((int)(key - 34)).ToString(CultureInfo.InvariantCulture);
			break;
		case Key.NumPad0:
		case Key.NumPad1:
		case Key.NumPad2:
		case Key.NumPad3:
		case Key.NumPad4:
		case Key.NumPad5:
		case Key.NumPad6:
		case Key.NumPad7:
		case Key.NumPad8:
		case Key.NumPad9:
			text2 = $"小键盘 {key - 74}";
			break;
		case Key.OemPlus:
			text2 = "= / +";
			break;
		case Key.OemMinus:
			text2 = "- / _";
			break;
		case Key.OemComma:
			text2 = ", / <";
			break;
		case Key.OemPeriod:
			text2 = ". / >";
			break;
		default:
			text2 = key.ToString();
			break;
		}
		string text3 = text2;
		return text + text3;
	}

	private void ShortcutFocusChanged(object sender, KeyboardFocusChangedEventArgs e)
	{
		UpdateShortcut();
	}

	private void CaptureShortcut(object sender, System.Windows.Input.KeyEventArgs e)
	{
		Key key = ((e.Key == Key.System) ? e.SystemKey : e.Key);
		ModifierKeys modifiers = Keyboard.Modifiers;
		if (modifiers == ModifierKeys.None && key == Key.Tab)
		{
			return;
		}
		e.Handled = true;
		if (modifiers == ModifierKeys.None && key == Key.Escape)
		{
			ShortcutEnabled.Focus();
		}
		else
		{
			if ((uint)(key - 116) <= 5u)
			{
				return;
			}
			if (!KeyboardKeyAllowed(key, modifiers))
			{
				if (!e.IsRepeat)
				{
					AnnounceMode("可单用功能键，也可用 Ctrl、Alt 或 Shift 加其他键。F12 和 Win 组合除外。");
				}
				return;
			}
			shortcut = shortcut with
			{
				Modifiers = (int)modifiers,
				VirtualKey = KeyInterop.VirtualKeyFromKey(key)
			};
			KeyCapture.Text = FormatShortcut();
			SaveAppOptions();
			ShortcutEnabled.Focus();
			UpdateShortcut();
		}
	}

	private static bool KeyboardKeyAllowed(Key key, ModifierKeys modifiers)
	{
		bool flag = !modifiers.HasFlag(ModifierKeys.Windows) && KeyInterop.VirtualKeyFromKey(key) != 0;
		if (flag)
		{
			bool flag2 = (((uint)(key - 70) <= 1u || key == Key.F12 || (uint)(key - 116) <= 5u) ? true : false);
			flag = !flag2;
		}
		bool flag3 = flag;
		if (flag3)
		{
			bool flag2 = modifiers != ModifierKeys.None;
			if (!flag2)
			{
				bool flag4;
				switch (key)
				{
				case Key.Pause:
				case Key.F1:
				case Key.F2:
				case Key.F3:
				case Key.F4:
				case Key.F5:
				case Key.F6:
				case Key.F7:
				case Key.F8:
				case Key.F9:
				case Key.F10:
				case Key.F11:
				case Key.F12:
				case Key.F13:
				case Key.F14:
				case Key.F15:
				case Key.F16:
				case Key.F17:
				case Key.F18:
				case Key.F19:
				case Key.F20:
				case Key.F21:
				case Key.F22:
				case Key.F23:
				case Key.F24:
				case Key.Scroll:
					flag4 = true;
					break;
				default:
					flag4 = false;
					break;
				}
				flag2 = flag4;
			}
			flag3 = flag2;
		}
		return flag3;
	}

	private void ShortcutChanged(object sender, RoutedEventArgs e)
	{
		if (!loadingShortcut && base.IsInitialized)
		{
			shortcut = shortcut with
			{
				Enabled = (ShortcutEnabled.IsChecked == true),
				PadEnabled = (PadShortcutEnabled.IsChecked == true),
				Modes = (PlayMode)(((CycleNative.IsChecked == true) ? 1 : 0) | ((CycleAudio.IsChecked == true) ? 2 : 0) | ((CycleDs.IsChecked == true) ? 4 : 0)),
				NativePulses = NativeCue.SelectedIndex,
				AudioPulses = AudioCue.SelectedIndex,
				DualSensePulses = DsCue.SelectedIndex
			};
			SaveAppOptions();
			UpdateShortcut();
			UpdateControllerShortcut();
		}
	}

	private static PlayMode? NextMode(PlayMode current, PlayMode enabled, bool supportsDs)
	{
		PlayMode[] array = ModeOrder.Where((PlayMode mode) => enabled.HasFlag(mode) && (mode != PlayMode.DualSense || supportsDs)).ToArray();
		if (array.Length >= 2)
		{
			return array[(Array.IndexOf(array, current) + 1) % array.Length];
		}
		return null;
	}

	private async void CycleShortcut()
	{
		if (demoMode || recordingPad || switchingMode || stopping || closing || managingDriver)
		{
			return;
		}
		switchingMode = true;
		try
		{
			if (selected is null)
			{
				if (scanning)
				{
					AnnounceMode("正在查找手柄，请稍后再按一次。");
					return;
				}
				await ScanDevices();
				if (selected is null && DeviceList.Items.Count == 1 && DeviceList.Items[0] is Device device)
				{
					bool num = AppSettingsPage.Visibility == Visibility.Visible;
					ShowSettings(device);
					if (num)
					{
						ScrollViewer settingsPage = SettingsPage;
						Visibility visibility = (SettingsFooter.Visibility = Visibility.Collapsed);
						settingsPage.Visibility = visibility;
					}
				}
			}
			Device? device2 = selected;
			if (device2 is null)
			{
				AnnounceMode("请先连接并选择要切换的手柄。");
				return;
			}
			PlayMode playMode = ((worker == null) ? PlayMode.Native : (dsSession ? PlayMode.DualSense : PlayMode.Audio));
			bool flag = shortcut.Modes.HasFlag(PlayMode.DualSense);
			bool flag2 = flag && device2.ForceTriggers && (playMode == PlayMode.DualSense || (device2.Access == "ready" && InstalledHidHide() is not null && UsbReady()));
			PlayMode? next = NextMode(playMode, shortcut.Modes, flag2);
			if (!next.HasValue)
			{
				AnnounceMode((flag && device2.ForceTriggers && !flag2) ? "DS5 暂不可用。请检查手柄连接和 HidHide、USB/IP 驱动，或再勾选一种可用模式。" : "至少勾选两种当前手柄可用的模式。");
				return;
			}
			if (worker != null)
			{
				waitingForRelease = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
				StopWorker();
				if (!(await waitingForRelease.Task.WaitAsync(TimeSpan.FromSeconds(30.0))))
				{
					AnnounceMode("原模式退出失败，请查看设备状态。");
					return;
				}
				Device? device3 = selected;
				if (device3 is null || !SameDeviceInterface(device2, device3))
				{
					return;
				}
				device2 = device3;
			}
			if (selected != device2)
			{
				return;
			}
			int value = next switch
			{
				PlayMode.Native => shortcut.NativePulses, 
				PlayMode.Audio => shortcut.AudioPulses, 
				_ => shortcut.DualSensePulses, 
			};
			if (DeviceList.Items.OfType<Device>().Count((Device d) => d.Pid == device2.Pid) <= 1)
			{
				await PlayModeCue(device2, Math.Clamp(value, 0, 5));
			}
			if (!(selected != device2))
			{
				if (next == PlayMode.DualSense)
				{
					DualSenseMode.IsChecked = true;
				}
				else
				{
					AudioMode.IsChecked = true;
				}
				if (next == PlayMode.Native)
				{
					StatusPill.Text = "原生模式";
					StatusLine.Text = "由游戏控制手柄震动。";
					AnnounceMode("已切回普通模式（原生）。");
				}
				else if (next == PlayMode.Audio)
				{
					StartAudio();
				}
				else
				{
					StartDualSense();
				}
			}
		}
		catch (TimeoutException)
		{
			AnnounceMode("原模式仍在退出，完成后可再次切换。");
		}
		catch (Exception ex2) when (((ex2 is IOException || ex2 is UnauthorizedAccessException || ex2 is SecurityException || ex2 is InvalidOperationException) ? 1 : 0) != 0)
		{
			AnnounceMode("切换模式失败。 " + ex2.Message);
		}
		finally
		{
			waitingForRelease = null;
			switchingMode = false;
		}
	}

	private void AnnounceMode(string message)
	{
		if (tray != null)
		{
			tray.ShowBalloonTip(2200, base.Title, message, System.Windows.Forms.ToolTipIcon.None);
		}
	}

	[DllImport("xinput1_4.dll", EntryPoint = "#108")]
	private static extern uint GetPadIdentity(uint reserved, uint slot, uint flags, out PadIdentity identity);

	[DllImport("xinput1_4.dll")]
	private static extern uint XInputSetState(uint slot, ref uint vibration);

	private static bool MatchesPad(uint slot, ushort product)
	{
		if (GetPadIdentity(1u, slot, 0u, out var identity) == 0 && identity.Vendor == 8380)
		{
			return identity.Product == product;
		}
		return false;
	}

	private static async Task PlayModeCue(Device device, int count)
	{
		if (count == 0 || !ushort.TryParse(device.Pid, NumberStyles.HexNumber, null, out var product))
		{
			return;
		}
		try
		{
			uint[] array = (from i in Enumerable.Range(0, 4)
				select (uint)i into slot2
				where MatchesPad(slot2, product)
				select slot2).ToArray();
			if (array.Length != 1)
			{
				return;
			}
			uint slot = array[0];
			uint on = 1073758208u;
			uint off = 0u;
			int pulse = 0;
			while (pulse < count && MatchesPad(slot, product) && XInputSetState(slot, ref on) == 0)
			{
				try
				{
					await Task.Delay(95);
				}
				finally
				{
					if (MatchesPad(slot, product))
					{
						XInputSetState(slot, ref off);
					}
				}
				if (pulse + 1 < count)
				{
					await Task.Delay(85);
				}
				int num = pulse + 1;
				pulse = num;
			}
		}
		catch (EntryPointNotFoundException)
		{
		}
	}
}
