// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class ProfileTests
{
    private static DeviceInfo Device(string pid = "5173") => new(pid, "usb", "ready", true, @"\\?\USB#VID_20BC", true);

    [Fact]
    public async Task SlowProfilePersistenceDoesNotBlockStatus()
    {
        var session = new HapticSession(new EngineResources(), new ProfileStore(Path.GetTempPath()));
        using var entered = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        var saving = Task.Run(() => session.UpdateProfile("5173", ProfileStore.DefaultProfile(Device()), () =>
        {
            entered.Set();
            release.Wait(TimeSpan.FromSeconds(5));
        }));
        try
        {
            Assert.True(entered.Wait(TimeSpan.FromSeconds(2)));
            var status = await Task.Run(session.GetStatus).WaitAsync(TimeSpan.FromSeconds(2));
            Assert.Equal("stopped", status.State);
        }
        finally { release.Set(); }
        Assert.True(await saving);
    }

    [Fact]
    public void AudioMixSharesOneSourceAndClampsTheRatio()
    {
        var profile = new Profile(AudioResponse: "rhythm", Grip: true, AudioGrip: true, BlendEnabled: true);
        var bytes = HapticSession.PreviewSettings(profile, "rhythm");
        Assert.Equal(1, BitConverter.ToInt32(bytes, SettingsLayout.GRIP));
        Assert.Equal(8192 | 4096 | 1024 | (50 << 16), BitConverter.ToInt32(bytes, SettingsLayout.SOUND_FLAGS));
        Assert.Equal(100, (profile with { AdaptiveShare = 101 }).Normalized().AdaptiveShare);
        Assert.Equal(0, (profile with { AdaptiveShare = -1 }).Normalized().AdaptiveShare);
        Assert.Equal(0, (profile with { AudioResponse = "forza" }).SoundFlags);
    }

    [Fact]
    public void SplitRoutingKeepsIndependentTriggersOnlyAndFocusIsOptional()
    {
        var profile = new Profile(AudioResponse: "rhythm", Grip: true, AudioGrip: false,
            MixGrip: true, Trigger: true, AdaptiveTriggers: true);
        var mixed = profile.Normalized(Device());
        var bytes = HapticSession.PreviewSettings(mixed, "rhythm");
        Assert.Equal(1, BitConverter.ToInt32(bytes, 0));
        Assert.Equal(0, BitConverter.ToInt32(bytes, 4));
        Assert.Equal(1, BitConverter.ToInt32(bytes, 8));
        Assert.Equal(4096 | 1024, BitConverter.ToInt32(bytes, 360));
        Assert.Equal(4096, (mixed with { FocusEffects = false }).SoundFlags);
        var four = Device("5194") with { Shoulders = false };
        var shared = profile.Normalized(four);
        Assert.False(shared.Trigger || shared.AdaptiveTriggers || shared.Shoulder);
        Assert.True((profile with { Grip = false }).Normalized(four).Trigger);
    }

    [Fact]
    public void AdaptiveEffectsPreserveOldFlagsAndNormalizeBeforePacking()
    {
        Profile old = new(AudioResponse: "adaptive", AdaptiveTriggers: true, AdaptiveResistance: true);
        Assert.Equal(8, old.AdaptiveFlags);
        var profile = (old with { Effects = new(-1, 23, 50, 76, 0, true) }).Normalized();
        Assert.Equal(new EffectMix(0,25,50,75,0,true), profile.Effects);
        Assert.Equal(8 | 20<<4 | 15<<9 | 10<<14 | 5<<19 | 20<<24 | 1<<29, profile.AdaptiveFlags);
        Assert.Equal(0, (profile with { AudioResponse = "rhythm" }).AdaptiveFlags);
    }

    [Fact]
    public void TelemetryUsesNativeChannelsWithoutInheritingAudioResistance()
    {
        var profile = new Profile(AudioResponse: "forza", Trigger: true, AdaptiveResistance: true,
            AdaptiveTriggers: false, Effects: new(Impact: 50)).Normalized(Device());
        Assert.Equal("forza", profile.AudioResponse);
        Assert.True(profile.TriggersActive);
        Assert.Equal(10 << 4, profile.AdaptiveFlags);
        Assert.Equal(100, profile.OutputChannel(Device(), 4).Gain);
    }

    [Theory]
    [InlineData("rhythm", 0)]
    [InlineData("rhythm", 30)]
    [InlineData("adaptive", 0)]
    [InlineData("adaptive", 60)]
    public void TriggerGainCannotAttenuateIndependentForce(string response, int strength)
    {
        var profile = new Profile(AudioResponse: response, Kick: strength, Trigger: true, AdaptiveTriggers: true,
            Triggers: new(new(15), new(0, FollowShared: true)));
        var left = profile.OutputChannel(Device(), 4);
        var right = profile.OutputChannel(Device(), 5);
        Assert.Equal((100, 15), (left.Gain, left.Kick));
        Assert.Equal((100, strength), (right.Gain, right.Kick));
    }

    [Fact]
    public void FollowingTriggerResponsePreservesCurveAndSideStrength()
    {
        var channel = new ChannelTuning(20, 70, 12, [90, 75, 20, 0, 0, 0, 0], Kick: 18);
        var profile = new Profile(AudioResponse: "rhythm", Trigger: true, TriggerSensitivity: 150, TriggerThreshold: 45,
            Channels: [null, null, null, null, channel with { FollowTriggerResponse = true }, channel]);
        var left = profile.OutputChannel(Device(), 4);
        var right = profile.OutputChannel(Device(), 5);
        Assert.Equal((150, 45, 18, 100), (left.Sensitivity, left.Threshold, left.Kick, left.Gain));
        Assert.Equal(channel.Curve, left.Curve);
        Assert.Equal((70, 12), (right.Sensitivity, right.Threshold));
    }

    [Fact]
    public void RejectIncompatibleUpdatesBeforePersisting()
    {
        var session = new HapticSession(new EngineResources(), new ProfileStore(Path.GetTempPath()));
        var valid = new Profile(Grip: true, AudioGrip: true, Shoulder: false);
        int writes = 0;
        foreach (var invalid in new[] { valid with { Shoulder = true }, valid with { Trigger = true },
            valid with { Grip = false }, valid with { AudioGrip = false } })
            Assert.Throws<InvalidOperationException>(() => session.UpdateProfile("5173", invalid, () => writes++));
        Assert.Equal(0, writes);
        Assert.Throws<InvalidOperationException>(() => session.UpdateProfile("5173", valid, () => writes++,
            expectedSession: Guid.NewGuid()));
        Assert.Equal(0, writes);
        Assert.True(session.UpdateProfile("5173", valid, () => writes++));
        Assert.Equal(1, writes);
    }

    [Fact]
    public void DriverInstallationIsIndependentOfControllerReadinessAndCli()
    {
        var disabled = DriverManager.PreviewStatus(0, false, false, true, true);
        Assert.True(disabled.UsbInstalled);
        Assert.True(disabled.HidHideInstalled);
        Assert.False(disabled.HidHideCliAvailable);
        Assert.False(disabled.PreviewReady);
        var missing = DriverManager.PreviewStatus(0, false, true, false, false);
        Assert.False(missing.UsbInstalled);
        Assert.False(missing.HidHideInstalled);
        Assert.True(missing.HidHideCliAvailable);
        var unknown = DriverManager.PreviewStatus(null, false, false);
        Assert.Null(unknown.UsbInstalled);
        Assert.Null(unknown.HidHideInstalled);
        Assert.False(unknown.UsbReady);
        Assert.True(DriverManager.PreviewStatus(2, false, false).UsbInstalled);
    }

    [Fact]
    public void PreviewOnlyChecksIsolationToolWhenRequested()
    {
        var native = DriverManager.PreviewStatus(1, false, false);
        Assert.True(native.UsbReady);
        Assert.True(native.PreviewReady);
        Assert.False(DriverManager.PreviewStatus(1, true, false).PreviewReady);
        Assert.False(DriverManager.PreviewStatus(1, true, true).PreviewReady);
        Assert.False(DriverManager.PreviewStatus(1, true, true, true, false).PreviewReady);
        Assert.False(DriverManager.PreviewStatus(1, true, false, true, true).PreviewReady);
        Assert.True(DriverManager.PreviewStatus(1, true, true, true, true).PreviewReady);
        Assert.False(native.CanInstall);
        Assert.DoesNotContain("HidHide", native.Message);
        Assert.Contains("仍可见", native.Message);
        var isolated = DriverManager.PreviewStatus(2, true, false);
        Assert.False(isolated.UsbReady);
        Assert.Contains("未找到 HidHide", isolated.Message);
        Assert.Contains("冲突", isolated.Message);
    }

    [Fact]
    public void Normalized_ClampsGainsAndEnforcesForceTriggerLimits()
    {
        Profile profile = new Profile() { ShoulderGain = 900, GripGain = -5, Sensitivity = 9000, Base = 100, Frequency = 100 }
            .Normalized(Device());

        Assert.Equal(100, profile.ShoulderGain);
        Assert.Equal(0, profile.GripGain);
        Assert.Equal(250, profile.Sensitivity);
        Assert.Equal(36, profile.Base);
        Assert.Equal(63, profile.Frequency);
    }

    [Fact]
    public void Normalized_FallsBackToContinuousForUnknownResponse()
    {
        Assert.Equal("continuous", new Profile { AudioResponse = "unknown" }.Normalized().AudioResponse);
        Assert.Equal("rhythm", new Profile { AudioResponse = "rhythm" }.Normalized().AudioResponse);
    }

    [Fact]
    public void Normalized_RejectsUnsafeGamePresetNames()
    {
        Assert.Null(new Profile { GamePreset = "../escape" }.Normalized().GamePreset);
        Assert.Null(new Profile { GamePreset = "bad name" }.Normalized().GamePreset);
        Assert.Equal("pbz-exe", new Profile { GamePreset = "pbz-exe" }.Normalized().GamePreset);
    }

    [Fact]
    public void FrequencyCurve_RejectsNonMonotonicAndOutOfRangePoints()
    {
        Assert.True(FrequencyCurve.ValidPoints([[0, 0], [0.5, 1], [1, 0]]));
        Assert.False(FrequencyCurve.ValidPoints([[0, 0], [0.004, 1], [1, 0]]));
        Assert.False(FrequencyCurve.ValidPoints([[0, 0], [0.5, 2], [1, 0]]));
        Assert.False(FrequencyCurve.ValidPoints([[0, 0], [0.5, 1]]));
    }

    [Fact]
    public void FrequencyCurve_ResamplesSevenBandsWithinRange()
    {
        int[] bands = FrequencyCurve.Resample([[0, 0], [0.5, 1], [1, 0]]);

        Assert.Equal(7, bands.Length);
        Assert.Equal(0, bands[0]);
        Assert.Equal(100, bands[3]);
        Assert.Equal(0, bands[6]);
        Assert.All(bands, value => Assert.InRange(value, 0, 100));
    }

    [Fact]
    public void EffectiveSuppression_UsesExplicitBgmValueOverLegacyFlags()
    {
        Assert.False(new Profile { GripBgm = true, Bgm = false }.EffectiveBgm());
        Assert.True(new Profile { ShoulderBgm = true }.EffectiveBgm());
        Assert.Equal(60, new Profile { Dialogue = true }.EffectiveDialogueStrength());
        Assert.Equal(0, new Profile { Dialogue = true, DialogueStrength = 0 }.EffectiveDialogueStrength());
    }
}
