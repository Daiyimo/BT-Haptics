using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class DeviceScannerTests
{
    [Fact]
    public void ParsePreservesModelCapabilitiesAndDeduplicatesInterfaces()
    {
        const string scan = """
			DEVICE	5173	receiver	ready	1	\\?\hid#1	1
			DEVICE	5173	receiver	open	0	\\?\hid#1	1
			DEVICE	5128	bluetooth	grip	1	\\?\hid#2	0
			""";

        DeviceInfo[] devices = DeviceScanner.Parse(scan).ToArray();

        Assert.Equal(2, devices.Length);
        Assert.Equal("KP70C", devices[0].ModelCode);
        Assert.True(devices[0].ForceTriggers);
        Assert.True(devices[0].Input);
        Assert.Equal("ready", devices[0].Access);
        Assert.False(devices[1].Direct);
        Assert.True(devices[1].Linear == false);
    }

    [Fact]
    public void ParseIgnoresMalformedRows()
    {
        const string scan = """
			DEVICE	ZZZZ	usb	ready	1	path	1
			DEVICE	5173	usb	ready	1	path
			OTHER	5173	usb	ready	1	path	1
			""";

        Assert.Empty(DeviceScanner.Parse(scan));
    }

    [Fact]
    public void SameProductOnTwoInterfacesHasDistinctSelectionIds()
    {
        const string scan = "DEVICE\t5173\treceiver\tready\t1\tHID#first\t1\nDEVICE\t5173\treceiver\tready\t1\tHID#second\t1";
        DeviceInfo[] devices = DeviceScanner.Parse(scan).ToArray();
        Assert.Equal(2, devices.Length);
        Assert.Equal(devices[0].Pid, devices[1].Pid);
        Assert.NotEqual(devices[0].Id, devices[1].Id);
        Assert.Equal(devices[0].Id, (devices[0] with { Path = "hid#FIRST" }).Id);
    }
}
