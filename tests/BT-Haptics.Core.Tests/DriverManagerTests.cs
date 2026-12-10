using System.Reflection;
using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class DriverManagerTests
{
    [Theory]
    [InlineData(0, "未启用")]
    [InlineData(1, "已就绪")]
    [InlineData(2, "存在冲突")]
    [InlineData(null, "无法读取")]
    public void UsbReadinessExplainsMissingDuplicateAndUnknownControllers(int? count, string expected)
    {
        Assert.Contains(expected, UsbControllerProbe.Describe(count));
    }

    [Fact]
    public void DriverReadinessRequiresExactlyOneActiveUsbController()
    {
        DriverStatus status = new DriverManager(null!).GetStatus();
        Assert.Equal(status.UsbControllerCount == 1, status.UsbReady);
        Assert.Equal(UsbControllerProbe.Describe(status.UsbControllerCount), status.UsbMessage);
        if (status.UsbControllerCount > 1) Assert.Contains("冲突", status.UsbMessage);
    }

    [Fact]
    public async Task DriverOperationAndTrayShutdownAreMutuallyExclusive()
    {
        var drivers = new DriverManager(null!);
        FieldInfo managing = typeof(DriverManager).GetField("managing", BindingFlags.Instance | BindingFlags.NonPublic)!;
        managing.SetValue(drivers, true);
        Assert.False(drivers.TryBeginShutdown());

        managing.SetValue(drivers, false);
        Assert.True(drivers.TryBeginShutdown());
        InvalidOperationException rejected = await Assert.ThrowsAsync<InvalidOperationException>(() =>
            drivers.ManageAsync("hidhide", "upgrade", confirm: true));
        Assert.Contains("应用正在退出", rejected.Message);
    }
}
