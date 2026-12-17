// SPDX-License-Identifier: GPL-3.0-only
using BTHaptics.BridgeProtocol;
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class StickTuningTests
{
    // Shared vector with tests/web/sticks.test.mjs. Includes release and restart.
    [Fact]
    public void OneEuroAndUnevenKnotsMatchWebPrediction()
    {
        var filter = new StickFilter(new(true, Axial: true, Quarter: 10, Middle: 32, Upper: 65,
            Point3: 23, Point7: 86, Dynamic: true));
        short[] input = [0, 3200, 5000, 9000, 20000, 25500, 0, 1000];
        short[] expected = [0, 78, 298, 1240, 8148, 17090, 0, 6];
        Assert.Equal(expected, input.Select(x => filter.Apply(x,0,.01).X).ToArray());
    }

    [Fact]
    public void LegacyAndSplitProfilesRoundTripWithBoundedDepth()
    {
        var old = System.Text.Json.JsonSerializer.Deserialize<StickTuning>("""{"Enabled":true,"Quarter":10}""");
        Assert.Equal(new StickTuning(true, Quarter: 10), old);
        var split = new StickTuning(true, ScaleX: 50, ScaleY: 150, Curve: "linear",
            Right: new(ScaleX: 300, Curve: "invalid", Point3: 90, Right: new(), Lt: new()),
            Lt: new(-10, 150), Rt: new(80, -10, "quick")).Normalized();
        var (x, y) = split.Transform(.4, .4);
        Assert.Equal(.2, x, 8);
        Assert.Equal(.6, y, 8);
        Assert.Equal(new StickTuning(true, ScaleX: 200, Point3: 50), split.Right);
        Assert.Equal(new TriggerCurve(), split.Lt);
        Assert.Equal(new TriggerCurve(40, 15, "quick"), split.Rt);
        var json = System.Text.Json.JsonSerializer.Serialize(split);
        Assert.Equal(split, System.Text.Json.JsonSerializer.Deserialize<StickTuning>(json)!.Normalized());
    }

    [Fact]
    public void AllKnotCombinationsRemainMonotonic()
    {
        foreach (string curve in new[] { "linear", "exp", "s", "pchip" })
        for (int mask = 0; mask < 16; mask++)
        {
            int? Insert(int bit, int y) => (mask & bit) == 0 ? null : y;
            var cfg = new StickTuning(true, Curve: curve, Quarter: 15, Middle: 42, Upper: 98,
                Point1: Insert(1, 10), Point3: Insert(2, 10), Point5: Insert(4, 94), Point7: Insert(8, 100)).Normalized();
            double last = 0;
            for (int i = 0; i <= 1000; i++)
            {
                double value = cfg.Response(i/1000d);
                Assert.InRange(value, last - 1e-12, 1);
                last = value;
            }
            Assert.Equal(1, last);
            if (curve == "pchip" && cfg.Point5 != null) Assert.Equal(.94, cfg.Response(.625), 8);
        }
    }

    [Fact]
    public void OneEuroAdaptsToSpeedAndResetsAtCenterOrAfterPause()
    {
        var filter = new StickFilter(new(true, Axial: true, Dynamic: true));
        filter.Apply(0,0,.01);
        var first = filter.Apply(32767,3277,.01);
        Assert.True(first.X / 32767d > first.Y / 3277d);
        Assert.Equal((short)0, filter.Apply(0,3277,.01).X);
        Assert.Equal(((short)4000,(short)-1000), filter.Apply(4000,-1000,.2));
        Assert.Equal(((short)2000,(short)5000), filter.Apply(2000,5000,double.NaN));
    }

    [Fact]
    public void TriggerCurvesAreIndependentAndOptIn()
    {
        var cfg = new StickTuning(true, Lt: new(10, 70, "exp"), Rt: new(0, 100, "quick"));
        var on = new StickFilter(cfg);
        var off = new StickFilter(cfg with { Enabled = false });
        for (int i = 0; i <= 255; i++)
        {
            byte raw = (byte)i;
            Assert.Equal((raw, raw), off.Triggers(raw, raw));
            Assert.Equal(raw, new TriggerCurve().Apply(raw));
            var (l,r) = on.Triggers(raw,raw);
            Assert.InRange((int)l, 0, Math.Min(i, 179));
            Assert.InRange((int)r, i, 255);
        }
        Assert.Equal(((byte)0,(byte)255), on.Triggers(25, 255));
    }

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
