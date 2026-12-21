// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace BT_Haptics.Web.Tests;

public sealed class BridgeLabOptionsTests
{
    [Fact]
    public void ReceiverRestartIsRestrictedToOneUnchangedUsbParent()
    {
        const string receiver = @"USB\VID_20DD&PID_5174\A&1";
        const string other = @"USB\VID_20BC&PID_518B\A&2";
        string[] invalid = [@"USB\VID_20BC&PID_5173\A", @"USB\VID_20BC&PID_5174&MI_00\A",
            @"HID\VID_20DD&PID_5174\A", @"USB\ROOT_HUB30\A", receiver + " /force"];
        Assert.Throws<InvalidOperationException>(() => ReceiverRecovery.Select(invalid));
        Assert.Throws<InvalidOperationException>(() => ReceiverRecovery.Select([receiver, other]));
        Assert.Throws<InvalidOperationException>(() => ReceiverRecovery.Command(receiver, other));
        string id = ReceiverRecovery.Select([..invalid, receiver, receiver]);
        var command = ReceiverRecovery.Command(receiver, id);
        Assert.Equal("runas", command.Verb);
        Assert.Equal(Path.Combine(Environment.SystemDirectory, "pnputil.exe"), command.FileName);
        Assert.Equal(["/restart-device", receiver], command.ArgumentList);
    }

    [Theory]
    [InlineData(@"USB\VID_20BC&PID_5127\A&1")]
    [InlineData(@"usb\vid_20dd&pid_518b\b.1")]
    public void RecoveryAcceptsKnownReceiversWithoutAssumingRadioProtocol(string instance)
    {
        Assert.Equal(instance, ReceiverRecovery.Select([instance]));
        const string unknown = @"USB\VID_20BC&PID_519D\A";
        Assert.Throws<InvalidOperationException>(() => ReceiverRecovery.Command(unknown, unknown));
    }

    [Fact]
    public void DefaultLaunchRequestsBrowserAndIncludesTrayIcon()
    {
        var launch = LauncherOptions.Parse([]);
        Assert.False(launch.Startup || launch.NoBrowser || launch.Isolated || launch.CyclePort);
        Assert.Throws<ArgumentException>(() => LauncherOptions.Parse(["--cycle-port"]));
        Assert.True(LauncherOptions.Parse(["--startup"]).Startup);
        Assert.True(LauncherOptions.Parse(["--no-browser"]).NoBrowser);
        using var stream = Launcher.OpenIconStream();
        using var icon = new System.Drawing.Icon(stream, 32, 32);
        Assert.Equal(32, icon.Width);
        Assert.Equal(32, icon.Height);
    }

    [Theory]
    [InlineData("--prot", "18821")]
    [InlineData("--port", "0")]
    [InlineData("--port", "65536")]
    [InlineData("--port", "--no-browser")]
    [InlineData("--ds-native", "abc")]
    public void InvalidArgumentsFailInsteadOfChangingMode(string option, string value)
    {
        Assert.Throws<ArgumentException>(() => LauncherOptions.Parse([option, value]));
        Assert.Throws<ArgumentException>(() => LauncherOptions.Parse(["--port"]));
    }

    [Fact]
    public void OnlyIdenticalLaunchModesReuseATrayInstance()
    {
        foreach (var existing in Enum.GetValues<LaunchMode>())
        {
            string name = "Local\\BTHaptics.Test." + Guid.NewGuid().ToString("N");
            using var map = LauncherIdentity.Publish(18821, existing, name);
            var running = LauncherIdentity.Read(name);
            Assert.NotNull(running);
            foreach (var requested in Enum.GetValues<LaunchMode>())
                Assert.Equal(existing == requested, LauncherIdentity.CanShow(running, 18821, requested));
            Assert.False(LauncherIdentity.CanShow(running, 18822, existing));
        }
    }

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
                Assert.False(options.CyclePort);
                if (options.Isolated)
                    Assert.Equal(LaunchMode.IsolatedCycle, LauncherOptions.Parse([option, tool, "--cycle-port"]).Mode);
                else
                    Assert.Throws<ArgumentException>(() => LauncherOptions.Parse([option, tool, "--cycle-port"]));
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
