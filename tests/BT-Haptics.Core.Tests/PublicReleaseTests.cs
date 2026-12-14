// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class PublicReleaseTests
{
    [Fact]
    public void PublicCoreContainsOnlyTheOpenRustWorker()
    {
        if (!EngineResources.PublicBuild) return;
        Assert.Equal(new[] { "bt-haptics-engine.exe" }, typeof(EngineResources).Assembly.GetManifestResourceNames());
    }

    [Theory]
    [InlineData(@"\\?\hid#vid_20bc&pid_5173&mi_02#1", "5173")]
    [InlineData(@"\\?\HID#VID_20BC&PID_519E#2", "519E")]
    [InlineData(@"\\?\hid#vid_20bc&pid_5128#3", null)]
    [InlineData(@"\\?\hid#vid_054c&pid_5173#4", null)]
    [InlineData(@"\\?\hid#vid_20bc&pid_51730#5", null)]
    public void DiscoveryMatchesOnlyKnownVidAndSixChannelPids(string path, string? expected) =>
        Assert.Equal(expected, NativeDeviceDiscovery.SupportedPid(path));

    [Fact]
    public void NativeOutputRequiresItsExactHidCollectionAndReportLength()
    {
        Assert.True(NativeDeviceDiscovery.ValidOutput([3, 0xff, 64, 64]));
        Assert.False(NativeDeviceDiscovery.ValidOutput([5, 1, 64, 64]));
        Assert.False(NativeDeviceDiscovery.ValidOutput([3, 0xff, 64, 65]));
        Assert.False(NativeDeviceDiscovery.ValidOutput([3, 0xff, 64]));
    }
}
