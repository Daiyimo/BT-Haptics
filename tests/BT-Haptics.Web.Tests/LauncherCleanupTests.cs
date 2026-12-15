// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace BT_Haptics.Web.Tests;

public sealed class LauncherCleanupTests
{
    [Fact]
    public async Task RunsEveryCleanupStepEvenWhenEarlierStepsFail()
    {
        var attempted = new List<string>();
        var reported = new List<string>();
        await Launcher.RunCleanupAsync([
            ("停止活动会话", () => { attempted.Add("stop-session"); throw new IOException("session"); }),
            ("停止本地配置服务", () => { attempted.Add("stop-app"); return Task.CompletedTask; }),
            ("释放本地配置服务", async () => { await Task.Yield(); attempted.Add("dispose-app"); throw new InvalidOperationException("dispose"); }),
            ("释放会话资源", () => { attempted.Add("dispose-studio"); return Task.CompletedTask; }),
            ("删除本地访问令牌文件", () => { attempted.Add("delete-token"); return Task.CompletedTask; }),
        ], reported.Add);

        Assert.Equal(["stop-session", "stop-app", "dispose-app", "dispose-studio", "delete-token"], attempted);
        Assert.Equal(2, reported.Count);
        Assert.Contains("停止活动会话", reported[0]);
        Assert.Contains("session", reported[0]);
        Assert.Contains("释放本地配置服务", reported[1]);
        Assert.Contains("dispose", reported[1]);
    }

    [Fact]
    public async Task ContinuesCleanupWhenReportingFails()
    {
        var attempted = new List<string>();
        await Launcher.RunCleanupAsync([
            ("first", () => { attempted.Add("first"); throw new IOException("failure"); }),
            ("second", () => { attempted.Add("second"); return Task.CompletedTask; }),
        ], _ => throw new InvalidOperationException("stderr closed"));

        Assert.Equal(["first", "second"], attempted);
    }
}
