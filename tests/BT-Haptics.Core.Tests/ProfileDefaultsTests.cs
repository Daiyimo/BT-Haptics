using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class ProfileDefaultsTests
{
    [Fact]
    public void DefaultAudioProfileClearsAllChannelAndTriggerOverrides()
    {
        var device = new DeviceInfo("5174", "receiver", "ready", true, "path", true);
        Profile defaults = ProfileStore.DefaultProfile(device);
        Assert.Null(defaults.Channels);
        Assert.Null(defaults.Triggers);
        Assert.Equal("continuous", defaults.AudioResponse);
        Assert.False(defaults.Trigger);
        Assert.Equal(65, defaults.ShoulderGain);
        Assert.False(defaults.Grip);
        Assert.True(ProfileStore.DefaultProfile(device with {Pid="5128",Access="grip"}).Grip);
    }

    [Fact]
    public void EachDefaultDualSenseResponseOwnsItsArrays()
    {
        var first = ProfileStore.DefaultDualSense(); first.Gains[0] = 0; first.Enabled[0] = false;
        var next = ProfileStore.DefaultDualSense();
        Assert.Equal([65,65,65,65], next.Gains);
        Assert.All(next.Enabled, Assert.True);
    }
}
