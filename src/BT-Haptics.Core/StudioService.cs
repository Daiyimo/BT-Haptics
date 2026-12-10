using Microsoft.Win32;
using System.Security;

namespace KP70Studio.Core;

public sealed class StudioService
{
    private readonly EngineResources resources;
    private readonly DeviceScanner scanner;
    private readonly ProfileStore profiles = new();
    private readonly DriverManager drivers;
    private readonly HapticSession session;
    private readonly object optionsGate = new();
    private IReadOnlyList<DeviceInfo> devices = Array.Empty<DeviceInfo>();

    public StudioService()
    {
        resources = EngineResources.Initialize();
        scanner = new DeviceScanner(resources.EnginePath);
        drivers = new DriverManager(resources);
        session = new HapticSession(resources, profiles);
    }

    public EngineResources Resources => resources;
    public ProfileStore Profiles => profiles;
    public DriverManager Drivers => drivers;
    public HapticSession Session => session;

    public async Task<IReadOnlyList<DeviceInfo>> ScanDevicesAsync(CancellationToken cancellationToken = default)
    {
        devices = await scanner.ScanAsync(cancellationToken);
        return devices;
    }

    public IReadOnlyList<DeviceInfo> GetCachedDevices() => devices;

    public DeviceInfo RequireDevice(string pid)
    {
        DeviceInfo? device = devices.FirstOrDefault(item => string.Equals(item.Pid, pid, StringComparison.OrdinalIgnoreCase));
        if (device is not null) return device;
        string normalized = pid.ToUpperInvariant();
        if (normalized.Length != 4 || !normalized.All(Uri.IsHexDigit))
            throw new ArgumentException("设备 PID 无效。", nameof(pid));
        throw new KeyNotFoundException("未找到该设备，请刷新设备列表。");
    }

    public Profile GetProfile(string pid) => profiles.LoadProfile(RequireDevice(pid));

    public Profile SaveProfile(string pid, Profile profile, string? expectedTag = null)
    {
        DeviceInfo device = RequireDevice(pid);
        Profile normalized = profile.Normalized(device);
        Action? validate = expectedTag is null ? null : () => RequireCurrentVersion(expectedTag, profiles.LoadProfile(device));
        if (!session.UpdateProfile(pid, normalized, () => profiles.SaveProfile(device, normalized), validate))
            throw new TimeoutException("运行中的引擎设置写入超时，配置未保存。");
        return normalized;
    }

    public List<NamedPreset> GetPresets(string pid) => profiles.LoadPresets(RequireDevice(pid));

    public List<NamedPreset> SavePresets(string pid, List<NamedPreset> presets) =>
        profiles.SavePresets(RequireDevice(pid), presets);

    public List<NamedPreset>? SavePresets(string pid, List<NamedPreset> presets, string expectedTag) =>
        profiles.SavePresets(RequireDevice(pid), presets, expectedTag);

    public PresetImportResult ImportPresets(string pid, string json) => profiles.ImportPresets(RequireDevice(pid), json);

    public DualSenseProfile GetDualSense(string pid) => profiles.LoadDualSense(RequireDevice(pid));

    public DualSenseProfile SaveDualSense(string pid, DualSenseProfile profile, string? expectedTag = null)
    {
        DeviceInfo device = RequireDevice(pid);
        DualSenseProfile normalized = ProfileStore.NormalizeDualSense(profile);
        session.UpdateDualSense(pid, normalized, () =>
        {
            if (expectedTag is not null) RequireCurrentVersion(expectedTag, profiles.LoadDualSense(device));
            profiles.SaveDualSense(device, normalized);
        });
        return normalized;
    }

    private static void RequireCurrentVersion<T>(string expectedTag, T current)
    {
        if (!string.Equals(expectedTag, ProfileStore.GetETag(current), StringComparison.Ordinal))
            throw new ConfigurationConflictException();
    }

    public async Task StartSessionAsync(string pid, string mode, string? deviceId = null)
    {
        if (mode is not ("audio" or "dualsense")) throw new ArgumentException("运行模式无效。", nameof(mode));
        DeviceInfo device = ResolveSessionDevice(devices, pid, deviceId);
        if (mode == "dualsense" && !device.ForceTriggers)
            throw new InvalidOperationException("当前设备不支持 DualSense 兼容。");
        await session.StartAsync(device, mode);
    }

    internal static DeviceInfo ResolveSessionDevice(IReadOnlyList<DeviceInfo> available, string pid, string? deviceId)
    {
        DeviceInfo[] matches = available.Where(item => string.Equals(item.Pid, pid, StringComparison.OrdinalIgnoreCase)).ToArray();
        if (deviceId is not null)
            return matches.FirstOrDefault(item => string.Equals(item.Id, deviceId, StringComparison.Ordinal))
                ?? throw new KeyNotFoundException("所选手柄已断开，请刷新设备列表。");
        if (matches.Length > 1)
            throw new InvalidOperationException("有多台同型号手柄，请在设备列表指定一台。");
        return matches.FirstOrDefault() ?? throw new KeyNotFoundException("未找到该手柄，请刷新设备列表。");
    }

    public Task StopSessionAsync(Guid? sessionId = null) => session.StopAsync(sessionId);

    public bool TryBeginShutdown() => session.TryBeginShutdown(drivers.TryBeginShutdown);

    public RuntimeStatus GetRuntimeStatus(int port)
    {
        SessionStatus sessionStatus = session.GetStatus();
        return new RuntimeStatus(
            GetVersion(),
            port,
            AppPaths.ProfileDirectory,
            AppPaths.LogDirectory,
            session.SelectedDevicePid,
            sessionStatus,
            drivers.GetStatus());
    }

    public AppOptions GetOptions()
    {
        lock (optionsGate)
        {
            AppOptions options = profiles.LoadOptions();
            return options with { StartAtLogin = GetStartAtLogin(), PlaybackGains = session.GetPlaybackGains() };
        }
    }

    public void SaveOptions(AppOptions options)
    {
        lock (optionsGate)
        {
            options = options with
            {
                Theme = options.Theme is "dark" or "light" ? options.Theme : "red",
                CloseAction = options.CloseAction is "tray" or "exit" ? options.CloseAction : "ask",
                PlaybackGains = session.GetPlaybackGains()
            };
            profiles.SaveOptions(options);
            SetStartAtLogin(options.StartAtLogin);
        }
    }

    public void SetPlaybackGain(int value, Guid? playbackRevision = null)
    {
        lock (optionsGate)
        {
            if (!session.SetPlaybackGain(value, playbackRevision, () =>
                profiles.SaveOptions(profiles.LoadOptions() with { PlaybackGains = session.GetPlaybackGains() })))
                throw new InvalidOperationException("当前没有可调节的播放设备，或会话正在停止。");
        }
    }

    public bool GetStartAtLogin()
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.OpenSubKey(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Run");
            return key?.GetValue("BTHaptics") is string;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or SecurityException)
        {
            return false;
        }
    }

    public void SetStartAtLogin(bool enabled)
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.CreateSubKey(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Run")
                ?? throw new IOException("无法打开 Windows 启动项。");
            if (!enabled)
            {
                key.DeleteValue("BTHaptics", throwOnMissingValue: false);
                return;
            }
            string executable = Environment.ProcessPath ?? throw new IOException("找不到程序路径。");
            string command = $"\"{executable}\" --startup";
            if (command.Length > 260) throw new IOException("启动项路径过长。");
            key.SetValue("BTHaptics", command);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or SecurityException)
        {
            throw new InvalidOperationException("无法修改 Windows 启动项。", ex);
        }
    }

    private static string GetVersion() =>
        typeof(StudioService).Assembly.GetName().Version?.ToString() ?? "0.1.0";
}
