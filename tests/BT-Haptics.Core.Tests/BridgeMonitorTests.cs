// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;
using Xunit;

namespace BT_Haptics.Core.Tests;

public sealed class BridgeMonitorTests
{
    [Fact]
    public async Task KilledProcessMustExitBeforeTheWaitReturns()
    {
        var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        bool unconfirmed = false;
        Task waiter = HapticSession.WaitForExitAfterKillAsync(exit.Task, TimeSpan.FromMilliseconds(30), () => unconfirmed = true);
        await Task.Delay(200);
        Assert.True(unconfirmed);
        Assert.False(waiter.IsCompleted);
        exit.SetResult();
        await waiter;
    }

    [Fact]
    public async Task TimelyExitDoesNotReportUnconfirmed()
    {
        var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        bool unconfirmed = false;
        Task waiter = HapticSession.WaitForExitAfterKillAsync(exit.Task, TimeSpan.FromSeconds(1), () => unconfirmed = true);
        exit.SetResult();
        await waiter;
        Assert.False(unconfirmed);
    }
}
