using System.Globalization;
using System.Text.Json.Serialization;

namespace KP70Studio.Core;

public sealed record DeviceInfo(string Pid, string Transport, string Access, bool Input, string Path, bool Shoulders)
{
    private (string? Code, string Name, string? Art) Model => Pid switch
    {
        "5126" or "5128" => ("KP20A", "北通鲲鹏20 智控游戏手柄", "kp20eb.jpg"),
        "5158" or "5159" => ("KP20D", "北通鲲鹏20 绝尘白", "kp20jcb.jpg"),
        "516F" or "5170" => ("KP20DL", "北通鲲鹏20 战双帕弥什联名款", "kp20jcb.jpg"),
        "5190" or "5191" => ("KP20EB", "北通鲲鹏20 精英版 · 丁未", "kp20eb.jpg"),
        "5125" or "5127" => ("KP40A", "北通鲲鹏40 智控游戏手柄", "kp40.jpg"),
        "5146" or "5145" => (null, "北通鲲鹏40", "kp40.jpg"),
        "5155" or "5154" => ("KP40D", "北通鲲鹏40 明末联动款", "kp40.jpg"),
        "515B" or "515C" => ("KP40D", "北通鲲鹏40 御铠白", "kp40.jpg"),
        "515D" or "515E" => ("KP40F", "北通鲲鹏40 风驰白", "kp40.jpg"),
        "5169" or "516A" => ("KP40F", "北通鲲鹏40 电掣黑", "kp40.jpg"),
        "5164" or "5163" => ("KP40MCK", "北通鲲鹏40 鸣潮联名款", "kp40.jpg"),
        "5166" or "5165" => ("KP40MCF", "北通鲲鹏40 鸣潮联名款", "kp40.jpg"),
        "5195" or "5194" => ("KP40E", "北通鲲鹏40 精英版", "kp40e.jpg"),
        "5134" or "5133" => ("KP50B", "北通鲲鹏50 云翼白", "kp50b.jpg"),
        "5149" or "514A" => ("KP50C", "北通鲲鹏50 星穹紫", "kp50c.jpg"),
        "5150" or "5151" => ("KP50D", "北通鲲鹏50 解限机联名款", "kp50c.jpg"),
        "5153" or "5152" => ("KP50E", "北通鲲鹏50 解限机联名款", "kp50c.jpg"),
        "512F" or "5130" => ("KP70A", "北通鲲鹏70 AI旗舰", "kp70c.jpg"),
        "516D" or "516E" => ("KP70A1", "北通鲲鹏70 午马限定款", "kp70c.jpg"),
        "515F" or "5160" => ("KP70B", "北通鲲鹏70 AI智控旗舰手柄", "kp70c.jpg"),
        "5174" or "5173" => ("KP70C", "北通鲲鹏70 6D升级款", "kp70c.jpg"),
        "518B" or "518A" => ("KP70C1", "北通鲲鹏70 异环联名款 · 薄荷", "kp70c.jpg"),
        "518C" or "518D" => ("KP70C2", "北通鲲鹏70 异环联名款 · 安魂曲", "kp70c.jpg"),
        "519B" or "519C" => ("KP70C3", "北通鲲鹏70 异环联名款 · 娜娜莉", "kp70c.jpg"),
        "519D" or "519E" => ("KP70C4", "北通鲲鹏70 异环联名款 · 小吱", "kp70c.jpg"),
        "5196" or "5161" or "5177" or "5197" or "519A" or "5162" => ("PG01A", "北通盘古 智控游戏手柄", "pangu.jpg"),
        _ => (null, "北通手柄", null)
    };

    public string Name => Model.Name;
    public string Id => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(
        System.Text.Encoding.UTF8.GetBytes(Pid + "\0" + Path.ToUpperInvariant())));
    public string? ModelCode => Model.Code;
    public string? Art => Model.Art;
    public bool Direct => Access != "grip";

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
    public bool Linear => SharedTriggers || LinearEffects;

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
                _ => "连接方式未识别"
            };
            return $"{model}20BC:{Pid}  ·  {transport}";
        }
    }

    public string Status
    {
        get
        {
            if (Access == "open") return "控制接口暂不可写";
            if (Access is "metadata" or "interface" or "length") return "控制接口需要检查";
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
    int Travel = 9)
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
    public const int BandCount = 7;
    public const int MaxPoints = 24;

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
    TriggerOverrides? Triggers = null)
{
    public int EffectiveDialogueStrength() => Math.Clamp(DialogueStrength ?? (Dialogue ? 60 : 0), 0, 100);

    public bool EffectiveBgm()
    {
        if (Bgm.HasValue) return Bgm.Value;
        return GripBgm || ShoulderBgm;
    }

    public Profile Normalized(DeviceInfo? device = null) => this with
    {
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
        TriggerTuning? trigger = index switch { 4 => Triggers?.Left, 5 => Triggers?.Right, _ => null };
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
public sealed record DualSenseProfile(int[] Gains, bool[] Enabled);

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

public sealed record DriverStatus(
    bool HidHideInstalled,
    string? HidHideLocation,
    bool UsbInstalled,
    string? UsbVersion,
    string? UsbUninstaller,
    bool UsbReady,
    bool CanInstall,
    bool UsbUpgradeAvailable,
    string Message);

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
    Guid? SessionId = null);

public sealed record RuntimeStatus(
    string Version,
    int Port,
    string ProfileDirectory,
    string LogDirectory,
    string SelectedDevicePid,
    SessionStatus Session,
    DriverStatus Drivers);

public sealed record StartSessionRequest(string Pid, string Mode, string? DeviceId = null);

