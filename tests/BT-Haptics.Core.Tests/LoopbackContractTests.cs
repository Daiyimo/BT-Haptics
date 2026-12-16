// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using BTHaptics.BridgeProtocol;
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class LoopbackContractTests
{
    [Fact]
    public void OnlyPrivateVersionedGuidNamesAreAccepted()
    {
        Assert.True(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + Guid.NewGuid().ToString("N")));
        Assert.False(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + "../test"));
        Assert.False(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + Guid.NewGuid().ToString("D")));
        Assert.False(LoopbackContract.ValidMapName(@"Local\AudioRumble-DS-" + Guid.NewGuid().ToString("N")));
    }

    [Fact]
    public void HardwareAndSoftwareMapsAreNotInterchangeable()
    {
        string id = Guid.NewGuid().ToString("N");
        Assert.True(LoopbackContract.ValidMapName(LoopbackContract.NativePrefix + id, true));
        Assert.False(LoopbackContract.ValidMapName(LoopbackContract.NativePrefix + id));
        Assert.False(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + id, true));
    }

    [Theory]
    [InlineData("5173")]
    [InlineData("5174")]
    public void DefaultRhythmSeparatesThreeStereoPairsAndPreservesCustomEq(string pid)
    {
        var pad = new DeviceInfo(pid, "unknown", "ready", true, "test", true);
        var profile = ProfileStore.DefaultProfile(pad);
        Assert.True(profile.Shoulder && profile.Grip && profile.AudioGrip && profile.TriggersActive);
        var output = Enumerable.Range(0, 6).Select(i => profile.OutputChannel(pad, i)).ToArray();
        for (int i = 0; i < 6; i += 2)
        {
            Assert.Equal(output[i].Curve, output[i + 1].Curve);
            Assert.True(output[i].Gain > 0 && output[i + 1].Gain > 0);
        }
        Assert.True(output[2].Curve![0] > output[0].Curve![0]);
        Assert.True(output[0].Curve![3] > output[4].Curve![3]);
        Assert.True(output[4].Kick > 0 && output[4].Base == 0);
        var custom = profile with { Channels = [output[0] with { Curve = new int[7] }, null, null, null, null, null] };
        Assert.Equal(new int[7], custom.OutputChannel(pad, 0).Curve);
    }

    [Fact]
    public void HardwareRequiresOneFreshMatchingController()
    {
        var pad = new DeviceInfo("5173", "unknown", "ready", true, @"\\?\hid#vid_20bc&pid_5173&mi_02#1", true);
        Assert.Same(pad, StudioService.SelectBridgeTarget([pad]));
        var other = pad with { Pid = "5174", Path = pad.Path.Replace("5173", "5174") };
        Assert.Same(other, StudioService.SelectBridgeTarget([pad, other], other.Id));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([pad, other], "unplugged"));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([pad, pad with { Path = pad.Path + "2" }], pad.Id));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([]));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([pad, pad]));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([pad with { Input = false }]));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([pad with { SessionAttached = true }]));
        Assert.Throws<InvalidOperationException>(() => StudioService.SelectBridgeTarget([pad with { Pid = "5174" }]));
    }

    [Fact]
    public void ExperimentalControlsAreOptInAndVersioned()
    {
        var defaults = ProfileStore.NormalizeDualSense(null);
        Assert.False(defaults.MotionEnabled || defaults.TouchEnabled || defaults.TriggerEffects);
        var changed = ProfileStore.NormalizeDualSense(defaults with
        {
            Gains = [-1, 105, 250, 65], TouchEnabled = true, MotionEnabled = true, TriggerEffects = true
        });
        Assert.Equal(new[] { 0, 100, 200, 65 }, changed.Gains);
        Assert.True(changed.MotionEnabled && changed.TouchEnabled && changed.TriggerEffects);
        Assert.NotEqual(ProfileStore.GetETag(defaults), ProfileStore.GetETag(defaults with { TouchEnabled = true }));
        Assert.NotEqual(ProfileStore.GetETag(defaults), ProfileStore.GetETag(defaults with { TriggerEffects = true }));
    }

    [Fact]
    public void RateUsesVirtualWritesOnly()
    {
        Assert.Equal(250d, HapticSession.ParseVirtualReportRate("INPUT_RATE elapsed_ms=1200 ds_writes=300"));
        Assert.Null(HapticSession.ParseVirtualReportRate("INPUT_RATE elapsed_ms=0 ds_writes=300"));
    }

    [Theory]
    [InlineData(0, true)]
    [InlineData(1499, true)]
    [InlineData(1500, false)]
    [InlineData(-1, false)]
    public void LeaseHandlesTickWrap(int elapsed, bool expected)
    {
        const int previous = int.MaxValue - 400;
        Assert.Equal(expected, LoopbackContract.HasLease(unchecked(previous + elapsed), previous));
    }

    [Fact]
    public void LiveLeaseUsesCallerOrderedValuesWithoutAConcurrentRenewalFalseNegative()
    {
        Assert.True(LoopbackContract.HasLiveLease(1000, 1000));
        Assert.True(LoopbackContract.HasLiveLease(1000, 2499));
        Assert.False(LoopbackContract.HasLiveLease(1000, 2500));
        Assert.False(LoopbackContract.HasLiveLease(1001, 1000));
    }
}
