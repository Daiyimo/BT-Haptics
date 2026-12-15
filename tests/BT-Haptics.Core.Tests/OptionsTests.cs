// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class OptionsTests
{
    [Fact]
    public void FailedOptionsSaveRestoresStartAtLoginChange()
    {
        bool registry = true;
        var calls = new List<bool>();
        var current = new AppOptions(StartAtLogin: true);
        var next = current with { StartAtLogin = false };

        Assert.Throws<IOException>(() => StudioService.CommitOptions(current, next,
            _ => throw new IOException("locked"),
            value => { calls.Add(value); registry = value; }));

        Assert.True(registry);
        Assert.Equal(new[] { false, true }, calls);
    }

    [Fact]
    public void UnchangedLoginStateDoesNotTouchRegistry()
    {
        int calls = 0;
        var current = new AppOptions(StartAtLogin: true);
        StudioService.CommitOptions(current, current with { Theme = "dark" },
            _ => { }, _ => calls++);
        Assert.Equal(0, calls);
    }

    [Fact]
    public void FailedRollbackReportsBothErrors()
    {
        var current = new AppOptions(StartAtLogin: true);
        var next = current with { StartAtLogin = false };
        var error = Assert.Throws<InvalidOperationException>(() => StudioService.CommitOptions(current, next,
            _ => throw new IOException("save failed"),
            value => { if (value) throw new UnauthorizedAccessException("rollback failed"); }));
        var aggregate = Assert.IsType<AggregateException>(error.InnerException);
        Assert.Equal(2, aggregate.InnerExceptions.Count);
        Assert.IsType<IOException>(aggregate.InnerExceptions[0]);
        Assert.IsType<UnauthorizedAccessException>(aggregate.InnerExceptions[1]);
    }
}
