// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Security.Cryptography;
using System.Text.Json;

namespace KP70Studio.Core;

public sealed class ProfileStore
{
    internal string DataDirectory { get; }
    internal string LogDirectory => Path.Combine(DataDirectory, "logs");
    public ProfileStore(string? dataDirectory = null) => DataDirectory = dataDirectory ?? AppPaths.ProfileDirectory;
    private string DataPath(string pid, string suffix) => Path.Combine(DataDirectory, pid + suffix);
    private const int MaxPresets = 200;
    private static readonly JsonSerializerOptions ImportOptions = new() { PropertyNameCaseInsensitive = true };
    private readonly object presetsGate = new();
    public static Profile DefaultProfile(DeviceInfo device) =>
        (device.NativeRhythm
            ? new Profile(Shoulder: true, ShoulderGain: 42, Grip: true, GripGain: 52, AudioGrip: true,
                Trigger: true, Base: 0, Start: 3, Kick: 16, TriggerThreshold: 14,
                AdaptiveTriggers: true, AudioResponse: "rhythm", VoiceFilter: "balanced")
            : new Profile(Shoulder: false, Grip: true, AudioGrip: true)).Normalized(device);
    public static DualSenseProfile DefaultDualSense() => new([65, 65, 65, 65], [true, true, true, true]);

    public Profile LoadProfile(DeviceInfo device)
    {
        Profile fallback = DefaultProfile(device);
        string path = TransportProfilePath(device, DataDirectory, ".json");
        if (device.Direct && !File.Exists(path)) path = Path.Combine(DataDirectory, "profile.json");
        return RestoreSettings(device, JsonStore.Read<Profile>(path) ?? fallback);
    }

    public object LoadBackup(DeviceInfo device, string mode)
    {
        const string missing = "当前连接暂无可恢复的备份。完成两次保存后可恢复上一版。";
        return mode switch
        {
            "audio" => RestoreSettings(device, JsonStore.ReadBackup<Profile>(BackupPath(device, ".json", legacyProfile: true))
                ?? throw new KeyNotFoundException(missing)),
            "dualsense" => NormalizeDualSense(JsonStore.ReadBackup<DualSenseProfile>(BackupPath(device, ".dualsense.json"))
                ?? throw new KeyNotFoundException(missing)),
            "presets" => NormalizePresets(device, JsonStore.ReadBackup<List<NamedPreset>>(BackupPath(device, ".presets.json"))
                ?? throw new KeyNotFoundException(missing)),
            _ => throw new ArgumentException("未知配置类型。")
        };
    }

    private string BackupPath(DeviceInfo device, string suffix, bool legacyProfile = false)
    {
        string primary = TransportProfilePath(device, DataDirectory, suffix);
        if (File.Exists(primary + ".bak")) return primary;
        if (legacyProfile)
        {
            string legacy = Path.Combine(DataDirectory, "profile.json");
            if (File.Exists(legacy + ".bak")) return legacy;
        }
        return new[] { DataPath(device.StorageKey, suffix), DataPath(device.Pid, suffix) }
            .Concat(device.CompatibleProductIds
                .Where(pid => !string.Equals(pid, device.Pid, StringComparison.OrdinalIgnoreCase))
                .Select(pid => DataPath(pid, suffix)))
            .Where(path => File.Exists(path + ".bak"))
            .OrderByDescending(path => File.GetLastWriteTimeUtc(path + ".bak"))
            .ThenBy(path => path, StringComparer.OrdinalIgnoreCase)
            .FirstOrDefault() ?? primary;
    }

    private static Profile RestoreSettings(DeviceInfo device, Profile settings)
    {
        var profile = settings.Normalized(device);
        if (!device.Direct) return profile with { AudioResponse = "continuous", Grip = true, AudioGrip = true,
            Shoulder = false, Trigger = false, TriggerPress = false, AdaptiveTriggers = false, GamePreset = null };
        // Upgrade old continuous profiles on read without overwriting the user's file.
        if (!device.NativeRhythm || profile.AudioResponse != "continuous" || profile.GripOnly) return profile;
        return profile with
        {
            PreviousChannels = profile.PreviousChannels ?? new(profile.Shoulder, profile.Grip, profile.AudioGrip,
                profile.Trigger, profile.TriggerPress),
            Shoulder = false, Trigger = false, TriggerPress = false, Grip = true, AudioGrip = true
        };
    }

    public void SaveProfile(DeviceInfo device, Profile profile)
    {
        var normalized = profile.Normalized(device);
        normalized.ValidateOutput();
        JsonStore.Write(DataPath(device.StorageKey, ".json"), normalized);
    }

    public List<NamedPreset> LoadPresets(DeviceInfo device)
    {
        lock (presetsGate)
        {
            return (JsonStore.Read<List<NamedPreset>>(TransportProfilePath(device, DataDirectory, ".presets.json")) ?? [])
                .Where(preset => preset is not null && preset.Settings is not null)
                .Select(preset => preset with { Settings = RestoreSettings(device, preset.Settings) })
                .ToList();
        }
    }

    public static string GetETag<T>(T data) =>
        $"\"{Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(data)))}\"";

    public List<NamedPreset> SavePresets(DeviceInfo device, IReadOnlyList<NamedPreset> presets) =>
        SavePresets(device, presets, expectedTag: null)!;

    public List<NamedPreset>? SavePresets(DeviceInfo device, IReadOnlyList<NamedPreset> presets, string? expectedTag)
    {
        lock (presetsGate)
        {
            List<NamedPreset> current = LoadPresets(device);
            if (expectedTag is not null && !string.Equals(expectedTag, GetETag(current), StringComparison.Ordinal))
                return null;
            List<NamedPreset> normalized = NormalizePresets(device, presets, current);
            JsonStore.Write(DataPath(device.StorageKey, ".presets.json"), normalized);
            return normalized;
        }
    }

    public PresetImportResult ImportPresets(DeviceInfo device, string json, string? expectedTag = null)
    {
        using JsonDocument document = JsonDocument.Parse(json);
        JsonElement root = document.RootElement;
        PresetPack? pack = null;
        List<NamedPreset>? imported;
        if (root.ValueKind == JsonValueKind.Array)
        {
            imported = root.Deserialize<List<NamedPreset>>(ImportOptions);
        }
        else
        {
            pack = root.Deserialize<PresetPack>(ImportOptions);
            if (pack is null || pack.Version != 1) throw new InvalidDataException("不支持此预设文件的版本。");
            imported = pack.Presets;
        }
        if (imported is null || imported.Count == 0
            || imported.Any(preset => preset is null || string.IsNullOrWhiteSpace(preset.Name) || preset.Settings is null))
        {
            throw new InvalidDataException("文件里没有有效的工坊预设。");
        }
        lock (presetsGate)
        {
            // Allow imports across device models.
            List<NamedPreset> current = LoadPresets(device);
            if (expectedTag is not null && expectedTag != GetETag(current)) throw new ConfigurationConflictException();
            List<NamedPreset> merged = [..current];
            var names = current.Select(preset => preset.Name).ToHashSet(StringComparer.OrdinalIgnoreCase);
            int added = 0;
            foreach (NamedPreset preset in imported)
            {
                string name = preset.Name.Trim();
                if (!names.Add(name)) continue;
                if (merged.Count >= MaxPresets) throw new InvalidDataException("预设数量过多，请先删除部分预设。");
                // A shared preset cannot grant a local sender access to the motors.
                merged.Add(preset with { Name = name, Settings = preset.Settings with { AdapterInput = false } });
                added++;
            }
            if (added == 0) throw new InvalidDataException("同名预设已存在。");
            merged = NormalizePresets(device, merged, current);
            JsonStore.Write(DataPath(device.StorageKey, ".presets.json"), merged);
            return new PresetImportResult(1, device.Name, device.ModelCode, device.Pid, merged, added);
        }
    }

    public DualSenseProfile LoadDualSense(DeviceInfo device) => NormalizeDualSense(
        JsonStore.Read<DualSenseProfile>(TransportProfilePath(device, DataDirectory, ".dualsense.json")));

    internal static string TransportProfilePath(DeviceInfo device, string directory, string suffix)
    {
        string own = Path.Combine(directory, device.StorageKey + suffix);
        if (File.Exists(own)) return own;
        // Existing per-model settings seed each physical unit until its first save.
        own = Path.Combine(directory, device.Pid + suffix);
        if (File.Exists(own)) return own;
        return device.CompatibleProductIds.Where(pid => !string.Equals(pid, device.Pid, StringComparison.OrdinalIgnoreCase))
            .Select(pid => Path.Combine(directory, pid + suffix))
            .Where(File.Exists)
            .OrderByDescending(File.GetLastWriteTimeUtc)
            .ThenBy(path => path, StringComparer.OrdinalIgnoreCase)
            .FirstOrDefault() ?? own;
    }

    public void SaveDualSense(DeviceInfo device, DualSenseProfile profile) =>
        JsonStore.Write(DataPath(device.StorageKey, ".dualsense.json"), NormalizeDualSense(profile));

    public AppOptions LoadOptions()
    {
        AppOptions options = JsonStore.Read<AppOptions>(Path.Combine(DataDirectory, "app-options.json")) ?? new AppOptions();
        return options with { PlaybackGains = NormalizePlaybackGains(options.PlaybackGains) };
    }

    public void SaveOptions(AppOptions options) =>
        JsonStore.Write(Path.Combine(DataDirectory, "app-options.json"), options with { PlaybackGains = NormalizePlaybackGains(options.PlaybackGains) });

    public static List<NamedPreset> NormalizePresets(DeviceInfo device, IReadOnlyList<NamedPreset> presets) =>
        NormalizePresets(device, presets, []);

    private static List<NamedPreset> NormalizePresets(DeviceInfo device, IReadOnlyList<NamedPreset> presets, IReadOnlyList<NamedPreset> current)
    {
        if (presets.Count > MaxPresets && presets.Count >= current.Count)
            throw new InvalidDataException("预设数量过多，请先删除部分预设。");
        HashSet<string> existingNames = current.Select(preset => preset.Name).ToHashSet(StringComparer.Ordinal);
        List<NamedPreset> normalized = presets.Select((preset, index) =>
        {
            if (preset is null || preset.Settings is null || string.IsNullOrWhiteSpace(preset.Name))
                throw new InvalidDataException($"第 {index + 1} 个预设名称无效。");
            string name = preset.Name.Trim();
            if (name.Length > 40 && !existingNames.Contains(preset.Name))
                throw new InvalidDataException($"第 {index + 1} 个预设名称不能超过 40 个字符。");
            return preset with { Name = name, Settings = RestoreSettings(device, preset.Settings) };
        }).ToList();
        if (normalized.Select(preset => preset.Name).Distinct(StringComparer.OrdinalIgnoreCase).Count() != normalized.Count)
            throw new InvalidDataException("预设名称不能重复。");
        return normalized;
    }

    internal static string GainKey(string endpoint, string? preset) =>
        IsGame(endpoint) && !string.IsNullOrEmpty(preset) ? $"{endpoint}:{preset}" : endpoint;

    internal static bool IsGame(string endpoint) =>
        endpoint.StartsWith("game-process:", StringComparison.OrdinalIgnoreCase);

    internal static int PlaybackGain(IReadOnlyDictionary<string, int> gains, string key) =>
        gains.TryGetValue(key, out int gain) ? gain : IsGame(key) ? gains.GetValueOrDefault("game-process") : 0;

    public static Dictionary<string, int> NormalizePlaybackGains(IReadOnlyDictionary<string, int>? gains)
    {
        Dictionary<string, int> normalized = new(StringComparer.OrdinalIgnoreCase);
        if (gains is null) return normalized;
        foreach ((string key, int value) in gains)
        {
            if (string.IsNullOrWhiteSpace(key)) continue;
            int clamped = Math.Clamp(value, -24, 24);
            // Explicit 0 dB must override a nonzero legacy game-process fallback.
            if (clamped != 0 || IsGame(key)) normalized[key] = clamped;
        }
        return normalized;
    }

    public static DualSenseProfile NormalizeDualSense(DualSenseProfile? profile)
    {
        int[] gains = new int[4];
        bool[] enabled = new bool[4];
        for (int i = 0; i < 4; i++)
        {
            int[]? gainValues = profile?.Gains;
            bool[]? enabledValues = profile?.Enabled;
            gains[i] = gainValues is { Length: 4 } ? Math.Clamp(gainValues[i], 0, i >= 2 ? 200 : 100) : 65;
            enabled[i] = enabledValues is not { Length: 4 } || enabledValues[i];
        }
        return new DualSenseProfile(gains, enabled, profile?.MotionEnabled ?? false,
            profile?.TouchEnabled ?? false, profile?.TriggerEffects ?? false, profile?.Sticks?.Normalized());
    }
}

public sealed class ConfigurationConflictException() : InvalidOperationException("配置已在其他窗口更新，请核对最新配置后重试。")
{
}
