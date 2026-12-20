// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;
using Input = KP70Studio.Core.InputReportMonitor.InputInterface;

namespace BT_Haptics.Core.Tests;

public sealed class DeviceSessionTests
{
    private static readonly DeviceInfo Pad = new("5173", "usb", "ready", true, "test-device", true);

    [Fact]
    public void DriverToolLookupCanFindCustomInstallWithoutSearchingTheWorkingDirectory()
    {
        var folder = Directory.CreateTempSubdirectory();
        try
        {
            var app = Directory.CreateDirectory(Path.Combine(folder.FullName, "x64"));
            var file = Path.Combine(app.FullName, "HidHideCLI.exe");
            File.WriteAllText(file, "");
            string[] candidates = ["HidHideCLI.exe", @"x64\HidHideCLI.exe"];
            Assert.Equal(file, BTHaptics.BridgeProtocol.DriverTools.FindIn(folder.FullName, candidates));
            Assert.Null(BTHaptics.BridgeProtocol.DriverTools.FindIn(".", candidates));
            Assert.Null(BTHaptics.BridgeProtocol.DriverTools.FindIn(@"\\network\tools", candidates));
        }
        finally { folder.Delete(true); }
    }

    [Fact]
    public void LocalTesterMapsXInputWithoutBrowserOrMotorOutput()
    {
        var report = XInputInterop.DecodeTestInput(Pad.Id, 0xFF8031D9, short.MinValue, short.MaxValue, 0, short.MinValue);
        Assert.Equal(Pad.Id, report.DeviceId);
        Assert.Equal(new[] { -1d, -1d, 0d, 1d }, report.Axes);
        Assert.Equal(new[] { 128, 255 }, report.Triggers);
        Assert.Equal(0x9E13, report.Buttons);
    }

    [Fact]
    public void LiveUpdatesCannotCrossControllersWithTheSamePid()
    {
        var other = Pad with { Path = "other" };
        Assert.Throws<InvalidOperationException>(() => StudioService.ValidateLiveTarget(Pad, Pad.Pid, other.Id));
        Assert.Throws<InvalidOperationException>(() => StudioService.ValidateLiveTarget(Pad, Pad.Pid, null));
        StudioService.ValidateLiveTarget(Pad, Pad.Pid, Pad.Id);
        StudioService.ValidateLiveTarget(null, Pad.Pid, other.Id);
        StudioService.ValidateLiveTarget(Pad, "5174", null);
    }

    [Fact]
    public void BatteryRequiresAValidBeitongReplyAndPreservesZero()
    {
        Assert.Equal(new BatteryReading(90, false), NativeButtonInput.DecodeBattery([2, 0x15, 0x5a, 0, 0x50]));
        Assert.Equal(new BatteryReading(0, true), NativeButtonInput.DecodeBattery([2, 0x15, 0, 0, 0x51]));
        Assert.Equal(new BatteryReading(100, false), NativeButtonInput.DecodeBattery([2, 0x15, 100, 0, 0x50, 0]));
        Assert.Null(NativeButtonInput.DecodeBattery([]));
        Assert.Null(NativeButtonInput.DecodeBattery([2, 0x15, 42, 0]));
        Assert.Null(NativeButtonInput.DecodeBattery([1, 0x15, 42, 0, 0x50]));
        Assert.Null(NativeButtonInput.DecodeBattery([2, 0x25, 42, 0, 0x50]));
        Assert.Null(NativeButtonInput.DecodeBattery([2, 0x15, 101, 0, 0x50]));
        Assert.Null(NativeButtonInput.DecodeBattery([2, 0x15, 42, 0, 0]));
    }

    [Fact]
    public void ReportRateRequiresMatchingPhysicalController()
    {
        var id = Guid.NewGuid();
        var other = Pad with { Path = "other" };
        var expected = new Input("one", Pad.Pid, id);
        var foreign = new Input("two", Pad.Pid, Guid.NewGuid());
        var unknown = new Input("three", Pad.Pid, null);
        Assert.Same(expected, InputReportMonitor.Match(Pad, [Pad, other], [foreign, expected], id));
        Assert.Null(InputReportMonitor.Match(Pad, [Pad], [foreign], id));
        Assert.Null(InputReportMonitor.Match(Pad, [Pad], [expected, expected], id));
        Assert.Null(InputReportMonitor.Match(Pad, [Pad, other], [unknown], null));
        Assert.Same(unknown, InputReportMonitor.Match(Pad, [Pad], [unknown], id));
        Assert.Null(InputReportMonitor.CalculateRate(100, .25));
        Assert.Equal(250d, InputReportMonitor.CalculateRate(125, .5));
    }

    [Fact]
    public async Task InvalidStartStaleStopAndShutdownKeepSessionIdle()
    {
        var session = new HapticSession(new EngineResources(), new ProfileStore(Path.GetTempPath()));
        var valid = ProfileStore.DefaultProfile(Pad);
        var ds = ProfileStore.DefaultDualSense();
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            session.StartAsync(Pad, valid with { AudioResponse = "continuous" }, "audio", ds));
        await Assert.ThrowsAsync<ConfigurationConflictException>(() =>
            session.StartAsync(Pad, valid, "audio", ds, expectedTag: "stale"));
        await Assert.ThrowsAsync<InvalidOperationException>(() => session.StopAsync(Guid.NewGuid()));
        await session.StopAsync();
        Assert.True(session.TryBeginShutdown());
        await Assert.ThrowsAsync<InvalidOperationException>(() => session.StartAsync(Pad, valid, "audio", ds));
        Assert.Equal("stopped", session.GetStatus().State);
        Assert.Null(session.ActiveDevice);
    }
}
