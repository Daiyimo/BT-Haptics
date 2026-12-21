// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Globalization;
using System.Text.Json.Serialization;

namespace KP70Studio.Core;

public sealed record DeviceInfo(string Pid, string Transport, string Access, bool Input, [property: JsonIgnore] string Path, bool Shoulders,
    bool SessionAttached = false)
{
    // Only verified USB receiver PIDs. A model's other variants may be wired.
    public static bool SupportsReceiverRestart(string pid) => pid is "5174" or "518B" or "5127";

    private DeviceModel Model => DeviceCatalog.Find(Pid);

    // Optional Generic Desktop input collection found while probing the receiver.
    internal string? ReportPath { get; init; }
    internal string? ProductCode { get; init; }
    public string Name => ProductCode == "KP20A" ? "北通鲲鹏20 智控游戏手柄" : Model.Name;
    public string Id => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(
        System.Text.Encoding.UTF8.GetBytes(Pid + "\0" + Path.ToUpperInvariant())));
    public string? ModelCode => ProductCode ?? Model.Code;
    internal IReadOnlyList<string> CompatibleProductIds => Model.ProductIds;
    // Some 20A and 40A units share a PID. Use the resolved product string for
    // both the image and its hit targets, without changing the device identity.
    private string FacePid => ProductCode switch
    {
        "KP20A" when Model.Code != "KP20A" => "5126",
        "KP40A" when Model.Code != "KP40A" => "5125",
        _ => Pid
    };
    public string? Art => ModelCode == "KP70C" ? "kunpeng706d.png" : Face is null ? null : $"pad/{FacePid}";
    public ControllerFace? Face => ControllerFace.ForPid(FacePid);
    public string SettingsKey => Id;
    internal string StorageKey => NativeDeviceDiscovery.SupportedPid(Path) == Pid ? $"{Pid}-{Id}" : Pid;
    public int ChannelCount => !Direct ? 2 : Shoulders ? 6 : 4;
    public bool Direct => Access != "grip";
    public bool NativeRhythm => Direct && Model.Kunpeng;
    public bool NativeButtons => Model.SixChannel;

    public bool SharedTriggers
    {
        get
        {
            if (!Direct) return false;
            return Pid is "5158" or "5159" or "5169" or "516F" or "5170" or "5150" or "5154" or "5164"
                or "5155" or "5165" or "515B" or "515C" or "515D" or "515E" or "516A" or "519A"
                or "5163" or "5153" or "5166" or "5196" or "5151" or "5161" or "5152" or "5162"
                or "5177" or "5197";
        }
    }

    public bool LinearEffects => Direct && Pid is "5194" or "5195";
    public bool Linear => Direct && (Model.Kunpeng ? !ForceTriggers : SharedTriggers || LinearEffects);

    public bool ForceTriggers
    {
        get
        {
            if (!Direct) return false;
            return Pid is "5173" or "5174" or "518A" or "518B" or "519B" or "518C" or "519C"
                or "518D" or "519D" or "516D" or "519E" or "516E" or "512F" or "515F" or "5130" or "5160";
        }
    }

    public string Details
    {
        get
        {
            string model = ModelCode is null ? "" : ModelCode + "  ·  ";
            string transport = Pid is "5177" or "519A" ? "USB（扩展肩键）" : Transport switch
            {
                "receiver" => "USB 接收器",
                "bluetooth" => "蓝牙",
                "usb" => "USB",
                _ => "HID"
            };
            return $"{model}{ChannelCount} 通道  ·  {transport}";
        }
    }

    public string Status
    {
        get
        {
            if (SessionAttached) return "当前会话使用中，设备可能暂时隐藏";
            if (Access == "open") return "控制接口暂不可写";
            if (Access is "metadata" or "interface" or "length") return "控制接口需要检查";
            if (!Input && NativeRhythm) return "原生输出可用 · 未匹配唯一 XInput 输入";
            if (!Input) return "已检测到设备，等待 XInput 输入";
            if (Linear) return "握把震动 · 扳机震动";
            if (Shoulders) return "肩键震动 · 握把震动 · 扳机力反馈";
            return Direct ? "握把震动 · 扳机力反馈" : "仅握把震动（XInput）";
        }
    }
}

public sealed record ChannelTuning(
    int Gain,
    int Sensitivity,
    int Threshold,
    int[]? Curve = null,
    int Base = 9,
    int Kick = 30,
    int Start = 12,
    int Frequency = 20,
    double[][]? Points = null,
    int Travel = 9,
    bool FollowTriggerResponse = false)
{
    public ChannelTuning Normalized(bool forceTrigger = false) => this with
    {
        Gain = Math.Clamp(Gain, 0, 100),
        Sensitivity = Math.Clamp(Sensitivity, 10, 250),
        Threshold = Math.Clamp(Threshold, 0, 100),
        Base = Math.Clamp(Base, 0, forceTrigger ? 36 : 100),
        Kick = Math.Clamp(Kick, 0, forceTrigger ? 60 : 100),
        Start = Math.Clamp(Start, 0, forceTrigger ? 40 : 100),
        Frequency = Math.Clamp(Frequency, forceTrigger ? 1 : 0, forceTrigger ? 63 : 100),
        Travel = Math.Clamp(Travel, 0, 100),
        Curve = Curve is { Length: 7 } bands ? bands.Select(value => Math.Clamp(value, 0, 100)).ToArray() : null,
        Points = FrequencyCurve.ValidPoints(Points) ? Points : null
    };
}

public static class FrequencyCurve
{
    public const int BandCount = SettingsLayout.BAND_COUNT;
    public const int MaxPoints = SettingsLayout.CURVE_LIMIT;

    public static bool ValidPoints([System.Diagnostics.CodeAnalysis.NotNullWhen(true)] double[][]? points)
    {
        if (points is not { Length: >= 3 and <= MaxPoints }) return false;
        if (!points.All(point => point is { Length: 2 } && point.All(value => value >= 0 && value <= 1))) return false;
        return points.Zip(points.Skip(1)).All(pair => pair.Second[0] - pair.First[0] >= 0.009999);
    }

    public static int[] Resample(double[][] points)
    {
        int[] bands = new int[BandCount];
        for (int i = 0; i < bands.Length; i++)
        {
            double x = (double)i / (BandCount - 1);
            bands[i] = (int)Math.Round(ValueAt(points, x) * 100);
        }
        return bands;
    }

    private static double ValueAt(double[][] points, double x)
    {
        if (x <= points[0][0]) return points[0][1];
        for (int i = 1; i < points.Length; i++)
        {
            if (x > points[i][0]) continue;
            double left = points[i - 1][0];
            double right = points[i][0];
            double ratio = (x - left) / Math.Max(0.000001, right - left);
            return points[i - 1][1] + (points[i][1] - points[i - 1][1]) * ratio;
        }
        return points[^1][1];
    }
}

public sealed record TriggerTuning(int Strength, int Base = 9, int Start = 12, int Frequency = 20, int Travel = 9, bool FollowShared = false)
{
    public TriggerTuning Normalized(bool linear = true) => this with
    {
        Strength = Math.Clamp(Strength, 0, linear ? 100 : 60),
        Base = Math.Clamp(Base, 0, 36),
        Start = Math.Clamp(Start, 0, 40),
        Frequency = Math.Clamp(Frequency, 1, 63),
        Travel = Math.Clamp(Travel, 0, 100)
    };
}

public sealed record TriggerOverrides(TriggerTuning? Left = null, TriggerTuning? Right = null);
public sealed record NativeChannels(bool Shoulder, bool Grip, bool AudioGrip, bool Trigger, bool TriggerPress);

// Five attenuation fields packed above the four original flags at byte 24.
// Zero means full strength so existing settings remain bit-for-bit compatible.
public sealed record EffectMix(int Impact = 100, int Tail = 100, int Recoil = 100,
    int Damping = 100, int Separation = 100, bool DynamicFrequency = false)
{
    private static int Level(int value) => (Math.Clamp(value, 0, 100) + 2) / 5 * 5;
    internal EffectMix Normalized() => new(Level(Impact), Level(Tail), Level(Recoil),
        Level(Damping), Level(Separation), DynamicFrequency);

    internal int Flags => ((100 - Level(Impact)) / 5 << 4) | ((100 - Level(Tail)) / 5 << 9)
        | ((100 - Level(Recoil)) / 5 << 14) | ((100 - Level(Damping)) / 5 << 19)
        | ((100 - Level(Separation)) / 5 << 24) | (DynamicFrequency ? 1 << 29 : 0);
}

public sealed record Profile(
    bool Shoulder = true,
    int ShoulderGain = 65,
    bool Grip = false,
    bool AudioGrip = false,
    int GripGain = 50,
    bool Trigger = false,
    int Base = 9,
    int Kick = 30,
    int Start = 12,
    int Frequency = 20,
    int Sensitivity = 100,
    bool ShoulderPress = false,
    int? ShoulderSensitivity = null,
    int ShoulderThreshold = 2,
    int? GripSensitivity = null,
    int GripThreshold = 5,
    int? TriggerSensitivity = null,
    int TriggerThreshold = 20,
    bool TriggerPress = false,
    ChannelTuning?[]? Channels = null,
    string CloseAction = "ask",
    bool Dialogue = false,
    int? DialogueStrength = null,
    bool GripBgm = false,
    bool ShoulderBgm = false,
    bool LowLatencyDialogue = false,
    bool? Bgm = null,
    bool MixGrip = false,
    TriggerOverrides? Triggers = null,
    string AudioResponse = "continuous",
    bool AdaptiveTriggers = false,
    string AdaptiveGripCurve = "linear",
    bool AdaptiveShoulderEcho = false,
    string? GamePreset = null,
    bool AdaptiveResistance = false,
    NativeChannels? PreviousChannels = null,
    EffectMix? Effects = null,
    EffectRack? Rack = null,
    string VoiceFilter = "off",
    bool ImpactProtection = true,
    bool HarmonicSuppression = false,
    bool AutoGain = false,
    bool AdapterInput = false,
    bool FocusEffects = true,
    bool BlendEnabled = false,
    int AdaptiveShare = 50)
{
    internal bool Blending => BlendEnabled && AudioResponse is "rhythm" or "adaptive";
    internal int SoundFlags => AudioResponse is "rhythm" or "adaptive"
        ? (VoiceFilter switch { "balanced" => 16, "strict" => 32, _ => 0 })
          | (ImpactProtection ? 0 : 64) | (HarmonicSuppression ? 128 : 0)
          | (AutoGain ? 256 : 0) | (AdapterInput ? 512 : 0)
          | (Blending ? 8192 | (Math.Clamp(AdaptiveShare, 0, 100) << 16) : 0)
          | (FocusEffects ? 1024 : 0) | (AudioResponse == "adaptive" ? 2048 : 4096)
        : 0;
    internal bool GripOnly => Grip && AudioGrip && !Shoulder && !Trigger;

    internal void ValidateOutput()
    {
        if (AudioResponse == "continuous" && !GripOnly)
            throw new InvalidOperationException("连续模式仅支持音频握把，请关闭肩键和扳机并开启音频握把。");
        if (AudioResponse != "continuous" && (EffectiveDialogueStrength() > 0 || EffectiveBgm()))
            throw new InvalidOperationException("对白频段和背景声抑制仅适用于连续模式。");
    }

    // Legacy adaptive profiles could retain a hidden continuous trigger switch.
    internal bool TriggersActive => AudioResponse == "adaptive" ? AdaptiveTriggers : Trigger;
    internal int AdaptiveFlags => AudioResponse == "forza" ? Effects?.Flags ?? 0 : (Blending ? AdaptiveShare == 0 : AudioResponse != "adaptive") ? 0 :
        (AdaptiveGripCurve switch { "strong" => 1, "soft" => 2, _ => 0 }) |
        (AdaptiveShoulderEcho ? 4 : 0) | (TriggersActive && AdaptiveResistance ? 8 : 0) | (Effects?.Flags ?? 0);

    public int EffectiveDialogueStrength() => Math.Clamp(DialogueStrength ?? (Dialogue ? 60 : 0), 0, 100);

    public bool EffectiveBgm()
    {
        if (Bgm.HasValue) return Bgm.Value;
        return GripBgm || ShoulderBgm;
    }

    public Profile Normalized(DeviceInfo? device = null) => this with
    {
        AdaptiveShare = Math.Clamp(AdaptiveShare, 0, 100),
        Shoulder = Shoulder && device?.Shoulders != false,
        ShoulderPress = ShoulderPress && device?.Shoulders != false,
        // These models send both pairs in a single report. Writing a trigger
        // while the game owns the grips would zero the game's feedback.
        Trigger = Trigger && !(device is { NativeRhythm: true, Linear: true } && Grip && !AudioGrip),
        AdaptiveTriggers = AdaptiveTriggers && !(device is { NativeRhythm: true, Linear: true } && Grip && !AudioGrip),
        AdaptiveResistance = AdaptiveResistance && device?.Linear != true,
        AudioResponse = AudioResponse is "rhythm" or "adaptive" or "forza" ? AudioResponse : "continuous",
        VoiceFilter = VoiceFilter is "balanced" or "strict" ? VoiceFilter : "off",
        Effects = Effects?.Normalized(),
        Rack = Rack?.Normalized(),
        AdaptiveGripCurve = AdaptiveGripCurve is "soft" or "strong" ? AdaptiveGripCurve : "linear",
        GamePreset = GamePreset is { Length: > 0 and <= 32 }
            && GamePreset.Split('-').All(part => part.Length > 0 && part.All(char.IsAsciiLetterOrDigit)) ? GamePreset : null,
        ShoulderGain = Math.Clamp(ShoulderGain, 0, 100),
        GripGain = Math.Clamp(GripGain, 0, 100),
        Base = Math.Clamp(Base, 0, device is { Direct: true, Linear: false } ? 36 : 100),
        Kick = Math.Clamp(Kick, 0, device is { Direct: true, Linear: false } ? 60 : 100),
        Start = Math.Clamp(Start, 0, device is { Direct: true, Linear: false } ? 40 : 100),
        Frequency = Math.Clamp(Frequency, device is { Direct: true, Linear: false } ? 1 : 0,
            device is { Direct: true, Linear: false } ? 63 : 100),
        Sensitivity = Math.Clamp(Sensitivity, 10, 250),
        ShoulderSensitivity = ShoulderSensitivity is { } value ? Math.Clamp(value, 10, 250) : null,
        GripSensitivity = GripSensitivity is { } grip ? Math.Clamp(grip, 10, 250) : null,
        TriggerSensitivity = TriggerSensitivity is { } trigger ? Math.Clamp(trigger, 10, 250) : null,
        ShoulderThreshold = Math.Clamp(ShoulderThreshold, 0, 100),
        GripThreshold = Math.Clamp(GripThreshold, 0, 100),
        TriggerThreshold = Math.Clamp(TriggerThreshold, 0, 100),
        CloseAction = CloseAction is "tray" or "exit" ? CloseAction : "ask",
        Channels = Channels is { Length: 6 } values
            ? values.Select((value, index) => value?.Normalized(device is { Direct: true, Linear: false } && index >= 4)).ToArray()
            : null,
        Triggers = Triggers is { Left: not null } or { Right: not null }
            ? new TriggerOverrides(
                Triggers.Left?.Normalized(device is not { Direct: true } || device.Linear),
                Triggers.Right?.Normalized(device is not { Direct: true } || device.Linear))
            : null
    };

    public ChannelTuning CommonTuning(int index) => (index / 2) switch
    {
        0 => new ChannelTuning(ShoulderGain, ShoulderSensitivity ?? Sensitivity, ShoulderThreshold),
        1 => new ChannelTuning(GripGain, GripSensitivity ?? Sensitivity, GripThreshold),
        _ => new ChannelTuning(Kick, TriggerSensitivity ?? Sensitivity, TriggerThreshold, null, Base, Kick, Start, Frequency)
    };

    public ChannelTuning OutputChannel(DeviceInfo device, int index)
    {
        bool forceTrigger = device.Direct && !device.Linear && index >= 4;
        ChannelTuning channel = (Channels?[index] ?? CommonTuning(index)).Normalized(forceTrigger);
        // Give uncustomized rhythm channels separate roles. Explicit EQ, including silence, always wins.
        if (device.NativeRhythm && (AudioResponse == "rhythm" || Blending) && channel.Curve is null)
            channel = channel with { Curve = (index / 2) switch
            {
                0 => [5, 18, 52, 92, 55, 10, 0],
                1 => [90, 100, 46, 8, 0, 0, 0],
                _ => [22, 55, 90, 46, 12, 0, 0]
            } };
        TriggerTuning? trigger = index switch { 4 => Triggers?.Left, 5 => Triggers?.Right, _ => null };
        // Native trigger force is scaled once, by Kick in the HID encoder.
        // An additional hidden gain of Kick% would square the strength.
        if (device.NativeRhythm && index >= 4 && AudioResponse is "rhythm" or "adaptive" or "forza")
        {
            channel = device.Linear
                ? channel with { Kick = channel.Gain }
                : channel with { Gain = 100 };
            if (channel.FollowTriggerResponse)
                channel = channel with { Sensitivity = TriggerSensitivity ?? Sensitivity, Threshold = TriggerThreshold };
        }
        if (trigger is null || !device.Direct) return channel;

        trigger = (trigger.FollowShared ? new TriggerTuning(Kick, Base, Start, Frequency) : trigger).Normalized(device.Linear);
        return channel with
        {
            Gain = device.Linear ? trigger.Strength : channel.Gain,
            Kick = Math.Min(trigger.Strength, device.Linear ? 100 : 60),
            Base = trigger.Base,
            Start = trigger.Start,
            Frequency = trigger.Frequency,
            Travel = trigger.Travel
        };
    }
}

public sealed record NamedPreset(string Name, Profile Settings);
public sealed record PresetPack(int Version, string Model, string? ModelCode, string ProductId, List<NamedPreset> Presets);
public sealed record PresetImportResult(
    int Version,
    string Model,
    string? ModelCode,
    string ProductId,
    List<NamedPreset> Presets,
    int Imported);
public sealed record DualSenseProfile(int[] Gains, bool[] Enabled, bool MotionEnabled = false,
    bool TouchEnabled = false, bool TriggerEffects = false, BTHaptics.BridgeProtocol.StickTuning? Sticks = null);

[Flags]
public enum PlayMode
{
    Native = 1,
    Audio = 2,
    DualSense = 4
}

public sealed record ShortcutOptions(
    bool Enabled = false,
    int Modifiers = 6,
    int VirtualKey = 120,
    PlayMode Modes = PlayMode.Native | PlayMode.Audio | PlayMode.DualSense,
    int NativePulses = 1,
    int AudioPulses = 3,
    int DualSensePulses = 2,
    bool PadEnabled = false,
    uint PadChord = 160);

public sealed record AppOptions(
    string Theme = "red",
    string CloseAction = "ask",
    ShortcutOptions? Shortcut = null,
    Dictionary<string, int>? PlaybackGains = null,
    bool StartAtLogin = false);

public enum LaunchMode { Standard, Loopback, Native, Isolated, IsolatedCycle }

public sealed record DriverStatus(
    bool? HidHideInstalled,
    string? HidHideLocation,
    bool? UsbInstalled,
    string? UsbVersion,
    string? UsbUninstaller,
    bool UsbReady,
    bool CanInstall,
    bool UsbUpgradeAvailable,
    string Message,
    int? UsbControllerCount = null,
    string UsbMessage = "",
    bool PreviewReady = false,
    bool HidHideCliAvailable = false);

public sealed record SoundStatus(int Voice, int Protected, int Muted, int GainDb, bool Unavailable, int Source);

public sealed record SessionStatus(
    string State,
    string Message,
    string Engine,
    bool Running,
    bool PadBound,
    bool DialogueUnavailable,
    string PlaybackEndpoint,
    int PlaybackGeneration,
    int PlaybackGain,
    Guid? PlaybackRevision,
    bool PlaybackGainPending,
    int InputLevel,
    int ShoulderLeft,
    int ShoulderRight,
    int GripLeft,
    int GripRight,
    int TriggerLeft,
    int TriggerRight,
    string TriggerState,
    IReadOnlyList<double> History,
    Guid? SessionId = null,
    string PlaybackEndpointName = "",
    double? OutputRefreshRateHz = null,
    double? VirtualReportRateHz = null,
    double HistoryDurationSeconds = 0,
    string? DualSenseStage = null,
    bool DualSenseAudioWarning = false,
    bool WorkerActive = false,
    OutputSnapshot? Diagnostics = null,
    SoundStatus? Sound = null,
    bool DualSenseIsolation = false);

public sealed record RuntimeStatus(
    string Version,
    int Port,
    string ProfileDirectory,
    string LogDirectory,
    string SelectedDevicePid,
    SessionStatus Session,
    DriverStatus Drivers,
    DeviceInfo? ActiveDevice = null,
    IReadOnlyList<DeviceInputRate>? InputRates = null,
    string Build = "",
    string? ConfigurationWarning = null);

public sealed record PreviewRequest(string Signal, Profile? Profile);
public sealed record ReplayRequest(Profile? Profile, byte[]? Pcm);
public sealed record AudioProcess(string Id, uint Pid, string Name);
public sealed record RenderFormat(string Name, int? Channels, int? RateHz);
public sealed record StartSessionRequest(string Pid, string Mode, string? DeviceId = null, string? AudioProcessId = null,
    bool IsolatePhysical = false);
public sealed record MotorTestRequest(string Pid, string DeviceId, int Channel);
