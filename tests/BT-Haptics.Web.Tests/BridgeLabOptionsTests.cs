// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace BT_Haptics.Web.Tests;

public sealed class BridgeLabOptionsTests
{
    [Fact]
    public void LabIsNotEnabledByNormalLaunch()
    {
        Assert.Null(LauncherOptions.Parse(["--no-browser"]).LoopbackTool);
    }

    [Theory]
    [InlineData("KunpengBridge.Preview.exe")]
    [InlineData(@"C:\does-not-exist\BT-Haptics.exe")]
    public void RejectsUntrustedRelativeOrInvalidExecutable(string path)
    {
        Assert.Throws<ArgumentException>(() => LauncherOptions.Parse(["--ds-loopback-preview", path]));
    }

    [Fact]
    public void RejectsMissingExecutableArgument()
    {
        Assert.Throws<ArgumentException>(() => LauncherOptions.Parse(["--ds-loopback-preview"]));
    }
}
