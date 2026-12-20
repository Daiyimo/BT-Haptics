// SPDX-License-Identifier: GPL-3.0-only
using System.Xml.Linq;
using KP70Studio.Core;
using KP70Studio.Web;

namespace BT_Haptics.Web.Tests;

public class ControllerArtTests
{
    [Theory]
    [InlineData("5125")]
    [InlineData("5191")]
    [InlineData("5194")]
    [InlineData("5150")]
    [InlineData("518D")]
    public void OfflineArtUsesCalibratedCentersWithoutExternalAssets(string pid)
    {
        var face = Assert.IsType<ControllerFace>(ControllerFace.ForPid(pid));
        var svg = XDocument.Parse(ControllerArt.Draw(face));
        Assert.Equal("0 0 460 342", svg.Root!.Attribute("viewBox")!.Value);
        Assert.Contains(svg.Descendants(), node => (string?)node.Attribute("transform") ==
            $"translate({face.Fx} {face.Fy + face.Step})");
        Assert.All(svg.Descendants().Attributes("href"), href => Assert.StartsWith("#", href.Value));
    }

    [Fact]
    public void InvalidIndexAndOverlappingOffsetsDoNotSupplyImages()
    {
        using var file = new MemoryStream();
        using var writer = new BinaryWriter(file);
        writer.Write(4);
        writer.Write(int.MaxValue);
        writer.Write(0L);
        file.Position = 0;
        Assert.Empty(InstalledControllerPhotos.Read(file));

        var entry = new {size = 40, offset = "-1"};
        var img = new {files = new Dictionary<string,object> {["handle_kp20_img.png"] = entry}};
        var clientv2 = new {files = new {img}};
        var third = new {files = new {clientv2}};
        byte[] index = System.Text.Json.JsonSerializer.SerializeToUtf8Bytes(new {files = new {third}});
        file.Position = 4;
        writer.Write(index.Length + 8);
        writer.Write(index.Length + 4);
        writer.Write(index.Length);
        writer.Write(index);
        file.Position = 0;
        Assert.Empty(InstalledControllerPhotos.Read(file));
    }
}
