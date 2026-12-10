using KP70Studio.Core;

namespace BT.Haptics.Core.Tests;

public sealed class TransportSwitchTests
{
    [Fact]
    public void RefreshPreservesTheExactActiveDeviceWhileHidHideHidesItsInterface()
    {
        var active = new DeviceInfo("5174", "receiver", "ready", true, "active", true);
        var other = new DeviceInfo("5174", "receiver", "ready", true, "other", true);
        var kept = StudioService.PreserveActiveDevice([other], active);
        Assert.Equal(2, kept.Count);
        Assert.Equal(active.Id, kept[1].Id);
        Assert.True(kept[1].SessionAttached);
        Assert.Contains("隐藏", kept[1].Status);
        Assert.Single(StudioService.PreserveActiveDevice([active], active));
        Assert.Empty(StudioService.PreserveActiveDevice([], null));
    }
    [Theory]
    [InlineData(".json")]
    [InlineData(".presets.json")]
    [InlineData(".dualsense.json")]
    public void ReceiverInheritsWiredSettingsOnlyUntilItsOwnSettingsExist(string suffix)
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-transport-");
        var receiver = new DeviceInfo("5174", "receiver", "ready", true, "receiver-path", true);
        string wired = Path.Combine(directory.FullName, "5173" + suffix);
        string own = Path.Combine(directory.FullName, "5174" + suffix);
        try
        {
            File.WriteAllText(wired, "{}");
            Assert.Equal(wired, ProfileStore.TransportProfilePath(receiver, directory.FullName, suffix));
            File.WriteAllText(own, "{}");
            Assert.Equal(own, ProfileStore.TransportProfilePath(receiver, directory.FullName, suffix));
            Assert.True(File.Exists(wired));
        }
        finally { directory.Delete(recursive: true); }
    }

    [Fact]
    public void AllCatalogModelsDeriveConfigurationPeersWithoutReceiverSpecificCases()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-model-profiles-");
        try
        {
            foreach (DeviceModel model in DeviceCatalog.Models)
            {
                string first = Path.Combine(directory.FullName, model.ProductIds[0] + ".json");
                File.WriteAllText(first, "{}");
                foreach (string pid in model.ProductIds.Skip(1))
                {
                    var variant = new DeviceInfo(pid, "receiver", "ready", true, "path", true);
                    Assert.Equal(first, ProfileStore.TransportProfilePath(variant, directory.FullName, ".json"));
                    Assert.Equal(model.Name, variant.Name);
                    Assert.Equal(model.Code, variant.ModelCode);
                }
            }
            var unknown = new DeviceInfo("FFFF", "receiver", "ready", true, "unknown", false);
            Assert.Equal(Path.Combine(directory.FullName, "FFFF.json"), ProfileStore.TransportProfilePath(unknown, directory.FullName, ".json"));
        }
        finally { directory.Delete(recursive: true); }
    }

    [Fact]
    public void MultipleTransportProfilesPreferTheLatestWithoutOverridingAnExplicitProfile()
    {
        DirectoryInfo directory = Directory.CreateTempSubdirectory("bt-model-latest-");
        try
        {
            DeviceModel model = DeviceCatalog.Models.Single(item => item.Code == "PG01A");
            string first = Path.Combine(directory.FullName, model.ProductIds[0] + ".json");
            string latest = Path.Combine(directory.FullName, model.ProductIds[1] + ".json");
            File.WriteAllText(first, "{}"); File.WriteAllText(latest, "{}");
            File.SetLastWriteTimeUtc(first, DateTime.UtcNow.AddDays(-1));
            var target = new DeviceInfo(model.ProductIds[2], "receiver", "ready", true, "path", true);
            Assert.Equal(latest, ProfileStore.TransportProfilePath(target, directory.FullName, ".json"));
            string own = Path.Combine(directory.FullName, target.Pid + ".json");
            File.WriteAllText(own, "{}");
            Assert.Equal(own, ProfileStore.TransportProfilePath(target, directory.FullName, ".json"));
        }
        finally { directory.Delete(recursive: true); }
    }

    [Fact]
    public void OldCableSelectionCannotOpenReceiverOrAnotherSameModelDevice()
    {
        var wired = new DeviceInfo("5173", "usb", "ready", true, "old-cable-path", true);
        var receiver = new DeviceInfo("5174", "receiver", "ready", true, "new-receiver-path", true);
        Assert.Throws<KeyNotFoundException>(() => StudioService.ResolveSessionDevice([receiver], wired.Pid, wired.Id));
        Assert.Same(receiver, StudioService.ResolveSessionDevice([receiver], receiver.Pid, receiver.Id));
    }
}
