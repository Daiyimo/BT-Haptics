// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class ProfileStoreTests : IDisposable
{
    private readonly string directory = Path.Combine(Path.GetTempPath(), "bt-haptics-tests", Guid.NewGuid().ToString("N"));
    private readonly DeviceInfo device = new("5177", "usb", "ready", true, @"\\?\USB#VID_20BC", true);

    [Fact]
    public void SameProductUnitsInheritLegacySettingsThenSaveSeparately()
    {
        var store = new ProfileStore(directory);
        var legacy = device with { Pid = "5173" };
        var first = legacy with { Path = @"\\?\hid#vid_20bc&pid_5173&mi_01#first" };
        var second = first with { Path = @"\\?\hid#vid_20bc&pid_5173&mi_01#second" };
        var defaults = ProfileStore.DefaultProfile(legacy);
        store.SaveProfile(legacy, defaults with { GripGain = 33 });
        Assert.Equal(33, store.LoadProfile(first).GripGain);
        store.SaveProfile(first, defaults with { GripGain = 42 });
        Assert.Equal(33, store.LoadProfile(second).GripGain);
        store.SaveProfile(second, defaults with { GripGain = 75 });
        store.SavePresets(first, [new NamedPreset("one", defaults)]);
        store.SaveDualSense(first, ProfileStore.DefaultDualSense() with { Gains = [12,13,14,15] });
        Assert.Empty(store.LoadPresets(second));
        Assert.Equal(65, store.LoadDualSense(second).Gains[0]);
        Assert.Equal(12, store.LoadDualSense(first).Gains[0]);
        Assert.Equal(42, store.LoadProfile(first).GripGain);
        Assert.Equal(75, store.LoadProfile(second).GripGain);
        Assert.Equal(33, store.LoadProfile(legacy).GripGain);
    }

    [Fact]
    public void LocalAudioOptionsRoundTripButImportsCannotOptIntoLoopback()
    {
        var pad = device with { Pid = "5173" };
        var store = new ProfileStore(directory);
        var factory = ProfileStore.DefaultProfile(pad);
        Assert.Equal("balanced", factory.VoiceFilter);
        Assert.True(factory.ImpactProtection);
        Assert.False(factory.AdapterInput);
        var custom = factory with { VoiceFilter = "strict", AdapterInput = true, AutoGain = true };
        store.SaveProfile(pad, custom);
        var local = store.LoadProfile(pad);
        Assert.True(local.AdapterInput && local.AutoGain);
        var json = System.Text.Json.JsonSerializer.Serialize(new[] { new NamedPreset("本机", local) });
        var copy = Assert.Single(store.ImportPresets(pad, json).Presets).Settings;
        Assert.False(copy.AdapterInput);
        Assert.Equal("strict", copy.VoiceFilter);
        Assert.True(copy.AutoGain);
    }

    [Fact]
    public void AudioAndSplitInputsRestoreFromIndependentBackups()
    {
        var pad = device with { Pid = "5173" };
        var store = new ProfileStore(directory);
        var original = ProfileStore.DefaultProfile(pad);
        var mixed = original with {
            AudioResponse = "adaptive", Rack = new(true, [new(true, 1, 90, Gain: 85)], new(55, 511, 55, 65))
        };
        var ds = ProfileStore.DefaultDualSense() with {
            Sticks = new(true, Inner: 12, Right: new(true, Dynamic: true, Point3: 34), Rt: new(0, 75, "quick"))
        };
        store.SaveProfile(pad, mixed);
        store.SaveDualSense(pad, ds);
        var reload = new ProfileStore(directory);
        Assert.Equal(ds.Sticks, reload.LoadDualSense(pad).Sticks);
        Assert.Equal(mixed.Rack.Mixer, reload.LoadProfile(pad).Rack!.Mixer);
        reload.SaveProfile(pad, original);
        reload.SaveDualSense(pad, ProfileStore.DefaultDualSense());
        var audio = Assert.IsType<Profile>(reload.LoadBackup(pad, "audio"));
        var bridge = Assert.IsType<DualSenseProfile>(reload.LoadBackup(pad, "dualsense"));
        Assert.Equal(ds.Sticks, bridge.Sticks);
        Assert.Equal(mixed.Rack.Mixer, audio.Rack!.Mixer);
        Assert.Equal(85, audio.Rack.Nodes![0].Gain);
        Assert.Null(reload.LoadProfile(pad).Rack);
        Assert.Null(reload.LoadDualSense(pad).Sticks);
    }

    [Fact]
    public void LegacyContinuousProfileLoadsWithoutOverwritingSwitches()
    {
        var pad = device with { Pid = "5173" };
        var store = new ProfileStore(directory);
        var path = Path.Combine(directory, "5173.json");
        var old = new Profile(Shoulder: true, Grip: false, Trigger: true, TriggerPress: true);
        JsonStore.Write(path, old);
        var repaired = store.LoadProfile(pad);
        Assert.True(repaired.GripOnly);
        Assert.Equal(new NativeChannels(true, false, false, true, true), repaired.PreviousChannels);
        Assert.Throws<InvalidOperationException>(() => store.SaveProfile(pad, old));
        Assert.Equal(old, JsonStore.Read<Profile>(path));
        store.SaveProfile(pad, repaired);
        Assert.Equal(repaired, store.LoadProfile(pad));
        var imported = store.ImportPresets(pad, System.Text.Json.JsonSerializer.Serialize(new[] { new NamedPreset("旧配置", old) }));
        Assert.Equal(repaired, Assert.Single(imported.Presets).Settings);
        Assert.Equal(repaired, Assert.Single(store.LoadPresets(pad)).Settings);
    }

    [Fact]
    public void GameGainsAreIndependentAndZeroOverridesLegacyFallback()
    {
        var store = new ProfileStore(directory);
        var gains = new Dictionary<string, int>
        {
            ["game-process"] = 7,
            [ProfileStore.GainKey("game-process:A.exe", "first")] = 0,
            [ProfileStore.GainKey("game-process:A.exe", "second")] = -6,
            [ProfileStore.GainKey("game-process:B.exe", null)] = 12
        };
        store.SaveOptions(new AppOptions(PlaybackGains: gains));
        var restored = store.LoadOptions().PlaybackGains!;
        Assert.Equal(0, ProfileStore.PlaybackGain(restored, "game-process:a.exe:first"));
        Assert.Equal(-6, ProfileStore.PlaybackGain(restored, "game-process:A.exe:second"));
        Assert.Equal(12, ProfileStore.PlaybackGain(restored, "game-process:b.exe"));
        Assert.Equal(7, ProfileStore.PlaybackGain(restored, "game-process:C.exe"));
        Assert.Equal(0, ProfileStore.PlaybackGain(restored, "default"));
    }

    public void Dispose()
    {
        if (Directory.Exists(directory)) Directory.Delete(directory, recursive: true);
    }

    [Fact]
    public void DamagedProfilePreservesOriginalAndRecoversLastGoodVersion()
    {
        var store = new ProfileStore(directory);
        var pad = device with { Pid = "5173" };
        var profile = ProfileStore.DefaultProfile(pad);
        store.SaveProfile(pad, profile);
        store.SaveProfile(pad, profile with { GripGain = 12 });
        Assert.Equal(profile, store.LoadBackup(pad, "audio"));
        var path = Path.Combine(directory, "5173.json");
        File.WriteAllText(path, "{ bad");
        Assert.Throws<InvalidDataException>(() => store.SaveProfile(pad, profile));
        Assert.Equal(profile, store.LoadProfile(pad));
        Assert.Equal("{ bad", File.ReadAllText(Assert.Single(Directory.GetFiles(directory, "*.corrupt"))));
        Assert.Equal(profile, JsonStore.Read<Profile>(path));
        Assert.True(File.Exists(Path.Combine(directory, "configuration.log")));
    }

    [Fact]
    public void BackupLookupFollowsCompatibleIdsAndLegacyProfile()
    {
        var store = new ProfileStore(directory);
        var oldPad = device with { Pid = "5173" };
        var currentPad = device with { Pid = "5174" };
        var first = ProfileStore.DefaultProfile(oldPad);
        store.SaveProfile(oldPad, first);
        store.SaveProfile(oldPad, first with { GripGain = 21 });
        Assert.Equal(first, store.LoadBackup(currentPad, "audio"));

        string legacyDirectory = Path.Combine(Path.GetTempPath(), "bt-haptics-tests", Guid.NewGuid().ToString("N"));
        try
        {
            var legacyStore = new ProfileStore(legacyDirectory);
            JsonStore.Write(Path.Combine(legacyDirectory, "profile.json"), first);
            JsonStore.Write(Path.Combine(legacyDirectory, "profile.json"), first with { GripGain = 33 });
            Assert.Equal(first, legacyStore.LoadBackup(currentPad, "audio"));
        }
        finally
        {
            if (Directory.Exists(legacyDirectory)) Directory.Delete(legacyDirectory, recursive: true);
        }
    }

    [Fact]
    public void SuccessfulWriteClearsMatchingWarningAndRotatesLog()
    {
        Directory.CreateDirectory(directory);
        string path = Path.Combine(directory, "warning-case.json");
        File.WriteAllText(path, "{ bad");
        Assert.Null(JsonStore.Read<Profile>(path));
        Assert.Contains("warning-case.json", JsonStore.LastWarning);
        JsonStore.Write(path, new Profile());
        Assert.DoesNotContain("warning-case.json", JsonStore.LastWarning ?? "");

        string log = Path.Combine(directory, "configuration.log");
        if (File.Exists(log)) File.Delete(log);
        File.WriteAllText(log, new string('x', 256 * 1024));
        string damaged = Path.Combine(directory, "warning-rotate.json");
        File.WriteAllText(damaged, "{ bad");
        Assert.Null(JsonStore.Read<Profile>(damaged));
        Assert.True(File.Exists(log + ".1"));
        JsonStore.Write(damaged, new Profile());
    }

    [Fact]
    public void LockedOptionsAreNeverReplacedByDefaults()
    {
        var store = new ProfileStore(directory);
        store.SaveOptions(new AppOptions(Theme: "dark"));
        using (File.Open(Path.Combine(directory, "app-options.json"), FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            Assert.Throws<IOException>(() => store.LoadOptions());
            Assert.Throws<IOException>(() => store.SaveOptions(new()));
        }
        Assert.Equal("dark", store.LoadOptions().Theme);
    }

    [Fact]
    public void PresetImportChecksTheTagBeforeMerging()
    {
        var store = new ProfileStore(directory);
        var tag = ProfileStore.GetETag(store.LoadPresets(device));
        store.ImportPresets(device, """[{"name":"one","settings":{}}]""", tag);
        Assert.Throws<ConfigurationConflictException>(() =>
            store.ImportPresets(device, """[{"name":"two","settings":{}}]""", tag));
        Assert.Equal("one", Assert.Single(store.LoadPresets(device)).Name);
        store.SaveProfile(device, ProfileStore.DefaultProfile(device));
        Assert.True(store.LoadProfile(device).GripOnly);
    }

    [Fact]
    public void SaveAndLoad_RoundTripsProfileAndPresets()
    {
        ProfileStore store = new(directory);
        Profile profile = new() { ShoulderGain = 72, AudioResponse = "adaptive", GamePreset = "pbz-exe" };

        store.SaveProfile(device, profile);
        store.SavePresets(device, [new NamedPreset(" cinematic ", profile)]);

        Assert.Equal(72, store.LoadProfile(device).ShoulderGain);
        var preset = Assert.Single(store.LoadPresets(device));
        Assert.Equal("cinematic", preset.Name);
        Assert.Equal("pbz-exe", preset.Settings.GamePreset);
    }

    [Fact]
    public void LoadProfile_MissingOrCorruptFileReturnsDefaults()
    {
        ProfileStore store = new(directory);
        Directory.CreateDirectory(directory);
        File.WriteAllText(Path.Combine(directory, device.Pid + ".json"), "{ broken");

        Assert.Equal(65, store.LoadProfile(device).ShoulderGain);
    }

    [Fact]
    public void SavePresets_ConcurrentEditReturnsNullOnVersionMismatch()
    {
        ProfileStore store = new(directory);
        store.SavePresets(device, [new NamedPreset("first", new Profile())]);
        string tag = ProfileStore.GetETag(store.LoadPresets(device));
        store.SavePresets(device, [new NamedPreset("second", new Profile())]);

        Assert.Null(store.SavePresets(device, [new NamedPreset("third", new Profile())], tag));
        Assert.Equal("second", Assert.Single(store.LoadPresets(device)).Name);
    }

    [Fact]
    public void ImportPresets_MergesWithoutDuplicatesAndAcceptsLegacyArrays()
    {
        ProfileStore store = new(directory);
        store.SavePresets(device, [new NamedPreset("keep", new Profile())]);
        string json = """[{"name":"KEEP","settings":{"shoulderGain":10}},{"name":"new","settings":{"shoulderGain":90}}]""";

        PresetImportResult result = store.ImportPresets(device, json);

        Assert.Equal(1, result.Imported);
        var presets = store.LoadPresets(device);
        Assert.Equal(2, presets.Count);
        Assert.Equal(90, presets.Single(preset => preset.Name == "new").Settings.ShoulderGain);
    }

    [Fact]
    public void ImportPresets_RejectsInvalidVersionAndDeduplicatesNames()
    {
        ProfileStore store = new(directory);

        Assert.Throws<InvalidDataException>(() => store.ImportPresets(device, """{"version":2,"presets":[]}"""));
        string duplicates = """[{"name":"same","settings":{}},{"name":"SAME","settings":{}}]""";
        PresetImportResult result = store.ImportPresets(device, duplicates);

        Assert.Equal(1, result.Imported);
        Assert.Equal("same", Assert.Single(result.Presets).Name);
    }

    [Fact]
    public void ImportPresets_CapsPresetCount()
    {
        ProfileStore store = new(directory);
        List<NamedPreset> presets = Enumerable.Range(0, 200)
            .Select(index => new NamedPreset($"preset-{index}", new Profile())).ToList();
        store.SavePresets(device, presets);

        Assert.Throws<InvalidDataException>(() => store.ImportPresets(device,
            """[{"name":"overflow","settings":{}}]"""));
    }

    [Fact]
    public void NormalizeDualSense_ClampsGainsAndDefaultsMissingEnabledFlags()
    {
        DualSenseProfile input = new DualSenseProfile([500, -10, 300, 0], [true]);
        Assert.Equal(500, input.Gains[0]);
        DualSenseProfile profile = ProfileStore.NormalizeDualSense(input);

        Assert.Equal(new[] { 100, 0, 200, 0 }, profile.Gains);
        Assert.Equal(new[] { true, true, true, true }, profile.Enabled);
    }

    [Fact]
    public void NormalizePlaybackGains_RemovesZeroAndClampsToDecibelRange()
    {
        Dictionary<string, int> gains = ProfileStore.NormalizePlaybackGains(new Dictionary<string, int>
        {
            ["game"] = 99, ["silent"] = 0
        });

        Assert.Equal(24, gains["game"]);
        Assert.False(gains.ContainsKey("silent"));
    }
}
