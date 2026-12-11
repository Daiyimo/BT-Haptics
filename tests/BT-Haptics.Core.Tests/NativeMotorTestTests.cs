using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class NativeMotorTestTests
{
    [Fact]
    public async Task UnsupportedDevicesAndInvalidChannelsNeverStartAnOutputWorker()
    {
        var old = new DeviceInfo("5128", "bluetooth", "grip", true, "path", false);
        var receiver = new DeviceInfo("5174", "receiver", "ready", true, "path", true);
        await Assert.ThrowsAsync<InvalidOperationException>(() => NativeMotorTest.RunAsync(null!, old, 0));
        await Assert.ThrowsAsync<ArgumentOutOfRangeException>(() => NativeMotorTest.RunAsync(null!, receiver, 6));
        Assert.True(receiver.NativeRhythm);
        Assert.True((receiver with {Pid="5173"}).NativeRhythm);
    }

    [Theory]
    [InlineData(0)] [InlineData(1)] [InlineData(2)] [InlineData(3)] [InlineData(4)] [InlineData(5)]
    public void PhysicalMultifunctionKeysUseTheirOwnBitsRatherThanMappedAbxy(int key)
    {
        byte[] report = [0x02, 0x25, 128, 128, 128, 128, 0, 0, 0, 0, (byte)(1 << key), 0,
            128, 128, 128, 128, 0, 0, 0, 0xf0, 0];
        Assert.True(NativeButtonInput.TryDecode(report, out int mask, out int buttons));
        Assert.Equal(1 << key, mask);
        Assert.Equal(0, buttons);

        report[9] = 0x10; // Physical A while the same M key is down.
        Assert.True(NativeButtonInput.TryDecode(report, out mask, out buttons));
        Assert.Equal(1 << key, mask);
        Assert.Equal(1, buttons);

        Assert.False(NativeButtonInput.TryDecode(report.AsSpan(0, 11), out _, out _));
        report[1] = 0x21;
        Assert.False(NativeButtonInput.TryDecode(report, out _, out _));
    }

    [Theory]
    [InlineData(8, 0, 12)] [InlineData(8, 1, 13)] [InlineData(8, 2, 14)] [InlineData(8, 3, 15)]
    [InlineData(8, 4, 9)] [InlineData(8, 5, 8)] [InlineData(8, 6, 10)] [InlineData(8, 7, 11)]
    [InlineData(9, 0, 4)] [InlineData(9, 1, 5)]
    [InlineData(9, 4, 0)] [InlineData(9, 5, 1)] [InlineData(9, 6, 2)] [InlineData(9, 7, 3)]
    public void TranslatesPhysicalButtonOrderToDiagramOrder(int offset, int bit, int index)
    {
        byte[] report = new byte[64];
        report[0] = 2;
        report[1] = 0x25;
        report[offset] = (byte)(1 << bit);
        Assert.True(NativeButtonInput.TryDecode(report, out int mask, out int buttons));
        Assert.Equal(0, mask);
        Assert.Equal(1 << index, buttons);
    }

    [Fact]
    public void UsesPhysicalTriggerValuesAndIgnoresMappedTriggers()
    {
        byte[] report = new byte[64];
        report[0] = 2;
        report[1] = 0x25;
        report[6] = 9;
        report[7] = 10;
        report[16] = 255;
        Assert.True(NativeButtonInput.TryDecode(report, out _, out int buttons));
        Assert.Equal(1 << 7, buttons);
    }
}
