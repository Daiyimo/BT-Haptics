using System.Security.Cryptography;
using System.Text.Json;

namespace KP70Studio.Core;

public sealed class ProfileStore
{
    private const int MaxPresets = 200;
    private readonly object presetsGate = new();

    public Profile LoadProfile(DeviceInfo device)
    {
        Profile fallback = new(Shoulder: true, ShoulderGain: 65, Grip: !device.Direct);
        string path = AppPaths.ProfilePath(device.Pid);
        if (device.Direct && !File.Exists(path)) path = Path.Combine(AppPaths.ProfileDirectory, "profile.json");
        return JsonStore.Read<Profile>(path)?.Normalized(device) ?? fallback;
    }

    public void SaveProfile(DeviceInfo device, Profile profile) =>
        JsonStore.Write(AppPaths.ProfilePath(device.Pid), profile.Normalized(device));

    public List<NamedPreset> LoadPresets(DeviceInfo device)
    {
        lock (presetsGate)
        {
            return (JsonStore.Read<List<NamedPreset>>(AppPaths.PresetsPath(device.Pid)) ?? [])
                .Where(preset => preset is not null && preset.Settings is not null)
                .Select(preset => preset with { Settings = preset.Settings.Normalized(device) })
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
            JsonStore.Write(AppPaths.PresetsPath(device.Pid), normalized);
            return normalized;
        }
    }

    public PresetImportResult ImportPresets(DeviceInfo device, string json)
    {
        using JsonDocument document = JsonDocument.Parse(json);
        JsonElement root = document.RootElement;
        PresetPack? pack = null;
        List<NamedPreset>? imported;
        if (root.ValueKind == JsonValueKind.Array)
        {
            imported = root.Deserialize<List<NamedPreset>>();
        }
        else
        {
            pack = root.Deserialize<PresetPack>();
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
            // Cross-model presets are allowed by the reference importer.
            List<NamedPreset> current = LoadPresets(device);
            List<NamedPreset> merged = [..current];
            int added = 0;
            foreach (NamedPreset preset in imported)
            {
                string name = preset.Name.Trim();
                if (merged.Any(existing => string.Equals(existing.Name, name, StringComparison.OrdinalIgnoreCase))) continue;
                merged.Add(preset with { Name = name });
                added++;
            }
            if (added == 0) throw new InvalidDataException("同名预设已存在。");
            merged = NormalizePresets(device, merged, current);
            JsonStore.Write(AppPaths.PresetsPath(device.Pid), merged);
            return new PresetImportResult(1, device.Name, device.ModelCode, device.Pid, merged, added);
        }
    }

    public DualSenseProfile LoadDualSense(DeviceInfo device) => NormalizeDualSense(
        JsonStore.Read<DualSenseProfile>(AppPaths.DualSensePath(device.Pid)));

    public void SaveDualSense(DeviceInfo device, DualSenseProfile profile) =>
        JsonStore.Write(AppPaths.DualSensePath(device.Pid), NormalizeDualSense(profile));

    public AppOptions LoadOptions()
    {
        AppOptions options = JsonStore.Read<AppOptions>(AppPaths.OptionsPath) ?? new AppOptions();
        return options with { PlaybackGains = NormalizePlaybackGains(options.PlaybackGains) };
    }

    public void SaveOptions(AppOptions options) =>
        JsonStore.Write(AppPaths.OptionsPath, options with { PlaybackGains = NormalizePlaybackGains(options.PlaybackGains) });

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
            return preset with { Name = name, Settings = preset.Settings.Normalized(device) };
        }).ToList();
        if (normalized.Select(preset => preset.Name).Distinct(StringComparer.OrdinalIgnoreCase).Count() != normalized.Count)
            throw new InvalidDataException("预设名称不能重复。");
        return normalized;
    }

    public static Dictionary<string, int> NormalizePlaybackGains(IReadOnlyDictionary<string, int>? gains)
    {
        Dictionary<string, int> normalized = new(StringComparer.OrdinalIgnoreCase);
        if (gains is null) return normalized;
        foreach ((string key, int value) in gains)
        {
            if (string.IsNullOrWhiteSpace(key)) continue;
            int clamped = Math.Clamp(value, -24, 24);
            if (clamped != 0) normalized[key] = clamped;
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
        return new DualSenseProfile(gains, enabled);
    }
}

public sealed class ConfigurationConflictException() : InvalidOperationException("配置已在其他窗口更新，请核对最新配置后重试。")
{
}
