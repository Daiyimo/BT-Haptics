using System;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace KP70Studio;

public class App : Application
{
	private Mutex? workshopInstance;

	private EventWaitHandle? showRequest;

	private RegisteredWaitHandle? showRegistration;

	public static string? EnginePath { get; private set; }

	public static string? RustEnginePath { get; private set; }

	private static string EnsureEngine(string resource = "KP70HapticsEngine.exe", string group = "engines", string? directory = null)
	{
		using Stream stream = typeof(App).Assembly.GetManifestResourceStream(resource) ?? throw new IOException("程序包缺少触觉引擎。");
		byte[] hash = SHA256.HashData(stream);
		stream.Position = 0L;
		string text = directory ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "BT-Haptics", group, Convert.ToHexString(hash));
		string target = Path.Combine(text, resource);
		Directory.CreateDirectory(text);
		if (!Matches())
		{
			string text2 = Path.Combine(text, Guid.NewGuid().ToString("N") + ".tmp");
			try
			{
				using (FileStream destination = File.Create(text2))
				{
					stream.CopyTo(destination);
				}
				try
				{
					File.Move(text2, target, overwrite: true);
				}
				catch (IOException) when (Matches())
				{
				}
			}
			finally
			{
				File.Delete(text2);
			}
		}
		return target;
		bool Matches()
		{
			if (!File.Exists(target))
			{
				return false;
			}
			using FileStream source = File.Open(target, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
			return SHA256.HashData(source).AsSpan().SequenceEqual(hash);
		}
	}

	public static string EnsureBridge(bool includeAudio = false)
	{
		string text = EnsureEngine("KunpengBridge.exe", "bridges");
		string directoryName = Path.GetDirectoryName(text)!;
		EnsureEngine("libVIIPER.dll", "bridges", directoryName);
		if (includeAudio)
		{
			EnsureEngine("silero_vad.onnx", "engines", directoryName);
			EnsureEngine("onnxruntime.dll", "engines", directoryName);
		}
		return text;
	}

	protected override void OnStartup(StartupEventArgs e)
	{
		base.OnStartup(e);
		if (e.Args.Length >= 2 && e.Args[0] == "--preview")
		{
			base.DispatcherUnhandledException += delegate(object _, DispatcherUnhandledExceptionEventArgs args)
			{
				File.WriteAllText(e.Args[1] + ".log", args.Exception.ToString());
				args.Handled = true;
				Shutdown(1);
			};
		}
		Palette.Apply("red");
		Resources.MergedDictionaries.Add(new ResourceDictionary
		{
			Source = new Uri("StudioStyles.xaml", UriKind.Relative)
		});
		int num = e.Args.Length;
		bool flag = num >= 2 && num <= 5 && e.Args[0] == "--preview";
		bool flag2 = e.Args.Contains("--startup");
		if (!flag)
		{
			showRequest = new EventWaitHandle(initialState: false, EventResetMode.AutoReset, "Local\\BTHaptics.Show");
			workshopInstance = new Mutex(initiallyOwned: false, "Local\\BTHaptics.Instance", out var createdNew);
			if (!createdNew)
			{
				if (!flag2)
				{
					showRequest.Set();
				}
				Shutdown();
				return;
			}
			try
			{
				EnginePath = EnsureEngine();
				RustEnginePath = EnsureEngine("bt-haptics-engine.exe", "rust-engine");
			}
			catch (Exception ex) when (((ex is IOException || ex is UnauthorizedAccessException) ? 1 : 0) != 0)
			{
				MessageBox.Show(ex.Message, "BT Haptics", MessageBoxButton.OK, MessageBoxImage.Hand);
				Shutdown(1);
				return;
			}
			try
			{
				string directoryName = Path.GetDirectoryName(EnginePath)!;
				EnsureEngine("silero_vad.onnx", "engines", directoryName);
				EnsureEngine("onnxruntime.dll", "engines", directoryName);
				EnsureEngine("ONNX-Runtime-LICENSE.txt", "engines", directoryName);
				EnsureEngine("Silero-VAD-LICENSE.txt", "engines", directoryName);
			}
			catch (Exception ex2) when (((ex2 is IOException || ex2 is UnauthorizedAccessException) ? 1 : 0) != 0)
			{
			}
		}
		MainWindow window = new MainWindow(!flag);
		if (flag)
		{
			string page = ((e.Args.Length >= 3) ? e.Args[2] : "devices");
			if (e.Args.Length >= 4)
			{
				window.SelectTheme(e.Args[3]);
			}
			window.PreviewDevice(page switch
			{
				"tuning" => "70",
				"demo-tuning" => "demo",
				"shortcuts" => "appsettings",
				_ => page
			});
			Window surfaceWindow = page is "tuning" or "demo-tuning" ? window.CreateTuningWindow() : window;
			if (num == 5 && int.TryParse(e.Args[4], out int previewWidth))
			{
				surfaceWindow.Width = Math.Clamp(previewWidth, surfaceWindow.MinWidth, 1920);
			}
			surfaceWindow.WindowStartupLocation = WindowStartupLocation.Manual;
			surfaceWindow.ShowActivated = false;
			surfaceWindow.ShowInTaskbar = false;
			surfaceWindow.Left = -12000.0;
			surfaceWindow.Top = 0.0;
			surfaceWindow.Show();
			base.Dispatcher.BeginInvoke(DispatcherPriority.ApplicationIdle, (Action)delegate
			{
				if (page == "shortcuts" && window.FindName("AppSettingsPage") is ScrollViewer scrollViewer)
				{
					scrollViewer.ScrollToEnd();
					scrollViewer.UpdateLayout();
				}
				if (surfaceWindow.Content is FrameworkElement frameworkElement)
				{
					RenderTargetBitmap renderTargetBitmap = new RenderTargetBitmap((int)Math.Ceiling(frameworkElement.ActualWidth), (int)Math.Ceiling(frameworkElement.ActualHeight), 96.0, 96.0, PixelFormats.Pbgra32);
					renderTargetBitmap.Render(frameworkElement);
					PngBitmapEncoder pngBitmapEncoder = new PngBitmapEncoder
					{
						Frames = { BitmapFrame.Create(renderTargetBitmap) }
					};
					using FileStream stream = File.Create(e.Args[1]);
					pngBitmapEncoder.Save(stream);
				}
				Shutdown();
			});
		}
		else
		{
			showRegistration = ThreadPool.RegisterWaitForSingleObject(showRequest!, delegate
			{
				base.Dispatcher.BeginInvoke(new Action(window.RestoreFromTray));
			}, null, -1, executeOnlyOnce: false);
			if (flag2)
			{
				window.ShowActivated = false;
			}
			window.Show();
			if (flag2)
			{
				window.Hide();
			}
		}
	}

	protected override void OnExit(ExitEventArgs e)
	{
		showRegistration?.Unregister(null);
		showRequest?.Dispose();
		workshopInstance?.Dispose();
		base.OnExit(e);
	}

	[STAThread]
	public static void Main()
	{
		new App().Run();
	}
}
