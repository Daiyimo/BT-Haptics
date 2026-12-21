// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class PublicReleaseTests
{
    [Fact]
    public void PublicCoreContainsOnlyTheOpenRustWorker()
    {
        Assert.Equal(new[] { "bt-haptics-engine.exe" }, typeof(EngineResources).Assembly.GetManifestResourceNames());
    }

    [Fact]
    public async Task EveryNativeProductMatchesTheBundledRustEngine()
    {
        var folder = Directory.CreateTempSubdirectory();
        try
        {
            var exe = Path.Combine(folder.FullName, "engine.exe");
            using (var engine = typeof(EngineResources).Assembly.GetManifestResourceStream("bt-haptics-engine.exe"))
            using (var output = File.Create(exe)) engine!.CopyTo(output);
            using var process = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(exe, "--device-layouts")
                { RedirectStandardOutput = true, UseShellExecute = false, CreateNoWindow = true })!;
            var actual = await process.StandardOutput.ReadToEndAsync();
            await process.WaitForExitAsync();
            Assert.Equal(0, process.ExitCode);
            var expected = from model in DeviceCatalog.Models
                           from pid in model.ProductIds
                           let pad = new DeviceInfo(pid, "usb", "ready", true, "", model.SixChannel)
                           where pad.NativeRhythm
                           orderby pid
                           select pid + " " + (pad.Shoulders ? "Six" : pad.ForceTriggers ? "Force" : "Rumble");
            Assert.Equal(expected, actual.Split(Environment.NewLine.ToCharArray(), StringSplitOptions.RemoveEmptyEntries));
        }
        finally { folder.Delete(true); }
    }

    [Theory]
    [InlineData(@"\\?\hid#vid_20bc&pid_5173&mi_02#1", "5173")]
    [InlineData(@"\\?\HID#VID_20BC&PID_519E#2", "519E")]
    [InlineData(@"\\?\hid#vid_20bc&pid_5128#3", "5128")]
    [InlineData(@"\\?\hid#vid_054c&pid_5173#4", null)]
    [InlineData(@"\\?\hid#vid_20bc&pid_51730#5", null)]
    public void DiscoveryMatchesOnlyKnownKunpengPids(string path, string? expected) =>
        Assert.Equal(expected, NativeDeviceDiscovery.SupportedPid(path));

    [Theory]
    [InlineData("5128", "KP20A", 4, true)]
    [InlineData("5191", "KP20EB", 4, true)]
    [InlineData("5127", "KP40A", 4, true)]
    [InlineData("5195", "KP40E", 4, true)]
    [InlineData("5134", "KP50B", 4, true)]
    [InlineData("515F", "KP70B", 4, false)]
    [InlineData("5174", "KP70C", 6, false)]
    [InlineData("518B", "KP70C1", 6, false)]
    [InlineData("519E", "KP70C4", 6, false)]
    public void DiscoveryKeepsModelArtAndPhysicalChannelsTogether(string pid, string code, int channels, bool linear)
    {
        string path = $@"\\?\hid#vid_20bc&pid_{pid}&mi_01#private-value";
        Assert.Equal(pid, NativeDeviceDiscovery.SupportedPid(path));
        var device = new DeviceInfo(pid, "usb", "ready", true, path, DeviceCatalog.Find(pid).SixChannel);
        Assert.Equal(code, device.ModelCode);
        Assert.True(device.NativeRhythm);
        Assert.Equal(linear, device.Linear);
        Assert.Equal(channels, device.ChannelCount);
        Assert.NotNull(device.Art);
        Assert.DoesNotContain("private-value", System.Text.Json.JsonSerializer.Serialize(device));
        var profile = ProfileStore.DefaultProfile(device);
        Assert.Equal(channels == 6, profile.Shoulder);
        Assert.Equal(linear ? profile.Kick : 100, profile.OutputChannel(device, 4).Gain);
        Assert.Equal(channels == 6, (profile with { Shoulder = true }).Normalized(device).Shoulder);
    }

    [Fact]
    public void EveryCatalogTransportHasMatchingArtAndButtonCenters()
    {
        foreach (var model in DeviceCatalog.Models)
        foreach (string pid in model.ProductIds)
        {
            var pad = new DeviceInfo(pid, "usb", "ready", true, "fixture", model.SixChannel);
            if (model.Code == "KP70C")
            {
                Assert.Equal("kunpeng706d.png", pad.Art);
                Assert.Null(pad.Face);
                continue;
            }
            Assert.Equal($"pad/{pid}", pad.Art);
            var face = Assert.IsType<ControllerFace>(pad.Face);
            Assert.Equal(model.Art, face.Key);
            Assert.True(ControllerFace.HasPhoto(face.Key));
            Assert.InRange(face.Fx + face.Step, 300, 420);
            Assert.InRange(face.Fy + face.Step, 100, 190);
        }
        var ambiguous = new DeviceInfo("5125", "usb", "ready", true, "fixture", false);
        var resolved = ambiguous with { ProductCode = "KP20A" };
        Assert.Equal(ambiguous.Id, resolved.Id);
        Assert.Equal("pad/5126", resolved.Art);
        Assert.Equal("kp20", resolved.Face?.Key);
        Assert.NotEqual(ambiguous.Face, resolved.Face);
        var forty = ambiguous with { Pid = "5146", ProductCode = "KP40A" };
        Assert.Equal("pad/5125", forty.Art);
        Assert.Equal(ambiguous.Face, forty.Face);
    }

    [Fact]
    public void SilentLinearTriggerStaysSilentWithLegacyKick()
    {
        var device = new DeviceInfo("5194", "receiver", "ready", true, "test", false);
        var profile = ProfileStore.DefaultProfile(device) with
        {
            Channels = [null, null, null, null, new ChannelTuning(0, 100, 5, Kick: 60), null]
        };
        var trigger = profile.OutputChannel(device, 4);
        Assert.Equal(0, trigger.Gain);
        Assert.Equal(0, trigger.Kick);
    }

    [Fact]
    public void StandbyHintPrioritizesHomeAndOnlyOffersKnownReceiverRecovery()
    {
        Assert.Null(NativeDeviceDiscovery.StandbyHint([]));
        foreach (var pid in new[] { "5174", "518B", "5127" })
        {
            string hint = Assert.IsType<string>(NativeDeviceDiscovery.StandbyHint([pid]));
            Assert.Contains("Home", hint);
            Assert.Contains("重启 USB 接收器", hint);
            Assert.DoesNotContain("星闪", hint);
        }
        Assert.DoesNotContain("重启", NativeDeviceDiscovery.StandbyHint(["5173"]));
        Assert.DoesNotContain("重启", NativeDeviceDiscovery.StandbyHint(["5174", "518B"]));
    }

    [Fact]
    public void SharedPidUsesOnlyRecognisedProductStrings()
    {
        Assert.Equal("KP20A", NativeDeviceDiscovery.MatchProductCode("5127", "BTP-KP20A"));
        Assert.Equal("KP40B", NativeDeviceDiscovery.MatchProductCode("5146", "BTP-KP40B"));
        Assert.Null(NativeDeviceDiscovery.MatchProductCode("5127", "KP70C"));
        Assert.Null(NativeDeviceDiscovery.SupportedPid(@"\\?\hid#vid_20dd&pid_5174#sleeping"));
    }

    [Fact]
    public void NativeOutputRequiresItsExactHidCollectionAndReportLength()
    {
        Assert.True(NativeDeviceDiscovery.ValidOutput([3, 0xff, 64, 64]));
        Assert.False(NativeDeviceDiscovery.ValidOutput([5, 1, 64, 64]));
        Assert.False(NativeDeviceDiscovery.ValidOutput([3, 0xff, 64, 65]));
        Assert.False(NativeDeviceDiscovery.ValidOutput([3, 0xff, 64]));
    }
}
