using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class ProfileTests
{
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
        Assert.Same(previous, legacy.OutputChannel(device, 4));

        Profile follow = legacy with { Triggers = new TriggerOverrides(Left: new TriggerTuning(0, FollowShared: true)) };
        ChannelTuning left = follow.OutputChannel(device, 4);
        Assert.Equal((30, 30, 9, 80, 12), (left.Gain, left.Kick, left.Travel, left.Sensitivity, left.Threshold));
    }
}
