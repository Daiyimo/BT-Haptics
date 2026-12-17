// SPDX-License-Identifier: GPL-3.0-only
using BTHaptics.BridgeProtocol;
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class StickTuningTests
{
    [Fact]
    public void CurveIsBoundedMonotoneAndKeepsCenterAndDirection()
    {
        var curve = new StickTuning(true, Inner: 10, Outer: 10, Anti: 5, Limit: 85,
            Quarter: 10, Middle: 40, Upper: 75);
        Assert.Equal(0, curve.Response(.1));
        Assert.Equal(.13, curve.Response(.3), 6);
        Assert.Equal(.37, curve.Response(.5), 6);
        Assert.Equal(.65, curve.Response(.7), 6);
        Assert.Equal(.85, curve.Response(.9), 6);
        Assert.Equal(0, curve.Response(double.NaN));
        double last = 0;
        for (int i = 0; i <= 1000; i++)
        {
            double current = curve.Response(i / 1000d);
            Assert.InRange(current, last - 1e-12, .85);
            last = current;
        }
        var pair = curve.Transform(-.3, .4);
        Assert.Equal(-.222, pair.X, 6);
        Assert.Equal(.296, pair.Y, 6);
        Assert.Equal((0d, .37), (curve with { Axial = true }).Transform(.02, .5));
    }

    [Fact]
    public void FilterPreservesRawDefaultsAndReleasesCenterImmediately()
    {
        var off = new StickFilter(new());
        Assert.Equal((short.MinValue, short.MaxValue), off.Apply(short.MinValue, short.MaxValue, .01));
        var filter = new StickFilter(new(true, Inner: 10, Smoothing: 40));
        filter.Apply(0,0,.01);
        Assert.InRange((int)filter.Apply(32767,0,.01).X, 7000, 7500);
        Assert.Equal(0, filter.Apply(50,0,.01).X);
        Assert.Equal(short.MinValue, filter.Apply(short.MinValue,0,.2).X);
        Assert.Null(ProfileStore.NormalizeDualSense(null).Sticks);
        var saved = ProfileStore.NormalizeDualSense(ProfileStore.DefaultDualSense() with {
            Sticks = new(true, Inner: 101, Limit: 5, Anti: 60, Quarter: 90, Middle: 40) });
        Assert.Equal(new StickTuning(true, Inner: 40, Limit: 15, Anti: 14, Quarter: 40, Middle: 40), saved.Sticks);
    }
}
