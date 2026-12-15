// SPDX-License-Identifier: GPL-3.0-only
using System.Reflection.Metadata;
using System.Reflection.PortableExecutable;
using System.Security.Cryptography;

if (args.Length != 2) return 2;
foreach (string module in new[] {"BT-Haptics.Core.dll", "BT-Haptics.dll"})
{
    using var image = new PEReader(File.OpenRead(Path.Combine(args[0], module)));
    var md = image.GetMetadataReader();
    var entries = md.ManifestResources.Select(md.GetManifestResource).ToArray();
    if (entries.Any(e => !e.Implementation.IsNil))
        throw new InvalidDataException("Unexpected external resource.");
    foreach (var e in entries)
    {
        string name = md.GetString(e.Name);
        bool allowed = module == "BT-Haptics.Core.dll"
            ? name == "bt-haptics-engine.exe"
            : name.StartsWith("BT-Haptics.Web.wwwroot.", StringComparison.Ordinal)
                && name != "BT-Haptics.Web.wwwroot.game-levels.js" && (name.EndsWith(".js") || name.EndsWith(".css") || name.EndsWith(".html")
                    || name is "BT-Haptics.Web.wwwroot.public-pad.svg" or "BT-Haptics.Web.wwwroot.kunpeng706d.png"
                        or "BT-Haptics.Web.wwwroot.ds5.png");
        if (!allowed) throw new InvalidDataException($"Public bundle resource is not allowed: {name}");
    }
    if (module == "BT-Haptics.Core.dll")
    {
        if (entries.Length != 1) throw new InvalidDataException("Unexpected public native resource count.");
        var dir = image.PEHeaders.CorHeader!.ResourcesDirectory;
        var data = image.GetSectionData(dir.RelativeVirtualAddress + checked((int)entries[0].Offset)).GetReader();
        int n = data.ReadInt32();
        byte[] digest = SHA256.HashData(data.ReadBytes(n));
        using var expected = File.OpenRead(args[1]);
        if (!digest.SequenceEqual(SHA256.HashData(expected)))
            throw new InvalidDataException("Bundled Rust worker differs from the release build.");
    }
    else if (!entries.Any(e => md.GetString(e.Name) == "BT-Haptics.Web.wwwroot.index.html"))
        throw new InvalidDataException("Public web interface missing.");
    Console.WriteLine($"PASS: {module} checked ({entries.Length} resources)");
}
return 0;
