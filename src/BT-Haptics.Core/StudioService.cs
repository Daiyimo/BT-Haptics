// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Runtime.ExceptionServices;
using System.Text;
using Microsoft.Win32;
using System.Security;

namespace KP70Studio.Core;

public sealed class StudioService : IAsyncDisposable
{
    private readonly EngineResources resources;
    private readonly ProfileStore profiles = new();
    private readonly DriverManager drivers;
    private readonly HapticSession session;
    private readonly InputReportMonitor inputReports;
    private readonly object optionsGate = new();
    private readonly SemaphoreSlim sessionStart = new(1, 1);
    private readonly SemaphoreSlim scanGate = new(1, 1);
    private int disposed;
    private volatile IReadOnlyList<DeviceInfo> devices = Array.Empty<DeviceInfo>();

    public StudioService(LaunchMode mode = LaunchMode.Standard)
    {
        resources = EngineResources.Initialize();
        drivers = new DriverManager(mode);
        session = new HapticSession(resources, profiles);
        inputReports = new InputReportMonitor();
    }

    // Test seam that skips extracting the bundled engine and driver probe.
    internal StudioService(HapticSession session, InputReportMonitor inputReports)
    {
        resources = new EngineResources();
        drivers = new DriverManager();
        this.session = session;
        this.inputReports = inputReports;
    }

    public string? StartupWarning { get; init; }
    public EngineResources Resources => resources;
    public ProfileStore Profiles => profiles;
    public DriverManager Drivers => drivers;
    public HapticSession Session => session;

    public async Task<IReadOnlyList<DeviceInfo>> ScanDevicesAsync(CancellationToken cancellationToken = default) =>
        (await InspectDevicesAsync(cancellationToken)).Devices;

    private async Task<IReadOnlyList<DeviceInfo>> ScanForOutputAsync()
    {
        var scan = await InspectDevicesAsync(CancellationToken.None);
        if (scan.Issue is not null) throw new InvalidOperationException(scan.Issue);
        return scan.Devices;
    }

    public async Task<DeviceScan> InspectDevicesAsync(CancellationToken cancellationToken, bool forDisplay = false)
    {
        await scanGate.WaitAsync(cancellationToken);
        try
        {
            var scan = await DeviceScanner.InspectAsync(cancellationToken, forDisplay);
            devices = PreserveActiveDevice(scan.Devices, session.ActiveDevice);
            inputReports.Observe(devices);
            return new(devices, devices.Count == 0 ? scan.Issue : null);
        }
        finally { scanGate.Release(); }
    }

    internal static IReadOnlyList<DeviceInfo> PreserveActiveDevice(IReadOnlyList<DeviceInfo> detected, DeviceInfo? active)
    {
        if (active is null || detected.Any(item => item.Id == active.Id)) return detected;
        return [..detected, active with { SessionAttached = true }];
    }

    public IReadOnlyList<DeviceInfo> GetCachedDevices() => devices;

    public Task<string?> GetDefaultPlaybackNameAsync(CancellationToken token) => ReadAudioProbeAsync("--default-playback", token);

    // Enumerate render formats only. No endpoint selection or PCM capture.
    public async Task<IReadOnlyList<RenderFormat>> GetRenderFormatsAsync(CancellationToken token)
    {
        string output = await ReadAudioProbeAsync("--list-render-formats", token)
            ?? throw new IOException("无法读取 Windows 播放设备格式，请稍后重试。");
        return ParseRenderFormats(output);
    }

    internal static IReadOnlyList<RenderFormat> ParseRenderFormats(string output)
    {
        using var reader = new StringReader(output);
        if (reader.ReadLine() != "ENDPOINT\tCHANNELS\tRATE_HZ\tMASK\tNAME")
            throw new InvalidDataException("音频引擎返回了无法识别的设备列表。");
        List<RenderFormat> formats = [];
        while (reader.ReadLine() is { } line)
        {
            var fields = line.Split('\t', 5);
            if (fields.Length < 4 || string.IsNullOrWhiteSpace(fields[0]))
                throw new InvalidDataException("播放设备格式信息不完整。");
            string name = fields.Length == 5 && !string.IsNullOrWhiteSpace(fields[4]) ? fields[4] : "未命名播放设备";
            formats.Add(int.TryParse(fields[1], out int channels) && channels > 0
                && int.TryParse(fields[2], out int rate) && rate > 0
                ? new RenderFormat(name, channels, rate)
                : new RenderFormat(name, null, null));
        }
        return formats;
    }

    public async Task<IReadOnlyList<AudioProcess>> GetAudioProcessesAsync(CancellationToken token)
    {
        if (!OperatingSystem.IsWindowsVersionAtLeast(10, 0, 20348))
            throw new InvalidOperationException("游戏进程音频采集需要支持进程环回的 Windows 版本。");
        string output = await ReadAudioProbeAsync("--audio-processes", token)
            ?? throw new IOException("无法读取 Windows 音频进程，请重新扫描。");
        List<AudioProcess> sources = [];
        foreach (string line in output.Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries))
        {
            string[] fields = line.Split('\t', 3);
            if (fields.Length == 3 && uint.TryParse(fields[1], out uint pid))
                sources.Add(new AudioProcess(fields[0], pid, fields[2]));
        }
        return sources.OrderBy(source => source.Name, StringComparer.OrdinalIgnoreCase).ThenBy(source => source.Pid).ToArray();
    }

    public async Task<int[][]> PreviewAsync(PreviewRequest request, CancellationToken token)
    {
        if (request.Profile is null || request.Signal is not ("impact" or "bass" or "background" or "burst" or "ramp" or "release"))
            throw new ArgumentException("请选择支持的自适应预览信号。");
        if (!await sessionStart.WaitAsync(0, token)) throw new InvalidOperationException("请等待设备操作结束。");
        try
        {
            if (session.HasWorker) throw new InvalidOperationException("请先停止当前会话。");
            string? json = await ReadAudioProbeAsync("--preview " + request.Signal, token,
                HapticSession.PreviewSettings(request.Profile, request.Profile is { BlendEnabled: true, AudioResponse: "rhythm" } ? "rhythm" : "adaptive"));
            if (json is null || System.Text.Json.JsonSerializer.Deserialize<int[][]>(json) is not { Length: 220 } frames
                || frames.Any(row => row is not { Length: 6 } || row.Any(x => x is < 0 or > 100)))
                throw new InvalidOperationException("引擎预览未完成，请重试。");
            return frames;
        }
        finally { sessionStart.Release(); }
    }

    public async Task<string> ReplayAsync(ReplayRequest request, CancellationToken token)
    {
        if (request.Profile is not { AudioResponse: "adaptive" or "rhythm" } profile
            || request.Pcm is not { Length: > 0 and <= 3072000 } pcm || pcm.Length % 8 != 0)
            throw new ArgumentException("请选择不超过 8 秒的音频。");
        if (!await sessionStart.WaitAsync(0, token)) throw new InvalidOperationException("请等待设备操作结束。");
        try
        {
            if (session.HasWorker) throw new InvalidOperationException("请先停止当前会话。");
            var csv = await ReadAudioProbeAsync("--replay " + profile.AudioResponse, token,
                [.. HapticSession.PreviewSettings(profile, profile.AudioResponse), .. pcm]);
            if (csv?.StartsWith("ms,lb,rb,", StringComparison.Ordinal) != true)
                throw new InvalidOperationException("引擎回放未完成，请重试。");
            return csv;
        }
        finally { sessionStart.Release(); }
    }

    private async Task<string?> ReadAudioProbeAsync(string command, CancellationToken token, byte[]? input = null)
    {
        using var process = new Process
        {
            StartInfo = new ProcessStartInfo(resources.RustEnginePath)
            {
                Arguments = command,
                RedirectStandardInput = input is not null,
                CreateNoWindow = true,
                UseShellExecute = false,
                RedirectStandardOutput = true,
                StandardOutputEncoding = Encoding.UTF8
            }
        };
        token.ThrowIfCancellationRequested();
        if (!process.Start()) return null;
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
        timeout.CancelAfter(TimeSpan.FromSeconds(command.StartsWith("--replay ", StringComparison.Ordinal) ? 6 : 2));
        Task<string> output = process.StandardOutput.ReadToEndAsync();
        try
        {
            if (input is not null)
            {
                await process.StandardInput.BaseStream.WriteAsync(input, timeout.Token);
                process.StandardInput.Close();
            }
            await process.WaitForExitAsync(timeout.Token);
        }
        catch (OperationCanceledException)
        {
            if (!process.HasExited) process.Kill();
            await output;
            token.ThrowIfCancellationRequested();
            return null;
        }
        string result = (await output).Trim();
        return process.ExitCode == 0 ? result : null;
    }

    public DeviceInfo RequireDevice(string pid)
    {
        if (pid.Length == 64 && pid.All(Uri.IsHexDigit))
            return devices.SingleOrDefault(item => item.Id == pid)
                ?? throw new KeyNotFoundException("设备已断开，请重新检测。");
        string normalized = pid.ToUpperInvariant();
        if (normalized.Length != 4 || !normalized.All(Uri.IsHexDigit))
            throw new ArgumentException("设备 PID 无效。", nameof(pid));
        return ResolveSessionDevice(devices, normalized, null);
    }

    public string? GetSerial(string key) => NativeDeviceDiscovery.ReadSerial(RequireDevice(key));

    private DeviceInfo ResolveWriteTarget(string key, string? id)
    {
        var device = id is not null && key.Length == 4
            ? ResolveSessionDevice(devices, key, id) : RequireDevice(key);
        if (id is not null && device.Id != id) throw new InvalidOperationException("设备已切换，请刷新。");
        return device;
    }

    public Profile GetProfile(string pid) => profiles.LoadProfile(RequireDevice(pid));

    // A live update affects one physical controller.
    // Check under the session operation semaphore, before writing either the mapping or the file.
    internal static void ValidateLiveTarget(DeviceInfo? active, string pid, string? deviceId)
    {
        if (active is not null && string.Equals(active.Pid, pid, StringComparison.OrdinalIgnoreCase)
            && active.Id != deviceId)
            throw new InvalidOperationException("同型号的另一台手柄正在运行。请先停止会话，再保存此设备的配置。");
    }

    public Profile SaveProfile(string pid, Profile profile, string? expectedTag = null, string? deviceId = null, Guid? sessionId = null)
    {
        DeviceInfo device = ResolveWriteTarget(pid, deviceId);
        pid = deviceId is null ? device.Pid : device.Id;
        Profile normalized = profile.Normalized(device);
        void Validate()
        {
            ValidateLiveTarget(session.ActiveDevice, pid, deviceId);
            if (expectedTag is not null) RequireCurrentVersion(expectedTag, profiles.LoadProfile(device));
        }
        if (!session.UpdateProfile(pid, normalized, () => profiles.SaveProfile(device, normalized), Validate, sessionId))
            throw new TimeoutException("运行中的引擎设置写入超时，配置未保存。");
        return normalized;
    }

    public List<NamedPreset> GetPresets(string pid) => profiles.LoadPresets(RequireDevice(pid));

    public List<NamedPreset> SavePresets(string pid, List<NamedPreset> presets) =>
        profiles.SavePresets(RequireDevice(pid), presets);

    public List<NamedPreset>? SavePresets(string pid, List<NamedPreset> presets, string expectedTag) =>
        profiles.SavePresets(RequireDevice(pid), presets, expectedTag);

    public PresetImportResult ImportPresets(string pid, string json, string expectedTag) =>
        profiles.ImportPresets(RequireDevice(pid), json, expectedTag);

    public object GetBackup(string pid, string mode) => profiles.LoadBackup(RequireDevice(pid), mode);

    public DualSenseProfile GetDualSense(string pid) => profiles.LoadDualSense(RequireDevice(pid));

    public DualSenseProfile SaveDualSense(string pid, DualSenseProfile profile, string? expectedTag = null, string? deviceId = null)
    {
        DeviceInfo device = ResolveWriteTarget(pid, deviceId);
        pid = deviceId is null ? device.Pid : device.Id;
        DualSenseProfile normalized = ProfileStore.NormalizeDualSense(profile);
        session.UpdateDualSense(pid, normalized, () =>
        {
            ValidateLiveTarget(session.ActiveDevice, pid, deviceId);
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

    public async Task StartBridgeLabAsync(string executable, string? pid = null,
        string? deviceId = null, string? expectedTag = null, bool isolated = false, bool cyclePort = false)
    {
        await sessionStart.WaitAsync();
        try
        {
            DeviceInfo? selected = null;
            if (pid is not null)
            {
                selected = SelectBridgeTarget(await ScanForOutputAsync(), deviceId);
                if (selected.Id != deviceId || selected.Pid != pid)
                    throw new InvalidOperationException("所选手柄已改变，请重新选择。");
                if (DeviceScanner.VendorAppRunning())
                    throw new InvalidOperationException("请先从托盘退出北通智控。");
                var status = drivers.GetStatus(isolated);
                if (!status.PreviewReady) throw new InvalidOperationException(status.Message);
            }
            await session.StartBridgeLabAsync(executable, selected, expectedTag, isolated, cyclePort);
        }
        finally { sessionStart.Release(); }
    }

    internal static DeviceInfo SelectBridgeTarget(IReadOnlyList<DeviceInfo> devices, string? deviceId = null)
    {
        // HID identifies a path, but the bridge can distinguish XInput slots only by product ID.
        var targets = devices.Where(d => deviceId is null || d.Id == deviceId).ToArray();
        if (targets is not [{ NativeButtons: true, NativeRhythm: true, SessionAttached: false, Access: "ready" } target]
            || NativeDeviceDiscovery.SupportedPid(target.Path) != target.Pid)
            throw new InvalidOperationException("请选择一台可用的鲲鹏 70 6D，刷新后再试。");
        if (devices.Count(d => d.Pid == target.Pid) != 1 || !target.Input)
            throw new InvalidOperationException("无法唯一识别所选手柄，请切换为 XInput 模式并断开相同 PID 的其他手柄。");
        return target;
    }

    public async Task StartSessionAsync(string pid, string mode, string? deviceId = null, string? audioProcessId = null,
        string? expectedTag = null)
    {
        await sessionStart.WaitAsync();
        try
        {
            if (mode is not ("audio" or "dualsense")) throw new ArgumentException("运行模式无效。", nameof(mode));
            if (DeviceScanner.VendorAppRunning())
                throw new InvalidOperationException("请先从托盘退出北通智控，避免两个程序同时控制马达。");
            // Device paths and even the PID change when switching USB cable / receiver.
            // Re-enumerate before opening a worker rather than trusting the page's cached selection.
            DeviceInfo device = ResolveSessionDevice(await ScanForOutputAsync(), pid, deviceId);
            if (mode == "dualsense" && !device.ForceTriggers)
                throw new InvalidOperationException("当前设备不支持 DualSense 兼容。");
            await session.StartAsync(device, mode, audioProcessId, expectedTag);
        }
        finally { sessionStart.Release(); }
    }

    public async Task TestMotorAsync(string pid, string deviceId, int channel)
    {
        if (string.IsNullOrWhiteSpace(deviceId)) throw new ArgumentException("请选择原生输出目标设备。", nameof(deviceId));
        if (channel is < 0 or >= 6) throw new ArgumentOutOfRangeException(nameof(channel));
        // Let an in-flight, bounded input query finish when the user clicks a
        // motor button; the test page may have just polled the same HID interface.
        if (!await sessionStart.WaitAsync(TimeSpan.FromSeconds(1)))
            throw new InvalidOperationException("另一个会话或马达测试正在启动。");
        try
        {
            if (session.HasWorker)
                throw new InvalidOperationException("请先停止音频触觉或 DS 兼容，再进行原生马达测试。");
            var scanned = await ScanForOutputAsync();
            DeviceInfo target = ResolveSessionDevice(scanned, pid, deviceId);
            if (DeviceScanner.VendorAppRunning()) throw new InvalidOperationException("请先从托盘退出北通智控，避免两个程序同时控制马达。");
            await MotorDiagnostics.RunAsync(resources, target, channel);
        }
        finally
        {
            sessionStart.Release();
        }
    }

    internal static DeviceInfo ResolveSessionDevice(IReadOnlyList<DeviceInfo> available, string pid, string? deviceId)
    {
        DeviceInfo[] matches = available.Where(item => string.Equals(item.Pid, pid, StringComparison.OrdinalIgnoreCase)).ToArray();
        if (deviceId is not null)
            return matches.FirstOrDefault(item => string.Equals(item.Id, deviceId, StringComparison.Ordinal))
                ?? throw new KeyNotFoundException("所选手柄已断开或连接方式已改变，请重新检测并选择当前设备。");
        if (matches.Length > 1)
            throw new InvalidOperationException("有多台同型号手柄，请在设备列表指定一台。");
        return matches.FirstOrDefault() ?? throw new KeyNotFoundException("未找到该手柄，请刷新设备列表。");
    }

    public Task StopSessionAsync(Guid? sessionId = null) => session.StopAsync(sessionId);

    public NativeButtonState? ReadTestInput(string pid, string deviceId)
    {
        var snapshot = devices;
        var target = ResolveSessionDevice(snapshot, pid, deviceId);
        if (target.SessionAttached || snapshot.Count(d => d.Pid == target.Pid) != 1) return null;
        return XInputInterop.ReadTestInput(target);
    }

    public async Task<NativeButtonState> ReadNativeButtonsAsync(string pid, string deviceId, CancellationToken token)
    {
        if (!await sessionStart.WaitAsync(0, token)) return new(deviceId, false, 0, "正在进行其他设备操作。");
        try
        {
            if (session.HasWorker)
                return new(deviceId, false, 0, "请先停止音频触觉或 DS 兼容，读取映射前的物理多功能键。");
            DeviceInfo target = ResolveSessionDevice(devices, pid, deviceId);
            if (DeviceScanner.VendorAppRunning()) return new(deviceId, false, 0, "北通智控正在运行，请从托盘退出后读取原生物理按键。");
            try { return await NativeButtonInput.ReadAsync(target, token); }
            catch (IOException ex) { return new(deviceId, false, 0, ex.Message); }
        }
        finally { sessionStart.Release(); }
    }

    // Serialize the local tray operation with starts and physical motor tests.
    public async Task RecoverReceiverAsync(Func<Task> restart)
    {
        if (!await sessionStart.WaitAsync(0)) throw new InvalidOperationException("请等待当前设备操作结束。");
        try
        {
            if (session.HasWorker) throw new InvalidOperationException("请先停止触觉或 DS 兼容会话，再重启 USB 接收器。");
            await restart();
            await InspectDevicesAsync(CancellationToken.None, forDisplay: true);
        }
        finally { sessionStart.Release(); }
    }

    public bool TryBeginShutdown() => session.TryBeginShutdown();

    public RuntimeStatus GetRuntimeStatus(int port, string version, string build)
    {
        SessionStatus sessionStatus = session.GetStatus();
        return new RuntimeStatus(
            version,
            port,
            AppPaths.ProfileDirectory,
            AppPaths.LogDirectory,
            session.SelectedDevicePid,
            sessionStatus,
            drivers.GetPollingStatus(),
            session.ActiveDevice,
            inputReports.Snapshot(),
            build, StartupWarning ?? JsonStore.LastWarning);
    }

    public AppOptions GetOptions()
    {
        lock (optionsGate)
        {
            AppOptions options = profiles.LoadOptions();
            return options with { StartAtLogin = GetStartAtLogin() };
        }
    }

    public AppOptions SaveOptions(AppOptions options, string expectedTag)
    {
        lock (optionsGate)
        {
            var current = GetOptions();
            RequireCurrentVersion(expectedTag, current);
            options = options with
            {
                Theme = options.Theme is "dark" or "light" ? options.Theme : "red",
                CloseAction = options.CloseAction is "tray" or "exit" ? options.CloseAction : "ask",
                PlaybackGains = current.PlaybackGains
            };
            CommitOptions(current, options, profiles.SaveOptions, SetStartAtLogin);
            return GetOptions();
        }
    }

    internal static void CommitOptions(AppOptions current, AppOptions options,
        Action<AppOptions> save, Action<bool> setStartAtLogin)
    {
        bool loginChanged = options.StartAtLogin != current.StartAtLogin;
        if (loginChanged) setStartAtLogin(options.StartAtLogin);
        try { save(options); }
        catch (Exception saveError)
        {
            if (!loginChanged) throw;
            try { setStartAtLogin(current.StartAtLogin); }
            catch (Exception rollbackError)
            {
                throw new InvalidOperationException("保存设置失败，且无法恢复 Windows 启动项。",
                    new AggregateException(saveError, rollbackError));
            }
            throw;
        }
    }

    public void SetPlaybackGain(int value, Guid? playbackRevision = null)
    {
        lock (optionsGate)
        {
            if (!session.SetPlaybackGain(value, playbackRevision, gains =>
                profiles.SaveOptions(profiles.LoadOptions() with { PlaybackGains = gains })))
                throw new InvalidOperationException("当前没有可调节的播放设备，或会话正在停止。");
        }
    }

    public bool GetStartAtLogin()
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.OpenSubKey(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Run");
            return key?.GetValue("BTHaptics") is string command
                && string.Equals(command.Trim(), $"\"{Environment.ProcessPath}\" --startup", StringComparison.OrdinalIgnoreCase);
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


    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        await DisposeCoreAsync(
            () => session.StopAsync(),
            () => inputReports.DisposeAsync(),
            sessionStart,
            scanGate).ConfigureAwait(false);
    }

    // Stop the session on our own (the launcher may already have stopped it, and
    // repeated or concurrent StopAsync calls are serialized inside the session).
    // Always release the monitor and gates even if stopping or disposal throws.
    internal static async ValueTask DisposeCoreAsync(
        Func<Task> stopSession,
        Func<ValueTask> disposeInputReports,
        SemaphoreSlim sessionStartGate,
        SemaphoreSlim scanGate)
    {
        List<Exception>? errors = null;
        try
        {
            await stopSession().ConfigureAwait(false);
        }
        catch (Exception ex) { (errors ??= []).Add(ex); }
        finally
        {
            try
            {
                await disposeInputReports().ConfigureAwait(false);
            }
            catch (Exception ex) { (errors ??= []).Add(ex); }
            finally
            {
                try { sessionStartGate.Dispose(); }
                catch (Exception ex) { (errors ??= []).Add(ex); }
                try { scanGate.Dispose(); }
                catch (Exception ex) { (errors ??= []).Add(ex); }
            }
        }
        if (errors is { Count: 1 }) ExceptionDispatchInfo.Capture(errors[0]).Throw();
        else if (errors is { Count: > 1 }) throw new AggregateException(errors);
    }
}
