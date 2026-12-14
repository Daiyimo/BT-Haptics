// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.IO.MemoryMappedFiles;
using System.Text;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    private const int ChannelCount = 6;
    private const int XboxShortcutOffset = 1540;
    private const int PlaybackCalibrationOffset = 1544;
    private const int StudioSettingsSize = 1552;
    private const int DsMotionOffset = 28;
    private string? dsStage;
    private bool dsAudioWarning;

    private readonly EngineResources resources;
    private readonly ProfileStore profiles;
    private readonly object gate = new();
    private readonly SemaphoreSlim operation = new(1, 1);
    private readonly Queue<double> history = new();
    private readonly Queue<long> historyTimes = new();

    private Process? worker;
    private Guid? sessionId;
    private EventWaitHandle? stop;
    private MemoryMappedFile? map;
    private MemoryMappedViewAccessor? settings;
    private Mutex? settingsLock;
    private Mutex? dsInstance;
    private StreamWriter? log;
    private DeviceInfo? device;
    private Profile profile = new();
    private DualSenseProfile dualSense = new([65, 65, 65, 65], [true, true, true, true]);
    private Dictionary<string, int> playbackGains = new(StringComparer.OrdinalIgnoreCase);
    private bool rustAudioSession;
    private bool running;
    private bool stopping;
    private bool shuttingDown;
    private bool dsSession;
    private bool padBound;
    private bool dialogueUnavailable;
    private string? error;
    private string state = "stopped";
    private string message = "";
    private string engine = "音频引擎 · 自动选择";
    private int playbackGeneration;
    private Guid? playbackRevision;
    private string playbackId = "";
    private string playbackName = "";
    private double? outputRefreshRateHz;
    private long outputRateReceivedAt;
    private double? virtualReportRateHz;
    private long virtualRateReceivedAt;
    private int playbackGain;
    private bool playbackGainPending;
    private int inputLevel;
    private int shoulderLeft;
    private int shoulderRight;
    private int gripLeft;
    private int gripRight;
    private int triggerLeft;
    private int triggerRight;
    private string triggerState = "左 待机  ·  右 待机";
    private string currentMapName = "";

    public HapticSession(EngineResources resources, ProfileStore profiles)
    {
        this.resources = resources;
        this.profiles = profiles;
        playbackGains = ProfileStore.NormalizePlaybackGains(profiles.LoadOptions().PlaybackGains);
    }

    public string SelectedDevicePid
    {
        get { lock (gate) return device?.Pid ?? ""; }
    }

    public DeviceInfo? ActiveDevice
    {
        get { lock (gate) return worker is not null && !dsLoopback ? device : null; }
    }

    public SessionStatus GetStatus()
    {
        lock (gate)
        {
            return new SessionStatus(
                state,
                message,
                engine,
                running,
                padBound,
                dialogueUnavailable,
                playbackId,
                playbackGeneration,
                playbackGain,
                playbackRevision,
                playbackGainPending,
                inputLevel,
                shoulderLeft,
                shoulderRight,
                gripLeft,
                gripRight,
                triggerLeft,
                triggerRight,
                triggerState,
                history.ToArray(),
                sessionId,
                playbackName,
                running && Stopwatch.GetElapsedTime(outputRateReceivedAt).TotalSeconds < 3 ? outputRefreshRateHz : null,
                running && Stopwatch.GetElapsedTime(virtualRateReceivedAt).TotalSeconds < 3 ? virtualReportRateHz : null,
                historyTimes.Count > 1 ? Stopwatch.GetElapsedTime(historyTimes.Peek(), historyTimes.Last()).TotalSeconds : 0,
                dsStage, dsAudioWarning);
        }
    }

    internal Task StartAsync(DeviceInfo selected, string mode, string? audioProcessId = null, string? expectedTag = null) =>
        StartAsync(selected, null, mode, null, audioProcessId: audioProcessId, expectedTag: expectedTag);

    public async Task StartAsync(DeviceInfo selected, Profile? selectedProfile, string mode,
        DualSenseProfile? selectedDualSense, Dictionary<string, int>? gains = null, string? audioProcessId = null,
        string? expectedTag = null)
    {
        if (EngineResources.PublicBuild && mode == "dualsense")
            throw new InvalidOperationException("公开版尚未提供 DualSense 桥接。");
        await operation.WaitAsync();
        try
        {
            lock (gate)
            {
                if (shuttingDown) throw new InvalidOperationException("应用正在退出，无法启动触觉会话。");
                if (worker is not null) throw new InvalidOperationException("当前已有触觉会话正在运行。");
                var audioSettings = selectedProfile?.Normalized(selected) ?? profiles.LoadProfile(selected);
                var dsSettings = selectedDualSense is null
                    ? profiles.LoadDualSense(selected) : ProfileStore.NormalizeDualSense(selectedDualSense);
                if (expectedTag is not null)
                {
                    var currentTag = mode == "dualsense" ? ProfileStore.GetETag(dsSettings) : ProfileStore.GetETag(audioSettings);
                    if (expectedTag != currentTag) throw new ConfigurationConflictException();
                }
                // Do not silently switch a requested per-game capture to the system mix.
                if (mode == "audio" && audioProcessId is not null && audioSettings.AudioResponse != "adaptive")
                    throw new ConfigurationConflictException();
                sessionId = Guid.NewGuid();
                device = selected;
                profile = audioSettings;
                dualSense = dsSettings;
                playbackGains = ProfileStore.NormalizePlaybackGains(gains ?? profiles.LoadOptions().PlaybackGains);
                playbackGeneration = 0;
                playbackRevision = null;
                playbackId = "";
                playbackName = "";
                playbackGain = 0;
                playbackGainPending = false;
                dsSession = mode == "dualsense";
                dsStage = dsSession ? "starting" : null;
                dsAudioWarning = false;
                state = "starting";
                message = dsSession ? "正在启动 DualSense 兼容…" : "正在启动音频触觉…";
                engine = dsSession ? "DualSense 桥接" : "音频引擎 · 自动选择";

                error = null;
                padBound = false;
                dialogueUnavailable = false;
                history.Clear();
                ResetLevels();
                if (!dsSession)
                {
                    StartAudioCore(forceCompatibility: false, audioProcessId);
                    return;
                }
            }
            await StartDualSenseCore();
        }
        finally
        {
            operation.Release();
        }
    }

    internal bool TryBeginShutdown(Func<bool> beginDriverShutdown)
    {
        lock (gate)
        {
            if (dsSession || !beginDriverShutdown()) return false;
            shuttingDown = true;
            return true;
        }
    }

    public async Task StopAsync(Guid? expectedSessionId = null)
    {
        await operation.WaitAsync();
        try
        {
            await StopCore(expectedSessionId);
        }
        finally
        {
            operation.Release();
        }
    }

    public bool UpdateProfile(string pid, Profile updated) => UpdateProfile(pid, updated, null);

    internal bool UpdateProfile(string pid, Profile updated, Action? persist, Action? validate = null)
    {
        lock (gate)
        {
            validate?.Invoke();
            if (device is null || !string.Equals(device.Pid, pid, StringComparison.OrdinalIgnoreCase))
            {
                persist?.Invoke();
                return true;
            }
            Profile normalized = updated.Normalized(device);
            if (worker is not null && !dsSession && normalized.AudioResponse != profile.AudioResponse)
                throw new InvalidOperationException("请先停止音频触觉，再切换响应方式。");
            if (worker is not null && !dsSession && profile.AudioResponse == "adaptive"
                && normalized.GamePreset != profile.GamePreset)
                throw new InvalidOperationException("请先停止音频触觉，切换游戏方案后重新选择游戏进程。");
            if (worker is not null && !dsSession && (profile.AudioResponse is "rhythm" or "adaptive")
                && (normalized.EffectiveDialogueStrength() > 0 || normalized.EffectiveBgm()))
                throw new InvalidOperationException("当前响应方式无法叠加兼容引擎的人声或背景音乐抑制。");
            if (dsSession || worker is null)
            {
                persist?.Invoke();
                profile = normalized;
                return true;
            }

            Profile previous = profile;
            profile = normalized;
            try
            {
                if (!WriteSettingsCore(persist))
                {
                    profile = previous;
                    return false;
                }
            }
            catch
            {
                profile = previous;
                throw;
            }
            if (!stopping) RefreshRunningStatus();
            return true;
        }
    }

    public void UpdateDualSense(string pid, DualSenseProfile updated) => UpdateDualSense(pid, updated, null);

    internal void UpdateDualSense(string pid, DualSenseProfile updated, Action? persist)
    {
        lock (gate)
        {
            persist?.Invoke();
            if (device is null || !string.Equals(device.Pid, pid, StringComparison.OrdinalIgnoreCase)) return;
            dualSense = ProfileStore.NormalizeDualSense(updated);
            if (!dsSession || dsLoopback || settings is null) return;
            int[] output = new int[4];
            for (int index = 0; index < output.Length; index++)
            {
                bool supported = index >= 2 || device.Shoulders;
                output[index] = supported && dualSense.Enabled[index] ? dualSense.Gains[index] : 0;
            }
            settings.WriteArray(sizeof(int), output, 0, output.Length);
            settings.Write(DsMotionOffset, device.ForceTriggers && dualSense.MotionEnabled ? 1 : 0);
        }
    }

    public bool SetPlaybackGain(int value) => SetPlaybackGain(value, null, null);

    internal bool SetPlaybackGain(int value, Guid? expectedRevision, Action? persist)
    {
        lock (gate)
        {
            if (playbackGeneration <= 0 || playbackId.Length == 0 || stopping) return false;
            if (expectedRevision is not null && expectedRevision != playbackRevision)
                throw new InvalidOperationException("播放设备已切换，请确认当前设备后重新调节。");
            int previousGain = playbackGain;
            bool hadPrevious = playbackGains.TryGetValue(playbackId, out int previousSaved);
            playbackGain = Math.Clamp(value, -24, 24);
            if (playbackGain == 0) playbackGains.Remove(playbackId);
            else playbackGains[playbackId] = playbackGain;
            try
            {
                if (!WriteSettingsCore(persist))
                    throw new TimeoutException("触觉引擎设置写入超时，播放增益未应用。");
            }
            catch
            {
                playbackGain = previousGain;
                if (hadPrevious) playbackGains[playbackId] = previousSaved;
                else playbackGains.Remove(playbackId);
                throw;
            }
            return true;
        }
    }

    public Dictionary<string, int> GetPlaybackGains()
    {
        lock (gate) return new Dictionary<string, int>(playbackGains, StringComparer.OrdinalIgnoreCase);
    }

    private async Task StopCore(Guid? expectedSessionId)
    {
        Process? process;
        lock (gate)
        {
            if (expectedSessionId is not null && expectedSessionId != sessionId)
                throw new InvalidOperationException("触觉会话已切换，请确认当前会话后再停止。");
            if (stopping) return;
            if (worker is null) return;
            process = worker;
            if (dsSession)
            {
                if (settings is null) throw new InvalidOperationException("无法发送 DualSense 恢复指令。");
                settings.Write(0, 1);
                if (dsLoopback)
                {
                    dsLoopbackStopAt = Stopwatch.GetTimestamp();
                    stopping = true;
                    running = false;
                    state = "stopping";
                    dsStage = "loopback-stopping";
                    message = "等待软件桥接确认已清理。";
                    return;
                }
                stopping = true;
                running = false;
                state = "restoring";
                // Only USB_RESTORING from the bridge acknowledges the request.
                if (dsStage != "restoring")
                {
                    dsStage = "stop-requested";
                    message = "已请求停止 DualSense，等待桥接恢复实体手柄，请保持连接。";
                }
                return;
            }
            stop?.Set();
            stopping = true;
            state = "stopping";
            message = "正在停止触觉输出…";
        }
        bool forced = false;
        try
        {
            using CancellationTokenSource timeout = new(TimeSpan.FromSeconds(10));
            await process.WaitForExitAsync(timeout.Token);
        }
        catch (OperationCanceledException)
        {
            try
            {
                if (!process.HasExited)
                {
                    process.Kill();
                    forced = true;
                }
            }
            catch (InvalidOperationException) when (process.HasExited) { }
            await process.WaitForExitAsync();
        }
        lock (gate)
        {
            if (ReferenceEquals(worker, process))
                FinishAudio(process, forced);
        }
    }

    private void ReleaseSession()
    {
        worker?.Dispose();
        worker = null;
        rustAudioSession = false;
        releaseUnconfirmed = false;
        try { log?.Dispose(); } catch (IOException) { }
        log = null;
        settings?.Dispose();
        settings = null;
        map?.Dispose();
        map = null;
        settingsLock?.Dispose();
        settingsLock = null;
        dsInstance?.Dispose();
        dsInstance = null;
        stop?.Dispose();
        stop = null;
        running = false;
        stopping = false;
        dsSession = false;
        dsLoopback = dsLoopbackClosed = false;
        dsLoopbackStopAt = dsLoopbackPulseAt = 0;
        padBound = false;
        dialogueUnavailable = false;
        error = null;
        state = "stopped";
        message = "已停止触觉输出。";
        engine = "音频引擎 · 自动选择";
        playbackGeneration = 0;
        playbackRevision = null;
        playbackId = "";
        playbackName = "";
        playbackGain = 0;
        playbackGainPending = false;
        ResetLevels();
    }

    private void ResetLevels()
    {
        outputRefreshRateHz = null;
        outputRateReceivedAt = 0;
        virtualReportRateHz = null;
        virtualRateReceivedAt = 0;
        inputLevel = shoulderLeft = shoulderRight = gripLeft = gripRight = triggerLeft = triggerRight = 0;
        triggerState = "左 待机  ·  右 待机";
        history.Clear();
        historyTimes.Clear();
    }

    private void StartLog(string prefix, string product)
    {
        try
        {
            Directory.CreateDirectory(profiles.LogDirectory);
            log = new StreamWriter(Path.Combine(profiles.LogDirectory,
                $"{prefix}-{DateTime.Now:yyyyMMdd-HHmmss-fff}.log"))
            { AutoFlush = true };
            WriteLog("START " + product);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            log = null;
        }
    }

    private void WriteLog(string line)
    {
        try { log?.WriteLine($"{DateTime.Now:O} {line}"); } catch (IOException) { }
    }
}
