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
        byte[] report = new byte[64]; report[0]=2;report[1]=0x25;
        report[9]=0xf0;
        report[10]=(byte)(1<<key);
        Assert.True(NativeButtonInput.TryDecode(report, out int mask));
        Assert.Equal(1<<key,mask);
        report[1]=0x21;
        Assert.False(NativeButtonInput.TryDecode(report,out _));
        Assert.False(NativeButtonInput.TryDecode(report.AsSpan(0,8),out _));
    }
}
