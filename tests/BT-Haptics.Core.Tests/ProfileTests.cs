using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class ProfileTests : IDisposable
{
    private readonly DirectoryInfo dataDirectory = Directory.CreateTempSubdirectory("bt-profile-tests-");
    private ProfileStore TestStore() => new(dataDirectory.FullName);
    public void Dispose() => dataDirectory.Delete(recursive: true);
    [Fact]
    public void NormalizeClampsUnsafeValuesAndDropsInvalidCurves()
    {
        Profile profile = new(
            ShoulderGain: 500,
            GripGain: -20,
            Sensitivity: 1,
            ShoulderThreshold: 200,
            Channels:
            [
                new ChannelTuning(500, 1, -4, [1, 2, 3], Points: [[0, 0], [0.005, 1], [1, 1]]),
                null, null, null, null, null
            ]);

        Profile normalized = profile.Normalized();

        Assert.Equal(100, normalized.ShoulderGain);
        Assert.Equal(0, normalized.GripGain);
        Assert.Equal(10, normalized.Sensitivity);
        Assert.Equal(100, normalized.ShoulderThreshold);
        Assert.Equal(100, normalized.Channels![0]!.Gain);
        Assert.Equal(10, normalized.Channels[0]!.Sensitivity);
        Assert.Equal(0, normalized.Channels[0]!.Threshold);
        Assert.Null(normalized.Channels[0]!.Points);
    }

    [Fact]
    public void FrequencyCurveResamplesExtendedPoints()
    {
        double[][] points = [[0, 0], [0.5, 1], [1, 0]];

        int[] bands = FrequencyCurve.Resample(points);

        Assert.Equal(0, bands[0]);
        Assert.Equal(100, bands[3]);
        Assert.Equal(0, bands[6]);
        Assert.True(FrequencyCurve.ValidPoints(points));
        Assert.False(FrequencyCurve.ValidPoints([[0, 0], [0.001, 1], [1, 1]]));
    }

    [Fact]
    public void DualSenseNormalizationUsesSafeDefaultsAndLimits()
    {
        DualSenseProfile normalized = ProfileStore.NormalizeDualSense(
            new DualSenseProfile([500, -1, 300, 20], [false, true, false, true]));

        Assert.Equal([100, 0, 200, 20], normalized.Gains);
        Assert.Equal([false, true, false, true], normalized.Enabled);
    }

    [Fact]
    public void TriggerOverridesUseHardwareLimitsAndPreserveAudioCurve()
    {
        double[][] points = [[0, 0], [0.5, 1], [1, 0]];
        Profile profile = new(Kick: 35, Channels: [null, null, null, null,
            new ChannelTuning(42, 135, 15, [5, 10, 15, 20, 25, 30, 35], Kick: 27, Points: points, Travel: 40), null],
            Triggers: new TriggerOverrides(Left: new TriggerTuning(90, 45, 50, 0, 70)));
        var linear = new DeviceInfo("5195", "receiver", "ready", true, "linear", false);
        var force = new DeviceInfo("5173", "receiver", "ready", true, "force", true);

        ChannelTuning leftLinear = profile.OutputChannel(linear, 4);
        ChannelTuning leftForce = profile.OutputChannel(force, 4);
        Assert.Equal((90, 90, 70), (leftLinear.Gain, leftLinear.Kick, leftLinear.Travel));
        Assert.Equal((42, 60, 36, 40, 1), (leftForce.Gain, leftForce.Kick, leftForce.Base, leftForce.Start, leftForce.Frequency));
        Assert.Equal((135, 15), (leftForce.Sensitivity, leftForce.Threshold));
        Assert.Same(points, leftLinear.Points);
        Assert.Equal(35, profile.OutputChannel(linear, 5).Kick);
    }

    [Fact]
    public void LegacyTriggerDefaultsAndExplicitFollowSharedRemainDistinct()
    {
        var device = new DeviceInfo("5195", "receiver", "ready", true, "linear", false);
        var previous = new ChannelTuning(25, 80, 12, Kick: 45, Travel: 40);
        Profile legacy = new(Kick: 30, Channels: [null, null, null, null, previous, null]);
        Assert.Equal(previous, legacy.OutputChannel(device, 4));

        Profile follow = legacy with { Triggers = new TriggerOverrides(Left: new TriggerTuning(0, FollowShared: true)) };
        ChannelTuning left = follow.OutputChannel(device, 4);
        Assert.Equal((30, 30, 9, 80, 12), (left.Gain, left.Kick, left.Travel, left.Sensitivity, left.Threshold));
    }

    [Fact]
    public void ProfileNormalizationUsesForceTriggerHardwareLimits()
    {
        var force = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        Profile profile = new Profile(
            Base: 999,
            Kick: 100,
            Start: 999,
            Frequency: 0,
            Channels: [null, null, null, null, new ChannelTuning(42, 135, 15, Base: 999, Kick: 100, Start: 999, Frequency: 0), null],
            Triggers: new TriggerOverrides(Left: new TriggerTuning(100, 999, 999, 0))).Normalized(force);

        Assert.Equal((36, 60, 40, 1), (profile.Base, profile.Kick, profile.Start, profile.Frequency));
        Assert.Equal((36, 60, 40, 1), (profile.Channels![4]!.Base, profile.Channels[4]!.Kick, profile.Channels[4]!.Start, profile.Channels[4]!.Frequency));
        Assert.Equal(60, profile.Triggers!.Left!.Strength);
    }

    [Fact]
    public void GripOnlyDeviceDoesNotApplyForceTriggerLimitsToUnavailableTriggers()
    {
        var gripOnly = new DeviceInfo("5128", "bluetooth", "grip", true, "grip", false);
        Profile profile = new Profile(Triggers: new TriggerOverrides(Left: new TriggerTuning(90, 9, 12, 0, 9)));
        TriggerTuning trigger = profile.Normalized(gripOnly).Triggers!.Left!;

        Assert.Equal(90, trigger.Strength);
    }

    [Fact]
    public void OutputChannelClampsLegacyForceTriggerValuesWithoutExplicitNormalization()
    {
        var force = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        Profile profile = new(Channels: [null, null, null, null,
            new ChannelTuning(42, 135, 15, Base: 999, Kick: 100, Start: 999, Frequency: 0), null]);

        ChannelTuning output = profile.OutputChannel(force, 4);

        Assert.Equal((42, 60, 36, 40, 1), (output.Gain, output.Kick, output.Base, output.Start, output.Frequency));
    }

    [Fact]
    public void PlaybackGainNormalizationClampsValuesAndDropsZeroEntries()
    {
        Dictionary<string, int> gains = ProfileStore.NormalizePlaybackGains(
            new Dictionary<string, int> { ["endpoint-a"] = 999, ["endpoint-b"] = -999, ["zero"] = 0, [""] = 5 });

        Assert.Equal(24, gains["endpoint-a"]);
        Assert.Equal(-24, gains["endpoint-b"]);
        Assert.False(gains.ContainsKey("zero"));
        Assert.Equal(2, gains.Count);
    }

    [Fact]
    public void PresetNormalizationEnforcesCountNamesAndDeviceRanges()
    {
        var force = new DeviceInfo("5173", "receiver", "ready", true, "force", true);
        List<NamedPreset> tooMany = Enumerable.Range(0, 201)
            .Select(index => new NamedPreset($"Preset {index}", new Profile())).ToList();
        Assert.Throws<InvalidDataException>(() => ProfileStore.NormalizePresets(force, tooMany));
        Assert.Throws<InvalidDataException>(() => ProfileStore.NormalizePresets(force,
            [new NamedPreset(new string('x', 41), new Profile())]));
        Assert.Throws<InvalidDataException>(() => ProfileStore.NormalizePresets(force,
            [new NamedPreset("same", new Profile()), new NamedPreset("SAME", new Profile())]));

        List<NamedPreset> normalized = ProfileStore.NormalizePresets(force,
            [new NamedPreset("valid", new Profile(Base: 999, Kick: 100, Start: 999, Frequency: 0))]);
        Assert.Equal((36, 60, 40, 1), (normalized[0].Settings.Base, normalized[0].Settings.Kick,
            normalized[0].Settings.Start, normalized[0].Settings.Frequency));
    }

    [Fact]
    public void PlaybackGainCannotBeAppliedWithoutAnActiveEndpoint()
    {
        var session = new HapticSession(null!, TestStore());

        Assert.False(session.SetPlaybackGain(12));
    }

    [Fact]
    public void OversizedLegacyPresetListCanShrinkOneEntryAtATime()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-haptics-presets-");
        var device = new DeviceInfo(Path.Combine(directory.FullName, "5173"), "receiver", "ready", true, "force", true);
        var store = TestStore();
        string path = AppPaths.PresetsPath(device.Pid);
        List<NamedPreset> presets = Enumerable.Range(0, 202)
            .Select(index => new NamedPreset($"Preset {index}", new Profile())).ToList();
        try
        {
            JsonStore.Write(path, presets);
            store.SavePresets(device, presets.Skip(1).ToList());
            Assert.Equal(201, store.LoadPresets(device).Count);

            Assert.Throws<InvalidDataException>(() => store.SavePresets(device, presets));
            Assert.Equal(201, store.LoadPresets(device).Count);
        }
        finally
        {
            File.Delete(path);
            directory.Delete();
        }
    }

    [Fact]
    public void StalePresetListCannotOverwriteAnotherWindowsSave()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-haptics-presets-");
        var device = new DeviceInfo(Path.Combine(directory.FullName, "5173"), "receiver", "ready", true, "force", true);
        var store = TestStore();
        try
        {
            List<NamedPreset> initial = store.SavePresets(device, [new NamedPreset("Existing", new Profile())]);
            string tag = ProfileStore.GetETag(initial);
            List<NamedPreset>? first = store.SavePresets(device, [..initial, new NamedPreset("First window", new Profile())], tag);
            Assert.NotNull(first);
            Assert.NotEqual(tag, ProfileStore.GetETag(first));

            Assert.Null(store.SavePresets(device, [..initial, new NamedPreset("Second window", new Profile())], tag));
            Assert.Equal(["Existing", "First window"], store.LoadPresets(device).Select(preset => preset.Name));
        }
        finally
        {
            File.Delete(AppPaths.PresetsPath(device.Pid));
            directory.Delete();
        }
    }

    [Fact]
    public void ExistingLongPresetNamesSurviveDeletesAndCanBeRepairedIndividually()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-haptics-presets-");
        var device = new DeviceInfo(Path.Combine(directory.FullName, "5173"), "receiver", "ready", true, "force", true);
        var store = TestStore();
        string first = new('a', 41);
        string second = new('b', 42);
        try
        {
            JsonStore.Write(AppPaths.PresetsPath(device.Pid), new NamedPreset[]
                { new("Short", new Profile()), new(first, new Profile()), new(second, new Profile()) });

            List<NamedPreset> loaded = store.LoadPresets(device);
            List<NamedPreset> remaining = store.SavePresets(device, loaded.Skip(1).ToList());
            Assert.Equal([first, second], remaining.Select(preset => preset.Name));
            store.SavePresets(device, [remaining[0] with { Name = "Renamed" }, remaining[1]]);
            Assert.Equal(["Renamed", second], store.LoadPresets(device).Select(preset => preset.Name));
            Assert.Throws<InvalidDataException>(() => store.SavePresets(device,
                [..store.LoadPresets(device), new NamedPreset(new string('c', 43), new Profile())]));
        }
        finally
        {
            File.Delete(AppPaths.PresetsPath(device.Pid));
            directory.Delete();
        }
    }
}
