using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Security;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;

namespace KP70Studio;

public partial class MainWindow : Window
{
	private record AppOptions(string Theme = "red", string CloseAction = "ask", ShortcutOptions? Shortcut = null, Dictionary<string, int>? PlaybackGains = null);

	private bool closing;

	private readonly bool persistProfile;

	private const string RunPath = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

	private const string RunName = "BTHaptics";

	private string theme = "red";

	private Device SelectedDevice => selected ?? throw new InvalidOperationException("未选择手柄。");

	private static string LogDirectory => Path.Combine(ProfileDirectory, "logs");

	private static string OptionsPath => Path.Combine(ProfileDirectory, "app-options.json");

	private void ShowAppSettings(object sender, RoutedEventArgs args)
	{
		bool flag = AppSettingsPage.Visibility != Visibility.Visible;
		if (!flag)
		{
			EndPadRecording();
		}
		AppSettingsPage.Visibility = ((!flag) ? Visibility.Collapsed : Visibility.Visible);
		DevicePage.Visibility = ((flag || TuningDevice is not null) ? Visibility.Collapsed : Visibility.Visible);
		ScrollViewer settingsPage = SettingsPage;
		Visibility visibility = (SettingsFooter.Visibility = ((flag || TuningDevice is null) ? Visibility.Collapsed : Visibility.Visible));
		settingsPage.Visibility = visibility;
		System.Windows.Controls.ComboBox closePicker = ClosePicker;
		string text = closeAction;
		int selectedIndex = ((text == "tray") ? 1 : ((text == "exit") ? 2 : 0));
		closePicker.SelectedIndex = selectedIndex;
		RefreshDriverButton();
		if (!flag && TuningDevice is not null)
		{
			RefreshMode();
		}
	}

	private void ShowDeviceWorkspace(object sender, RoutedEventArgs args)
	{
		if (AppSettingsPage.Visibility == Visibility.Visible)
		{
			ShowAppSettings(sender, args);
		}
	}

	private void CloseActionChanged(object sender, SelectionChangedEventArgs args)
	{
		if (base.IsLoaded)
		{
			SetCloseAction(ClosePicker.SelectedIndex switch
			{
				1 => "tray", 
				2 => "exit", 
				_ => "ask", 
			});
		}
	}

	[DllImport("dwmapi.dll")]
	private static extern int DwmSetWindowAttribute(nint window, int attribute, ref int value, int size);

	public MainWindow(bool persistProfile)
	{
		this.persistProfile = persistProfile;
		InitializeComponent();
		LoadHeroArtwork();
		LoadAppOptions();
		InitializeDualSense();
		InitializeShortcuts();
		if (persistProfile)
		{
			FitStartupWindow();
			base.Loaded += async delegate
			{
				await ScanDevices();
			};
		}
		base.SourceInitialized += delegate
		{
			int value = 1;
			nint handle = new WindowInteropHelper(this).Handle;
			DwmSetWindowAttribute(handle, 20, ref value, 4);
			AttachShortcut(handle);
		};
		base.Closing += OnClosing;
		base.Closed += delegate
		{
			RemoveShortcut();
			padShortcutTimer?.Stop();
			tray?.Dispose();
			tray = null;
		};
		if (persistProfile)
		{
			SetupTray();
		}
	}

	private void LoadHeroArtwork()
	{
		try
		{
			var resource = System.Windows.Application.GetResourceStream(new Uri("Visuals/signal-ribbon.png", UriKind.Relative));
			if (resource is null)
			{
				return;
			}
			using Stream stream = resource.Stream;
			var bitmap = new BitmapImage();
			bitmap.BeginInit();
			bitmap.CacheOption = BitmapCacheOption.OnLoad;
			bitmap.StreamSource = stream;
			bitmap.EndInit();
			bitmap.Freeze();
			HeroArtwork.Background = new ImageBrush(bitmap) { Stretch = Stretch.UniformToFill };
		}
		catch (IOException)
		{
			// The XAML background remains available when the artwork cannot load.
		}
	}

	private void AdjustWorkspace(object sender, SizeChangedEventArgs args)
	{
		if (NavigationColumn is null)
		{
			return;
		}
		bool compact = args.NewSize.Width < 1010;
		var captionVisibility = compact ? Visibility.Collapsed : Visibility.Visible;
		NavigationColumn.Width = new GridLength(compact ? 72 : 168);
		BrandBlock.Margin = new Thickness(compact ? 4 : 8, 0, 0, 29);
		BrandCaption.Visibility = captionVisibility;
		DevicesCaption.Visibility = captionVisibility;
		SettingsCaption.Visibility = captionVisibility;
		LogsCaption.Visibility = captionVisibility;
	}

	private void AdjustAudioOutputs(object sender, SizeChangedEventArgs args) =>
		FitAudioOutputs(args.NewSize.Width);

	private void FitAudioOutputs(double width)
	{
		int cardCount = 1;
		if (TriggerCard.Visibility == Visibility.Visible)
		{
			cardCount++;
		}
		if (ShoulderCard.Visibility == Visibility.Visible)
		{
			cardCount++;
		}
		int columns = width >= 850 ? 3 : width >= 575 ? 2 : 1;
		OutputCards.Columns = Math.Min(cardCount, columns);
	}

	private void AdjustSettingsWorkspace(object sender, SizeChangedEventArgs args) =>
		ReflowSidebar((Grid)sender, SettingsSidebar, args.NewSize.Width < 650, new GridLength(1, GridUnitType.Star), 16);

	private static void ReflowSidebar(Grid grid, FrameworkElement sidebar, bool stacked, GridLength width, double gutter)
	{
		Grid.SetRow(sidebar, stacked ? 1 : 0);
		Grid.SetColumn(sidebar, stacked ? 0 : 2);
		grid.ColumnDefinitions[1].Width = new GridLength(stacked ? 0 : gutter);
		grid.ColumnDefinitions[2].Width = stacked ? new GridLength(0) : width;
		sidebar.Margin = new Thickness(0, stacked ? 12 : 0, 0, 0);
	}

	private void FitStartupWindow()
	{
		Rect workArea = SystemParameters.WorkArea;
		double val = Math.Max(1.0, workArea.Width - 24.0);
		double val2 = Math.Max(1.0, workArea.Height - 24.0);
		base.MinWidth = Math.Min(base.MinWidth, val);
		base.MinHeight = Math.Min(base.MinHeight, val2);
		base.Width = Math.Min(base.Width, val);
		base.Height = Math.Min(base.Height, val2);
		base.WindowStartupLocation = WindowStartupLocation.Manual;
		base.Left = workArea.Left + (workArea.Width - base.Width) / 2.0;
		base.Top = workArea.Top + (workArea.Height - base.Height) / 2.0;
	}

	private void ChangeStartup(object sender, RoutedEventArgs args)
	{
		if (loadingShortcut || !base.IsInitialized || !persistProfile)
		{
			return;
		}
		bool valueOrDefault = StartAtLogin.IsChecked == true;
		try
		{
			using RegistryKey registryKey = Registry.CurrentUser.CreateSubKey("Software\\Microsoft\\Windows\\CurrentVersion\\Run") ?? throw new IOException();
			if (valueOrDefault)
			{
				string text = "\"" + Environment.ProcessPath + "\" --startup";
				if (Environment.ProcessPath == null || text.Length > 260)
				{
					throw new IOException();
				}
				registryKey.SetValue("BTHaptics", text);
			}
			else
			{
				registryKey.DeleteValue("BTHaptics", throwOnMissingValue: false);
			}
			StartupStatus.Text = "";
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or SecurityException)
		{
			loadingShortcut = true;
			StartAtLogin.IsChecked = !valueOrDefault;
			loadingShortcut = false;
			StartupStatus.Text = "无法修改 Windows 启动项。";
		}
	}

	private void LoadAppOptions()
	{
		AppOptions? appOptions = (persistProfile ? ReadJson<AppOptions>(OptionsPath) : null);
		closeAction = appOptions?.CloseAction is "tray" or "exit" ? appOptions.CloseAction : "ask";
		shortcut = appOptions?.Shortcut ?? new ShortcutOptions();
		Dictionary<string, int>? dictionary = appOptions?.PlaybackGains;
		if (dictionary != null)
		{
			foreach (KeyValuePair<string, int> item in dictionary)
			{
				playbackGains[item.Key] = Math.Clamp(item.Value, -24, 24);
			}
		}
		SelectTheme(appOptions?.Theme ?? "red");
	}

	internal void SelectTheme(string name)
	{
		ThemePicker.SelectedIndex = name switch
		{
			"dark" => 1,
			"light" => 2,
			_ => 0
		};
	}

	private void SaveAppOptions()
	{
		if (!persistProfile)
		{
			return;
		}
		try
		{
			StoreJson(OptionsPath, new AppOptions(theme, closeAction, shortcut, playbackGains));
		}
		catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
		{
			System.Windows.MessageBox.Show(this, "保存设置失败。", "设置");
		}
	}

	private void ThemeChanged(object sender, SelectionChangedEventArgs args)
	{
		if (ThemePicker.SelectedItem is ComboBoxItem { Tag: string tag })
		{
			theme = tag;
			Palette.Apply(tag);
			InputHistory.InvalidateVisual();
			if (base.IsLoaded)
			{
				SaveAppOptions();
			}
		}
	}

}
