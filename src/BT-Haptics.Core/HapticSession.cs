// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.ComponentModel;
using System.Diagnostics;
using System.IO.MemoryMappedFiles;
using System.Threading.Channels;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    private string? dsStage;
    private bool dsAudioWarning;

    private readonly EngineResources resources;
    private readonly ProfileStore profiles;
    private readonly object gate = new();
    private readonly SemaphoreSlim operation = new(1, 1);
    private readonly OutputDiagnostics diagnostics = new();
    private SoundStatus? sound;
    private long soundAt;
    private readonly Queue<double> history = new();
    private readonly Queue<long> historyTimes = new();

    private Process? worker;
    private Guid? sessionId;
    private EventWaitHandle? stop;
    private MemoryMappedFile? map;
    private MemoryMappedViewAccessor? settings;
    private Mutex? settingsLock;
    private Mutex? dsInstance;
    private ChannelWriter<string>? log;
    private DeviceInfo? device;
    private Profile profile = new();
    private DualSenseProfile dualSense = new([65, 65, 65, 65], [true, true, true, true]);
    private Dictionary<string, int> playbackGains = new(StringComparer.OrdinalIgnoreCase);
    private bool running;
    private bool stopping;
    private bool stopTimedOut;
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
    private string captureEndpoint = "";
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
    }

    public string SelectedDevicePid
    {
        get { lock (gate) return device?.Pid ?? ""; }
    }

    public DeviceInfo? ActiveDevice
    {
        get { lock (gate) return worker is not null && !dsLoopback ? device : null; }
    }

    // A failed bridge shutdown may still be waiting for the worker to exit.
    internal bool HasWorker
    {
        get { lock (gate) return worker is not null; }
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
                dsStage, dsAudioWarning, worker is not null, running ? diagnostics.Read(Environment.TickCount64) : null,
                running && Environment.TickCount64 - soundAt < 500 ? sound : null, dsIsolation);
        }
    }

    internal Task StartAsync(DeviceInfo selected, string mode, string? audioProcessId = null, string? expectedTag = null) =>
        StartAsync(selected, null, mode, null, audioProcessId: audioProcessId, expectedTag: expectedTag);

    public async Task StartAsync(DeviceInfo selected, Profile? selectedProfile, string mode,
        DualSenseProfile? selectedDualSense, Dictionary<string, int>? gains = null, string? audioProcessId = null,
        string? expectedTag = null)
    {
        if (mode == "dualsense")
            throw new InvalidOperationException("公开版尚未提供 DualSense 桥接。");
        await operation.WaitAsync();
        try
        {
            var audioSettings = selectedProfile?.Normalized(selected) ?? profiles.LoadProfile(selected);
            var loadedGains = ProfileStore.NormalizePlaybackGains(gains ?? profiles.LoadOptions().PlaybackGains);
            lock (gate)
            {
                if (shuttingDown) throw new InvalidOperationException("应用正在退出，无法启动触觉会话。");
                if (worker is not null) throw new InvalidOperationException("当前已有触觉会话正在运行。");
                if (expectedTag is not null)
                {
                    var currentTag = ProfileStore.GetETag(audioSettings);
                    if (expectedTag != currentTag) throw new ConfigurationConflictException();
                }
                // Do not silently switch a requested per-game capture to the system mix.
                audioSettings.ValidateOutput();
                if (mode == "audio" && audioProcessId is not null && audioSettings.AudioResponse != "adaptive")
                    throw new ConfigurationConflictException();
                sessionId = Guid.NewGuid();
                device = selected;
                profile = audioSettings;
                playbackGains = loadedGains;
                playbackGeneration = 0;
                playbackRevision = null;
                playbackId = captureEndpoint = "";
                playbackName = "";
                playbackGain = 0;
                playbackGainPending = false;
                dsStage = null;
                dsAudioWarning = false;
                state = "starting";
                message = "正在启动音频触觉…";
                engine = "音频引擎 · 自动选择";
                error = null;
                padBound = false;
                dialogueUnavailable = false;
                history.Clear();
                ResetLevels();
                StartAudioCore(audioProcessId);
            }
        }
        finally
        {
            operation.Release();
        }
    }

    internal bool TryBeginShutdown()
    {
        lock (gate)
        {
            if (dsSession) return false;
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

    internal bool UpdateProfile(string pid, Profile updated, Action? persist, Action? validate = null, Guid? expectedSession = null)
    {
        operation.Wait();
        try
        {
            validate?.Invoke();
            bool matches, liveMix, live;
            Profile normalized;
            lock (gate)
            {
                matches = device is not null && (device.Id == pid ||
                    string.Equals(device.Pid, pid, StringComparison.OrdinalIgnoreCase));
                if (expectedSession is not null && (worker is null || !running || stopping || dsSession ||
                    expectedSession != sessionId || device?.Id != pid))
                    throw new InvalidOperationException("运行中的手柄或会话已改变，请刷新后重试。");
                normalized = updated.Normalized(matches ? device : null);
                normalized.ValidateOutput();
                live = matches && worker is not null && !dsSession;
                liveMix = expectedSession is not null && profile.AudioResponse is ("rhythm" or "adaptive")
                    && normalized.AudioResponse is ("rhythm" or "adaptive");
                if (live && !liveMix && normalized.AudioResponse != profile.AudioResponse)
                    throw new InvalidOperationException("请先停止音频触觉，再切换响应方式。");
                if (live && !liveMix && profile.AudioResponse == "adaptive" && normalized.GamePreset != profile.GamePreset)
                    throw new InvalidOperationException("请从游戏方案或设备预设中套用新配置。");
            }

            if (!live)
            {
                persist?.Invoke();
                if (matches) lock (gate) profile = normalized;
                return true;
            }
            return CommitAudioSettings(persist, () =>
            {
                profile = normalized;
                string key = ProfileStore.GainKey(captureEndpoint, profile.GamePreset);
                if (playbackGeneration > 0 && playbackId != key)
                {
                    playbackId = key;
                    playbackGain = ProfileStore.PlaybackGain(playbackGains, key);
                    playbackRevision = Guid.NewGuid();
                }
                if (liveMix)
                    engine = profile.AudioResponse == "adaptive" ? "Rust · 自适应游戏触觉"
                        : device!.Shoulders ? "Rust · 六通道节奏" : "Rust · 四通道节奏";
            });
        }
        finally { operation.Release(); }
    }

    public void UpdateDualSense(string pid, DualSenseProfile updated) => UpdateDualSense(pid, updated, null);

    internal void UpdateDualSense(string pid, DualSenseProfile updated, Action? persist)
    {
        operation.Wait();
        try
        {
            persist?.Invoke();
            lock (gate) ApplyDualSense(pid, updated);
        }
        finally { operation.Release(); }
    }

    private void ApplyDualSense(string pid, DualSenseProfile updated)
    {
        if (device is null || (device.Id != pid && !string.Equals(device.Pid, pid, StringComparison.OrdinalIgnoreCase))) return;
        dualSense = ProfileStore.NormalizeDualSense(updated);
        if (!dsSession || dsLoopback || settings is null) return;
        int[] output = new int[4];
        for (int index = 0; index < output.Length; index++)
        {
            bool supported = index >= 2 || device.Shoulders;
            output[index] = supported && dualSense.Enabled[index] ? dualSense.Gains[index] : 0;
        }
        settings.WriteArray(sizeof(int), output, 0, output.Length);
        settings.Write(20, device.ForceTriggers && dualSense.TriggerEffects ? 1 : 0);
        settings.Write(28, (dualSense.TouchEnabled ? 1 : 0) | (dualSense.MotionEnabled ? 2 : 0));
    }

    public bool SetPlaybackGain(int value) => SetPlaybackGain(value, null, null);

    internal bool SetPlaybackGain(int value, Guid? expectedRevision, Action<Dictionary<string, int>>? persist)
    {
        operation.Wait();
        try
        {
            string key;
            Dictionary<string, int> gains;
            lock (gate)
            {
                if (playbackGeneration <= 0 || playbackId.Length == 0 || stopping) return false;
                if (expectedRevision is not null && expectedRevision != playbackRevision)
                    throw new InvalidOperationException("播放设备已切换，请确认当前设备后重新调节。");
                key = playbackId;
                gains = new(playbackGains, StringComparer.OrdinalIgnoreCase);
            }
            int gain = Math.Clamp(value, -24, 24);
            if (gain == 0 && !ProfileStore.IsGame(key)) gains.Remove(key);
            else gains[key] = gain;
            if (!CommitAudioSettings(() => persist?.Invoke(gains), () =>
            {
                playbackGains = gains;
                // A new endpoint may have arrived while the file was being written.
                if (playbackId == key) playbackGain = gain;
            }))
                throw new TimeoutException("触觉引擎设置写入超时，播放增益未应用。");
            return true;
        }
        finally { operation.Release(); }
    }

    public Dictionary<string, int> GetPlaybackGains()
    {
        lock (gate) return new Dictionary<string, int>(playbackGains, StringComparer.OrdinalIgnoreCase);
    }

    private static readonly TimeSpan StopGrace = TimeSpan.FromSeconds(10);
    private static readonly TimeSpan KillGrace = TimeSpan.FromSeconds(5);
    internal const string StopUnconfirmedMessage = "触觉引擎未能在限时内退出，未确认手柄退振。请重试停止或重新连接手柄。";

    internal enum StopAttemptOutcome
    {
        Exited,
        Forced,
        Unconfirmed
    }

    internal readonly record struct StopFailureState(string State, string Message, bool Stopping, bool Running);

    // DualSense bridge stops stay idempotent while its monitor owns the exit.
    // Audio stops are serialized by the operation gate, so a retry must be
    // allowed even when an earlier failed attempt left stopping set.
    internal static bool ShouldIgnoreStop(bool dsSession, bool stopping, bool hasWorker, bool failed = false) =>
        !hasWorker || (dsSession && stopping && !failed);

    internal static StopFailureState StopFailureTransition() =>
        new("error", StopUnconfirmedMessage, Stopping: false, Running: false);

    // Wait for a graceful exit, then kill and wait again for a bounded time.
    // Kill failures (already exited, Win32Exception, disposed process) are
    // expected; only a confirmed exit lets the caller release the worker.
    internal static async Task<StopAttemptOutcome> WaitForExitOrKillAsync(
        Task exit, Func<bool> kill, TimeSpan grace, TimeSpan killGrace)
    {
        try
        {
            await exit.WaitAsync(grace);
            return StopAttemptOutcome.Exited;
        }
        catch (TimeoutException) { }

        bool forced;
        try
        {
            forced = kill();
        }
        catch (Exception ex) when (ex is InvalidOperationException or Win32Exception or ObjectDisposedException or NotSupportedException)
        {
            forced = false;
        }

        try
        {
            await exit.WaitAsync(killGrace);
            return forced ? StopAttemptOutcome.Forced : StopAttemptOutcome.Exited;
        }
        catch (TimeoutException)
        {
            return StopAttemptOutcome.Unconfirmed;
        }
    }

    private static async Task<StopAttemptOutcome> WaitForExitOrKillAsync(Process process, TimeSpan grace, TimeSpan killGrace)
    {
        Task exit = process.WaitForExitAsync();
        return await WaitForExitOrKillAsync(exit, () => TryKill(process), grace, killGrace).ConfigureAwait(false);
    }

    private static bool TryKill(Process process)
    {
        if (process.HasExited) return false;
        process.Kill();
        return true;
    }

    private async Task StopCore(Guid? expectedSessionId)
    {
        Process process;
        lock (gate)
        {
            if (expectedSessionId is not null && expectedSessionId != sessionId)
                throw new InvalidOperationException("触觉会话已切换，请确认当前会话后再停止。");
            if (ShouldIgnoreStop(dsSession, stopping, worker is not null, state == "error")) return;
            process = worker!;
            if (dsSession && stopping)
            {
                // The existing monitor alone releases the device and isolation lease on exit.
                try { TryKill(process); }
                catch (Exception ex) when (ex is Win32Exception or InvalidOperationException or NotSupportedException)
                {
                    throw new InvalidOperationException("未能停止 DS 桥接，请重试停止。", ex);
                }
                message = "已再次请求停止 DS 桥接，正在等待进程退出。";
                return;
            }
            if (dsSession)
            {
                settings!.Write(0, 1);
                dsLoopbackStopAt = Stopwatch.GetTimestamp();
                stopping = true;
                running = false;
                state = "stopping";
                dsStage = dsLoopback ? "loopback-stopping" : "native-stopping";
                message = dsLoopback ? "等待软件桥接确认已清理。" : "等待桥接关闭设备并确认输出归零。";
                return;
            }
            stop?.Set();
            stopping = true;
            state = "stopping";
            message = "正在停止触觉输出…";
        }

        StopAttemptOutcome outcome;
        try
        {
            outcome = await WaitForExitOrKillAsync(process, StopGrace, KillGrace).ConfigureAwait(false);
        }
        catch
        {
            // Never leave stopping set forever after an unexpected wait failure.
            lock (gate)
            {
                if (ReferenceEquals(worker, process) && stopping)
                    ApplyStopFailure();
            }
            throw;
        }

        lock (gate)
        {
            if (!ReferenceEquals(worker, process)) return;
            if (outcome == StopAttemptOutcome.Unconfirmed)
                ApplyStopFailure();
            else
                FinishAudio(process, outcome == StopAttemptOutcome.Forced || stopTimedOut);
        }
    }

    // Called under gate. Keep the worker so MonitorAudioExitAsync still owns
    // FinishAudio if the stuck process eventually exits.
    private void ApplyStopFailure()
    {
        StopFailureState failure = StopFailureTransition();
        stopping = failure.Stopping;
        running = failure.Running;
        state = failure.State;
        message = failure.Message;
        stopTimedOut = true;
    }

    private void ReleaseSession()
    {
        worker?.Dispose();
        worker = null;
        releaseUnconfirmed = false;
        stopTimedOut = false;
        log?.TryComplete();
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
        dsIsolation = dsLoopback = dsLoopbackClosed = false;
        dsLoopbackStopAt = dsLoopbackPulseAt = 0;
        padBound = false;
        dialogueUnavailable = false;
        error = null;
        state = "stopped";
        message = "已停止触觉输出。";
        engine = "音频引擎 · 自动选择";
        playbackGeneration = 0;
        playbackRevision = null;
        playbackId = captureEndpoint = "";
        playbackName = "";
        playbackGain = 0;
        playbackGainPending = false;
        ResetLevels();
    }

    private void ResetLevels()
    {
        diagnostics.Clear();
        sound = null;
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
        var queue = Channel.CreateBounded<string>(new BoundedChannelOptions(512)
        {
            SingleReader = true, FullMode = BoundedChannelFullMode.DropWrite
        });
        log = queue.Writer;
        var path = Path.Combine(profiles.LogDirectory, $"{prefix}-{DateTime.Now:yyyyMMdd-HHmmss-fff}.log");
        _ = Task.Run(async () =>
        {
            try
            {
                Directory.CreateDirectory(profiles.LogDirectory);
                using var writer = new StreamWriter(path) { AutoFlush = true };
                await foreach (string line in queue.Reader.ReadAllAsync()) writer.WriteLine(line);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                queue.Writer.TryComplete();
            }
        });
        WriteLog("START " + product);
    }

    private void WriteLog(string line) => log?.TryWrite($"{DateTime.Now:O} {line}");
}
