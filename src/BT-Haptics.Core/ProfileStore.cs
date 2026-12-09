using System.Text.Json;

namespace KP70Studio.Core;

public sealed class ProfileStore
{
    public Profile LoadProfile(DeviceInfo device)
    {
        Profile fallback = new(Shoulder: true, ShoulderGain: 65, Grip: !device.Direct);
        string path = AppPaths.ProfilePath(device.Pid);
        if (device.Direct && !File.Exists(path)) path = Path.Combine(AppPaths.ProfileDirectory, "profile.json");
        return JsonStore.Read<Profile>(path)?.Normalized() ?? fallback;
    }

    public void SaveProfile(DeviceInfo device, Profile profile) =>
        JsonStore.Write(AppPaths.ProfilePath(device.Pid), profile.Normalized());

    public List<NamedPreset> LoadPresets(DeviceInfo device) =>
        JsonStore.Read<List<NamedPreset>>(AppPaths.PresetsPath(device.Pid)) ?? [];

    public void SavePresets(DeviceInfo device, IReadOnlyList<NamedPreset> presets) =>
        JsonStore.Write(AppPaths.PresetsPath(device.Pid), presets.ToList());

    public PresetPack ImportPresets(DeviceInfo device, string json)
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
        bool sameModel = pack is null
            || string.Equals(pack.ProductId, device.Pid, StringComparison.OrdinalIgnoreCase)
            || (device.ModelCode is not null
                && string.Equals(pack.ModelCode, device.ModelCode, StringComparison.OrdinalIgnoreCase));
        List<NamedPreset> merged = LoadPresets(device);
        int added = 0;
        foreach (NamedPreset preset in imported)
        {
            string name = preset.Name.Trim();
            if (merged.Any(existing => string.Equals(existing.Name, name, StringComparison.OrdinalIgnoreCase))) continue;
            merged.Add(preset with { Name = name, Settings = preset.Settings.Normalized() });
            added++;
        }
        if (added == 0) throw new InvalidDataException("同名预设已存在。");
        SavePresets(device, merged);
        return new PresetPack(1, device.Name, device.ModelCode, device.Pid, merged) with
        {
            Presets = merged
        };
    }

    public DualSenseProfile LoadDualSense(DeviceInfo device) => NormalizeDualSense(
        JsonStore.Read<DualSenseProfile>(AppPaths.DualSensePath(device.Pid)));

    public void SaveDualSense(DeviceInfo device, DualSenseProfile profile) =>
        JsonStore.Write(AppPaths.DualSensePath(device.Pid), NormalizeDualSense(profile));

    public AppOptions LoadOptions() => JsonStore.Read<AppOptions>(AppPaths.OptionsPath) ?? new AppOptions();

    public void SaveOptions(AppOptions options) => JsonStore.Write(AppPaths.OptionsPath, options);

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
