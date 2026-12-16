// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;
using Xunit;

namespace BT_Haptics.Core.Tests;

public sealed class BridgeMonitorTests
{
    [Fact]
    public async Task DeniedKillStillWaitsForTheOriginalWorker()
    {
        var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        int warnings = 0;
        Task waiter = HapticSession.WaitForExitAfterKillAsync(exit.Task, TimeSpan.FromSeconds(3),
            () => warnings++, () => throw new System.ComponentModel.Win32Exception(5));
        Assert.Equal(1, warnings);
        Assert.False(waiter.IsCompleted);
        exit.SetResult();
        await waiter.WaitAsync(TimeSpan.FromSeconds(2));
        Assert.Equal(1, warnings);
    }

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
