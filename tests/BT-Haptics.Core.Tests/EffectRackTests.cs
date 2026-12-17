// SPDX-License-Identifier: GPL-3.0-only
using System.Text.Json;
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class EffectRackTests
{
    [Fact]
    public void DynamicMixUsesOnlyItsReservedHeaderAndIsOptIn()
    {
        var profile = new Profile { Rack = new(true) };
        var off = HapticSession.PreviewSettings(profile);
        Assert.Equal(new byte[12], off[368..380]);
        var custom = profile with { Rack = new(true, Mixer: new(150, 2000, -5, 90)) };
        var on = HapticSession.PreviewSettings(custom);
        Assert.Equal(new byte[]{1,100,40,85,220,5,0,0,0,0,0,0}, on[368..380]);
        Assert.Equal(off[380..],on[380..]);
        Assert.Equal(off[..368],on[..368]);
    }

    [Fact]
    public void OldProfilesDoNotOptInAndLiveWireLayoutIsBounded()
    {
        var legacy = new Profile();
        var old = HapticSession.PreviewSettings(legacy);
        Assert.Equal(1552, old.Length);
        Assert.Equal(old, HapticSession.PreviewSettings(legacy with { Rack = new() }));
        var profile = legacy with { Rack = new(true, [new(true, 1, 110, 75, 999, 3, 20, 15, 125, 80)]) };
        var copy = JsonSerializer.Deserialize<Profile>(JsonSerializer.Serialize(profile))!.Normalized();
        Assert.Equal(10, copy.Rack!.Nodes!.Length);
        var bytes = HapticSession.PreviewSettings(copy);
        Assert.Equal(-70701, BitConverter.ToInt32(bytes, 364));
        Assert.Equal(new byte[]{1,1,75,250,3,100,20,0,15,0,125,0,80,0,0,0},bytes[380..396]);
        Assert.Equal(old[..364],bytes[..364]);
        Assert.Equal(old[560..],bytes[560..]);
    }
}
