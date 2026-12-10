using System.Reflection;
using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class DriverManagerTests
{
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
