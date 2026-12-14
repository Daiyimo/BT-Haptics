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
    [InlineData("--ds-loopback-preview", false)]
    [InlineData("--ds-native-preview", true)]
    [InlineData("--ds-isolated-preview", true)]
    public void OnlyExplicitLabBuildsAcceptPreviewTools(string option, bool native)
    {
        var dir = Directory.CreateTempSubdirectory("bth-options-");
        string tool = Path.Combine(dir.FullName, "KunpengBridge.Preview.exe");
        try
        {
            File.WriteAllBytes(tool, []);
            File.WriteAllBytes(Path.Combine(dir.FullName, "libVIIPER.dll"), []);
            if (EngineResources.BridgeLabEnabled)
            {
                var options = LauncherOptions.Parse([option, tool]);
                Assert.Equal(native, options.NativePreview);
                Assert.Equal(option == "--ds-isolated-preview", options.Isolated);
                Assert.Equal(tool, options.LoopbackTool);
            }
            else Assert.Throws<ArgumentException>(() => LauncherOptions.Parse([option, tool]));
            Assert.Throws<ArgumentException>(() => LauncherOptions.Parse([option, tool, "--startup"]));
            Assert.Throws<ArgumentException>(() => LauncherOptions.Parse([option, tool, option, tool]));
        }
        finally { dir.Delete(true); }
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
