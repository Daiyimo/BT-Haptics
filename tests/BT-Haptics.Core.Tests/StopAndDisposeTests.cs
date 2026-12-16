// SPDX-License-Identifier: GPL-3.0-only
using System.ComponentModel;
using System.Diagnostics;
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class StopAndDisposeTests
{
    [Fact]
    public async Task ExitWithinGraceSkipsKill()
    {
        bool killed = false;
        var outcome = await HapticSession.WaitForExitOrKillAsync(
            Task.CompletedTask,
            () => { killed = true; return true; },
            TimeSpan.FromMilliseconds(50),
            TimeSpan.FromMilliseconds(50));
        Assert.Equal(HapticSession.StopAttemptOutcome.Exited, outcome);
        Assert.False(killed);
    }

    [Fact]
    public async Task TimeoutKillsAndReportsForcedExit()
    {
        var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        int kills = 0;
        var outcome = await HapticSession.WaitForExitOrKillAsync(
            exit.Task,
            () => { kills++; exit.TrySetResult(); return true; },
            TimeSpan.FromMilliseconds(20),
            TimeSpan.FromSeconds(2));
        Assert.Equal(HapticSession.StopAttemptOutcome.Forced, outcome);
        Assert.Equal(1, kills);
    }

    [Fact]
    public async Task KillWithoutExitWithinBoundedWaitIsUnconfirmed()
    {
        var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var clock = Stopwatch.StartNew();
        var outcome = await HapticSession.WaitForExitOrKillAsync(
            exit.Task,
            () => true,
            TimeSpan.FromMilliseconds(20),
            TimeSpan.FromMilliseconds(30));
        Assert.Equal(HapticSession.StopAttemptOutcome.Unconfirmed, outcome);
        Assert.True(clock.Elapsed < TimeSpan.FromSeconds(2), "The bounded wait must not wait forever.");
    }

    [Fact]
    public async Task ExpectedKillFailuresDoNotEscapeAndStayUnconfirmed()
    {
        Func<bool>[] kills =
        [
            () => throw new Win32Exception(5),
            () => throw new InvalidOperationException("already exited"),
            () => throw new ObjectDisposedException("worker"),
            () => throw new NotSupportedException("remote process")
        ];
        foreach (Func<bool> kill in kills)
        {
            var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            var outcome = await HapticSession.WaitForExitOrKillAsync(
                exit.Task, kill, TimeSpan.FromMilliseconds(20), TimeSpan.FromMilliseconds(30));
            Assert.Equal(HapticSession.StopAttemptOutcome.Unconfirmed, outcome);
        }
    }

    [Fact]
    public async Task KillFailureStillReportsExitedWhenProcessStopsDuringBoundedWait()
    {
        var exit = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var outcome = await HapticSession.WaitForExitOrKillAsync(
            exit.Task,
            () =>
            {
                _ = Task.Run(async () => { await Task.Delay(10); exit.TrySetResult(); });
                throw new Win32Exception(5);
            },
            TimeSpan.FromMilliseconds(20),
            TimeSpan.FromSeconds(2));
        Assert.Equal(HapticSession.StopAttemptOutcome.Exited, outcome);
    }

    [Fact]
    public void UnconfirmedStopKeepsWorkerAndAllowsRetry()
    {
        HapticSession.StopFailureState failure = HapticSession.StopFailureTransition();
        Assert.Equal("error", failure.State);
        Assert.False(failure.Stopping);
        Assert.False(failure.Running);
        Assert.Contains("未能在限时内退出", failure.Message);
        Assert.Contains("未确认手柄退振", failure.Message);
        Assert.Contains("重试", failure.Message);
        Assert.Contains("重新连接", failure.Message);

        // Audio stops are serialized by the operation gate, so a retry must be
        // allowed even if an earlier attempt left stopping set.
        Assert.False(HapticSession.ShouldIgnoreStop(dsSession: false, stopping: true, hasWorker: true));
        Assert.False(HapticSession.ShouldIgnoreStop(dsSession: false, stopping: false, hasWorker: true));
        // DualSense bridge stops keep idempotent semantics while its monitor owns the exit.
        Assert.True(HapticSession.ShouldIgnoreStop(dsSession: true, stopping: true, hasWorker: true));
        Assert.False(HapticSession.ShouldIgnoreStop(dsSession: true, stopping: false, hasWorker: true));
        Assert.False(HapticSession.ShouldIgnoreStop(dsSession: true, stopping: true, hasWorker: true, failed: true));
        Assert.True(HapticSession.ShouldIgnoreStop(dsSession: true, stopping: true, hasWorker: false, failed: true));
        // Nothing to stop once the worker has been released.
        Assert.True(HapticSession.ShouldIgnoreStop(dsSession: false, stopping: false, hasWorker: false));
        Assert.True(HapticSession.ShouldIgnoreStop(dsSession: true, stopping: false, hasWorker: false));
    }

    [Fact]
    public async Task RepeatedStopWithoutWorkerIsNoOp()
    {
        var session = new HapticSession(new EngineResources(), new ProfileStore(Path.GetTempPath()));
        await session.StopAsync();
        await session.StopAsync();
        Assert.Equal("stopped", session.GetStatus().State);
        Assert.False(session.HasWorker);
    }

    [Fact]
    public async Task DisposeCoreStopsSessionThenReleasesEverythingDespiteStopFailure()
    {
        var order = new List<string>();
        var start = new SemaphoreSlim(1, 1);
        var scan = new SemaphoreSlim(1, 1);
        var failure = new InvalidOperationException("stop failed");
        Exception? thrown = await Record.ExceptionAsync(async () =>
            await StudioService.DisposeCoreAsync(
                () => { order.Add("stop"); throw failure; },
                () => { order.Add("input"); return ValueTask.CompletedTask; },
                start, scan));
        Assert.Same(failure, thrown);
        Assert.Equal(new[] { "stop", "input" }, order);
        Assert.Throws<ObjectDisposedException>(() => start.Wait(0));
        Assert.Throws<ObjectDisposedException>(() => scan.Wait(0));
    }

    [Fact]
    public async Task DisposeCoreAggregatesFailuresAndStillReleasesGates()
    {
        var order = new List<string>();
        var start = new SemaphoreSlim(1, 1);
        var scan = new SemaphoreSlim(1, 1);
        var stopFailure = new InvalidOperationException("stop failed");
        var inputFailure = new IOException("input failed");
        Exception? thrown = await Record.ExceptionAsync(async () =>
            await StudioService.DisposeCoreAsync(
                () => { order.Add("stop"); throw stopFailure; },
                () => { order.Add("input"); throw inputFailure; },
                start, scan));
        var aggregate = Assert.IsType<AggregateException>(thrown);
        Assert.Equal(new Exception[] { stopFailure, inputFailure }, aggregate.InnerExceptions);
        Assert.Equal(new[] { "stop", "input" }, order);
        Assert.Throws<ObjectDisposedException>(() => start.Wait(0));
        Assert.Throws<ObjectDisposedException>(() => scan.Wait(0));
    }

    [Fact]
    public async Task StudioDisposeIsRepeatableWithoutSessionAndReleasesGates()
    {
        var session = new HapticSession(new EngineResources(), new ProfileStore(Path.GetTempPath()));
        var studio = new StudioService(session, new InputReportMonitor());
        await studio.DisposeAsync();
        await studio.DisposeAsync();
        Assert.Equal("stopped", session.GetStatus().State);
        await Assert.ThrowsAsync<ObjectDisposedException>(() => studio.InspectDevicesAsync(CancellationToken.None));
        await Assert.ThrowsAsync<ObjectDisposedException>(() => studio.TestMotorAsync("5173", "device", 0));
    }
}
