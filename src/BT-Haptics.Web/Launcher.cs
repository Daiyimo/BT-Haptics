using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Windows.Forms;
using KP70Studio.Core;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;

namespace KP70Studio.Web;

public static class Launcher
{
    private const string InstanceMutexName = "Local\\BTHaptics.Web.Instance";
    private const string ShowEventName = "Local\\BTHaptics.Web.Show";

    public static async Task<int> Run(string[] args)
    {
        Application.SetHighDpiMode(HighDpiMode.SystemAware);
        LauncherOptions options = LauncherOptions.Parse(args);
        if (options.ShowHelp)
        {
            MessageBox.Show(
                "BT-Haptics\n\n双击运行后自动打开本地配置页面。\n\n" +
                "--port <端口>  指定本地端口，默认 18821\n" +
                "--no-browser   启动服务但不打开浏览器\n" +
                "--startup      随 Windows 启动并驻留托盘",
                "BT Haptics", MessageBoxButtons.OK, MessageBoxIcon.Information);
            return 0;
        }

        using Mutex instance = new(false, InstanceMutexName, out bool createdNew);
        if (!createdNew)
        {
            RunningInstance? running = LauncherIdentity.Read();
            if (LauncherIdentity.CanShow(running, options.Port))
            {
                if (!options.Startup && !options.NoBrowser)
                {
                    using EventWaitHandle existingShow = OpenShowEvent();
                    existingShow.Set();
                }
                return 0;
            }

            string conflict = LauncherIdentity.ConflictMessage(running, options.Port);
            try
            {
                using var stderr = new StreamWriter(Console.OpenStandardError(),
                    new System.Text.UTF8Encoding(false), leaveOpen: true);
                stderr.WriteLine(conflict);
            }
            catch (IOException) { /* A closed redirected stream must not suppress the GUI warning. */ }
            if (!options.Startup && !options.NoBrowser)
                MessageBox.Show(conflict, "BT-Haptics · 已有实例", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return 2;
        }
        using EventWaitHandle show = OpenShowEvent();

        StudioService studio;
        try
        {
            studio = new StudioService();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            MessageBox.Show(ex.Message, "BT Haptics", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }

        WebApplication? app = null;
        NotifyIcon? tray = null;
        RegisteredWaitHandle? showRegistration = null;
        MemoryMappedFile? identity = null;
        try
        {
            WebApplicationBuilder builder = WebApplication.CreateBuilder(new WebApplicationOptions
            {
                Args = [],
                ContentRootPath = AppContext.BaseDirectory
            });
            builder.Logging.ClearProviders();
            builder.WebHost.UseUrls($"http://127.0.0.1:{options.Port}");
            builder.Services.AddSingleton(studio);
            builder.Services.ConfigureHttpJsonOptions(json =>
            {
                json.SerializerOptions.PropertyNamingPolicy = System.Text.Json.JsonNamingPolicy.CamelCase;
                json.SerializerOptions.PropertyNameCaseInsensitive = true;
            });
            app = builder.Build();
            WebApi.Configure(app, options.Port);
            await app.StartAsync();
            string url = $"http://127.0.0.1:{options.Port}/release/";

            showRegistration = ThreadPool.RegisterWaitForSingleObject(show, static (state, _) =>
            {
                OpenBrowser((string)state!);
            }, url, -1, executeOnlyOnce: false);

            tray = CreateTray(url, studio);
            identity = LauncherIdentity.Publish(options.Port);
            ApplicationContext context = new();
            context.ThreadExit += (_, _) =>
            {
                showRegistration?.Unregister(null);
                tray?.Dispose();
                tray = null;
            };
            if (!options.Startup && !options.NoBrowser) OpenBrowser(url);
            Application.Run(context);
            return 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            MessageBox.Show(
                $"无法启动本地配置服务。\n\n{ex.Message}\n\n可尝试用 --port 指定其他端口。",
                "BT Haptics", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
        finally
        {
            identity?.Dispose();
            if (app is not null)
            {
                await studio.Session.StopAsync();
                await app.StopAsync();
                await app.DisposeAsync();
            }
            tray?.Dispose();
            showRegistration?.Unregister(null);
            await studio.DisposeAsync();
        }
    }

    private static EventWaitHandle OpenShowEvent()
    {
        for (int attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                return EventWaitHandle.OpenExisting(ShowEventName);
            }
            catch (WaitHandleCannotBeOpenedException)
            {
                try
                {
                    return new EventWaitHandle(false, EventResetMode.AutoReset, ShowEventName);
                }
                catch (WaitHandleCannotBeOpenedException)
                {
                    // 另一个实例可能刚好在打开检查和创建之间生成了事件。
                }
            }
        }
        return EventWaitHandle.OpenExisting(ShowEventName);
    }

    private static NotifyIcon CreateTray(string url, StudioService studio)
    {
        using Stream stream = typeof(Launcher).Assembly.GetManifestResourceStream("BT-Haptics.Web.tray.ico")
            ?? throw new IOException("程序包缺少托盘图标。");
        Icon icon = new(stream);
        TrayMenu menu = new(icon, () => OpenBrowser(url), () =>
        {
            if (studio.TryBeginShutdown()) Application.ExitThread();
            else MessageBox.Show("请等待驱动操作完成。若 DualSense 兼容正在运行，请先在配置页停止会话，再等待实体手柄恢复。",
                "BT Haptics", MessageBoxButtons.OK, MessageBoxIcon.Information);
        });
        NotifyIcon tray = new()
        {
            Icon = icon,
            ContextMenuStrip = menu,
            Visible = true,
            Text = $"BT-Haptics {LauncherIdentity.Version} · 本地配置服务"
        };
        tray.DoubleClick += (_, _) => OpenBrowser(url);
        tray.Disposed += (_, _) =>
        {
            menu.Dispose();
            icon.Dispose();
        };
        return tray;
    }

    private static void OpenBrowser(string url)
    {
        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true })?.Dispose();
        }
        catch (Exception ex) when (ex is Win32Exception or InvalidOperationException)
        {
        }
    }
}

public sealed record LauncherOptions(int Port, bool NoBrowser, bool Startup, bool ShowHelp)
{
    public static LauncherOptions Parse(string[] args)
    {
        RuntimeConfig config = AppPaths.LoadRuntimeConfig();
        int port = config.Port;
        bool noBrowser = false;
        bool startup = false;
        bool help = false;
        for (int i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--port" when i + 1 < args.Length && int.TryParse(args[++i], out int parsed) && parsed is >= 1024 and <= 65535:
                    port = parsed;
                    break;
                case "--no-browser":
                    noBrowser = true;
                    break;
                case "--startup":
                    startup = true;
                    break;
                case "--help" or "-h":
                    help = true;
                    break;
            }
        }
        return new LauncherOptions(port, noBrowser, startup, help);
    }
}
