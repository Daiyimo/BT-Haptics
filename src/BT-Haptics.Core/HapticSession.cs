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
    private const int DsButtonOffset = 24;

    private readonly EngineResources resources;
    private readonly ProfileStore profiles;
    private readonly object gate = new();
    private readonly SemaphoreSlim operation = new(1, 1);
    private readonly Queue<double> history = new();

    private Process? worker;
    private long sessionRevision;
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
    private bool dsSession;
    private bool padBound;
    private bool dialogueUnavailable;
    private string? error;
    private string state = "stopped";
    private string message = "";
    private string engine = "音频引擎 · 自动选择";
    private int playbackGeneration;
    private string playbackId = "";
    private int playbackGain;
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
                inputLevel,
                shoulderLeft,
                shoulderRight,
                gripLeft,
                gripRight,
                triggerLeft,
                triggerRight,
                triggerState,
                history.ToArray());
        }
    }

    public async Task StartAsync(DeviceInfo selected, Profile selectedProfile, string mode,
        DualSenseProfile selectedDualSense, Dictionary<string, int>? gains = null)
    {
        await operation.WaitAsync();
        try
        {
            lock (gate)
            {
                if (worker is not null) throw new InvalidOperationException("当前已有触觉会话正在运行。");
                sessionRevision++;
                device = selected;
                profile = selectedProfile.Normalized();
                dualSense = ProfileStore.NormalizeDualSense(selectedDualSense);
                playbackGains = gains is null
                    ? new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase)
                    : new Dictionary<string, int>(gains, StringComparer.OrdinalIgnoreCase);
                error = null;
                padBound = false;
                dialogueUnavailable = false;
                history.Clear();
                ResetLevels();
            }
            if (mode == "dualsense") await StartDualSenseCore();
            else await StartAudioCore(forceCompatibility: false);
        }
        finally
        {
            operation.Release();
        }
    }

    public async Task StopAsync()
    {
        await operation.WaitAsync();
        try
        {
            await StopCore();
        }
        finally
        {
            operation.Release();
        }
    }

    public void UpdateProfile(string pid, Profile updated)
    {
        lock (gate)
        {
            if (device is null || !string.Equals(device.Pid, pid, StringComparison.OrdinalIgnoreCase)) return;
            profile = updated.Normalized();
            WriteSettingsCore();
            if (worker is not null && !dsSession && !stopping) RefreshRunningStatus();
        }
    }

    public void UpdateDualSense(string pid, DualSenseProfile updated)
    {
        lock (gate)
        {
            if (device is null || !string.Equals(device.Pid, pid, StringComparison.OrdinalIgnoreCase)) return;
            dualSense = ProfileStore.NormalizeDualSense(updated);
            if (!dsSession || settings is null) return;
            for (int index = 0; index < 4; index++)
            {
                bool supported = index >= 2 || device?.Shoulders == true;
                int value = supported && dualSense.Enabled[index] ? dualSense.Gains[index] : 0;
                settings.Write((index + 1) * sizeof(int), value);
            }
        }
    }

    public void SetPlaybackGain(int value)
    {
        lock (gate)
        {
            playbackGain = Math.Clamp(value, -24, 24);
            if (playbackGeneration > 0 && playbackId.Length > 0)
            {
                if (playbackGain == 0) playbackGains.Remove(playbackId);
                else playbackGains[playbackId] = playbackGain;
                WriteSettingsCore();
            }
        }
    }

    public Dictionary<string, int> GetPlaybackGains()
    {
        lock (gate) return new Dictionary<string, int>(playbackGains, StringComparer.OrdinalIgnoreCase);
    }

    private async Task StopCore()
    {
        Process? process;
        lock (gate)
        {
            sessionRevision++;
            if (worker is null)
            {
                ReleaseSession();
                return;
            }
            stopping = true;
            state = "stopping";
            message = "正在停止触觉输出…";
            process = worker;
            if (dsSession) settings?.Write(0, 1);
            else stop?.Set();
        }
        try
        {
            using CancellationTokenSource timeout = new(TimeSpan.FromSeconds(10));
            await process.WaitForExitAsync(timeout.Token);
        }
        catch (OperationCanceledException)
        {
            if (!process.HasExited) process.Kill();
            await process.WaitForExitAsync();
        }
        lock (gate)
        {
            if (ReferenceEquals(worker, process)) ReleaseSession();
        }
    }

    private void ReleaseSession()
    {
        worker?.Dispose();
        worker = null;
        rustAudioSession = false;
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
        state = "stopped";
        message = "已停止触觉输出。";
        engine = "音频引擎 · 自动选择";
        playbackGeneration = 0;
        playbackId = "";
        playbackGain = 0;
        ResetLevels();
    }

    private void ResetLevels()
    {
        inputLevel = shoulderLeft = shoulderRight = gripLeft = gripRight = triggerLeft = triggerRight = 0;
        triggerState = "左 待机  ·  右 待机";
        history.Clear();
    }

    private void StartLog(string prefix, string product)
    {
        try
        {
            Directory.CreateDirectory(AppPaths.LogDirectory);
            log = new StreamWriter(Path.Combine(AppPaths.LogDirectory,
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
