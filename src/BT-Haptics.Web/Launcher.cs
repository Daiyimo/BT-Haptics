// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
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
        LauncherOptions options;
        try { options = LauncherOptions.Parse(args); }
        catch (ArgumentException ex)
        {
            WriteError(ex.Message);
            return 2;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            ReportStartupError(ex.Message, args.Contains("--no-browser") || args.Contains("--startup"));
            return 2;
        }
        if (options.ShowHelp)
        {
            MessageBox.Show(
                "BT-Haptics\n\n双击运行后自动打开本地配置页面。\n\n" +
                "--port <端口>  指定本地端口，默认 18821\n" +
                "--no-browser   启动服务但不打开浏览器\n" +
#if LOCAL_BRIDGE
                "--isolated     启动 DS 会话时临时隔离实体手柄\n" +
                "--cycle-port   配合 --isolated 在会话开始和结束时重连接收器，设备将短暂离线\n" +
#endif
                "--startup      随 Windows 启动并驻留托盘",
                "BT Haptics", MessageBoxButtons.OK, MessageBoxIcon.Information);
            return 0;
        }

#if LOCAL_BRIDGE
        // Driver availability never grants consent to change device visibility.
        // Starting the launcher never starts a virtual controller.
        if (options.LoopbackTool is null)
            options = options with { NativePreview = true };
#endif
        using Mutex instance = new(false, InstanceMutexName, out bool createdNew);
        if (!createdNew)
        {
            RunningInstance? running = LauncherIdentity.Read();
            if (LauncherIdentity.CanShow(running, options.Port, options.Mode))
            {
                if (!options.Startup && !options.NoBrowser)
                {
                    using EventWaitHandle existingShow = OpenShowEvent();
                    existingShow.Set();
                }
                return 0;
            }

            string conflict = LauncherIdentity.ConflictMessage(running, options.Port, options.Mode);
            WriteError(conflict);
            if (!options.Startup && !options.NoBrowser)
                MessageBox.Show(conflict, "BT-Haptics · 已有实例", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return 2;
        }
        using EventWaitHandle show = OpenShowEvent();

        StudioService studio;
        string? recoveryWarning = null;
        try
        {
            if (options.NativePreview && options.LoopbackTool is null)
            {
                var bridge = EngineResources.ExtractBundledBridge();
                // A previous WebUI session may have hidden the pad even on a normal launch.
                if (File.Exists(Path.Combine(AppPaths.ProfileDirectory, "isolation.json")))
                {
                    try { RecoverIsolation(bridge); }
                    catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.ComponentModel.Win32Exception)
                    {
                        recoveryWarning = "上次的手柄隔离尚未恢复。请关闭 HidHide 配置窗口并退出其他桥接程序后重启。";
                    }
                }
                options = options with { LoopbackTool = bridge };
            }
            studio = new StudioService(options.Mode) { StartupWarning = recoveryWarning };
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            ReportStartupError(ex.Message, options.NoBrowser || options.Startup);
            return 1;
        }

        string apiToken = ApiToken.Create();
        string tokenPath = ApiToken.FilePath;
        WebApplication? app = null;

        MemoryMappedFile? identity = null;
        try
        {
            try
            {
                ApiToken.Write(tokenPath, apiToken);
            }
            catch (Exception ex)
            {
                ReportStartupError(
                    $"无法写入本地访问令牌。\n\n{ex.Message}\n\n请检查配置目录 {AppPaths.ProfileDirectory} 的写入权限后重试。",
                    options.NoBrowser || options.Startup);
                return 1;
            }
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
            WebApi.Configure(app, options.Port, apiToken, options.LoopbackTool, options.NativePreview, options.Isolated, options.CyclePort);
            // Keep the tray and its message pump on the entry STA, even when
            // Kestrel starts asynchronously.
            app.StartAsync().GetAwaiter().GetResult();
            string url = $"http://127.0.0.1:{options.Port}/" + (options.LoopbackTool is null || options.NativePreview ? "release/" : "bridge-lab/");
            // The token travels only in the opened URL fragment; the address box and logs show the clean URL.
            string openUrl = ApiToken.OpenUrl(url, apiToken);

            using var desktop = new DesktopLauncher(url, openUrl, studio, options.NoBrowser || options.Startup);
            var registration = ThreadPool.RegisterWaitForSingleObject(show, (_, _) => desktop.RequestOpen(), null, -1, false);
            try
            {
                identity = LauncherIdentity.Publish(options.Port, options.Mode);
                if (!options.Startup && !options.NoBrowser) desktop.RequestOpen();
                Application.Run();
            }
            finally { registration.Unregister(null); }
            return 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            ReportStartupError(
                $"无法启动本地配置服务。\n\n{ex.Message}\n\n可尝试用 --port 指定其他端口。",
                options.NoBrowser || options.Startup);
            return 1;
        }
        finally
        {
            await RunCleanupAsync([
                ("停止活动会话", async () => { if (app is not null) await studio.Session.StopAsync().ConfigureAwait(false); }),
                ("停止本地配置服务", async () => { if (app is not null) await app.StopAsync().ConfigureAwait(false); }),
                ("释放本地配置服务", async () => { if (app is not null) await app.DisposeAsync().ConfigureAwait(false); }),
                ("释放会话资源", async () => { await studio.DisposeAsync().ConfigureAwait(false); }),
                ("释放实例标识", () => { identity?.Dispose(); return Task.CompletedTask; }),
                ("删除本地访问令牌文件", () => { ApiToken.DeleteIfOwned(tokenPath, apiToken); return Task.CompletedTask; }),
            ], WriteError).ConfigureAwait(false);
        }
    }

    // Shutdown must attempt every step even when an earlier one fails, and must never hide the original Run result.
    // The independent guard normally restores on pipe closure. A power loss
    // can leave the physical controller hidden before we can even scan it.
    private static void RecoverIsolation(string bridge)
    {
        using var recovery = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(bridge)
        {
            UseShellExecute = false, CreateNoWindow = true, Arguments = "--recover-pending"
        }) ?? throw new IOException("无法启动手柄恢复工具。");
        if (!recovery.WaitForExit(18000) || recovery.ExitCode != 0)
            throw new IOException("未能恢复上次的手柄隔离。请关闭 HidHide 配置窗口并退出其他桥接程序后重试。");
    }

    internal static async Task RunCleanupAsync(IEnumerable<(string Step, Func<Task> Action)> steps, Action<string> report)
    {
        foreach (var (step, action) in steps)
        {
            try { await action().ConfigureAwait(false); }
            catch (Exception error)
            {
                try { report($"清理失败（{step}）：{error.Message}"); }
                catch (Exception) { }
            }
        }
    }

    private static void ReportStartupError(string message, bool unattended)
    {
        WriteError(message);
        if (!unattended) MessageBox.Show(message, "BT Haptics", MessageBoxButtons.OK, MessageBoxIcon.Error);
    }

    internal static void WriteError(string message)
    {
        try
        {
            using var stderr = new StreamWriter(Console.OpenStandardError(), new System.Text.UTF8Encoding(false), leaveOpen: true);
            stderr.WriteLine(message);
        }
        catch (IOException) { }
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

    internal static Stream OpenIconStream() =>
        typeof(Launcher).Assembly.GetManifestResourceStream("BT-Haptics.Web.tray.ico")
        ?? throw new IOException("程序包缺少托盘图标。");
}

public sealed record LauncherOptions(int Port, bool NoBrowser, bool Startup, bool ShowHelp, string? LoopbackTool = null, bool NativePreview = false, bool Isolated = false, bool CyclePort = false)
{
    internal LaunchMode Mode => CyclePort ? LaunchMode.IsolatedCycle : Isolated ? LaunchMode.Isolated : NativePreview ? LaunchMode.Native
        : LoopbackTool is not null ? LaunchMode.Loopback : LaunchMode.Standard;

    public static LauncherOptions Parse(string[] args)
    {
        RuntimeConfig config = AppPaths.LoadRuntimeConfig();
        int port = config.Port;
        bool noBrowser = false;
        bool startup = false;
        bool help = false;
        string? loopbackTool = null;
        bool nativePreview = false, isolated = false, cycle = false;
        for (int i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--port":
                    if (++i >= args.Length || !int.TryParse(args[i], out int parsed) || parsed is < 1024 or > 65535)
                        throw new ArgumentException("--port 需要 1024 至 65535 之间的整数。");
                    port = parsed;
                    break;
#if LOCAL_BRIDGE
                case "--isolated":
                    if (loopbackTool is not null || isolated) throw new ArgumentException("请选择一种隔离模式。");
                    isolated = nativePreview = true;
                    break;
#endif
                case "--cycle-port":
                    cycle = true;
                    break;
                case "--ds-loopback-preview":
                case "--ds-native-preview":
                case "--ds-isolated-preview":
                    if (loopbackTool is not null || isolated) throw new ArgumentException("请选择一种桥接实验模式。");
                    isolated = args[i] == "--ds-isolated-preview";
                    nativePreview = isolated || args[i] == "--ds-native-preview";
                    if (!EngineResources.BridgeLabEnabled) throw new ArgumentException("公开版不含实验桥接入口。");
                    if (++i >= args.Length) throw new ArgumentException("桥接实验需要桥接 EXE 的绝对路径。");
                    loopbackTool = HapticSession.ValidateBridgeLoopbackPath(args[i]);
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
                default:
                    throw new ArgumentException($"未知启动参数 {args[i]}，请使用 --help 查看可用参数。");
            }
        }
        if (cycle && !isolated) throw new ArgumentException("--cycle-port 需要显式启用隔离。");
        if (startup && (loopbackTool is not null || isolated)) throw new ArgumentException("桥接实验不能设置为开机启动。");
        return new LauncherOptions(port, noBrowser, startup, help, loopbackTool, nativePreview, isolated, cycle);
    }
}
