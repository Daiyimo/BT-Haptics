using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class InputReportMonitorTests
{
    [Fact]
    public void RateUsesActualElapsedTimeAndNeverCapsToAnAdvertisedValue()
    {
        Assert.Equal(2000, InputReportMonitor.CalculateRate(2200, 1.1)!.Value, 6);
        Assert.Equal(2215.8, InputReportMonitor.CalculateRate(22158, 10)!.Value, 6);
        Assert.Equal(0, InputReportMonitor.CalculateRate(0, 1));
        Assert.Null(InputReportMonitor.CalculateRate(200, .1));
        Assert.Null(InputReportMonitor.CalculateRate(-1, 1));
        Assert.Null(InputReportMonitor.CalculateRate(1, double.NaN));
    }

    [Fact]
    public void SameProductDevicesAreMatchedByPhysicalContainer()
    {
        var first = new DeviceInfo("5174", "receiver", "ready", true, "control-a", true);
        var second = first with { Path = "control-b" };
        var a = new InputReportMonitor.InputInterface("input-a", "5174", Guid.NewGuid());
        var b = new InputReportMonitor.InputInterface("input-b", "5174", Guid.NewGuid());
        Assert.Same(b, InputReportMonitor.Match(second, [first, second], [a, b], b.Container));
        Assert.Null(InputReportMonitor.Match(first, [first], [b], a.Container));
        Assert.Null(InputReportMonitor.Match(first, [first, second], [a], null));
    }

    [Fact]
    public void UnknownContainerFallbackRequiresOneUnambiguousInputOfSameProduct()
    {
        var device = new DeviceInfo("ABCD", "receiver", "ready", true, "control", true);
        var input = new InputReportMonitor.InputInterface("input", "abcd", null);
        Assert.Same(input, InputReportMonitor.Match(device, [device], [input], null));
        Assert.Null(InputReportMonitor.Match(device, [device], [input, input with { Path = "another" }], null));
        Assert.Null(InputReportMonitor.Match(device, [device], [input with { Pid = "5173" }], null));
    }
}
