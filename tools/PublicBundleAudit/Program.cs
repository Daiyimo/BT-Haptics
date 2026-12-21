// SPDX-License-Identifier: GPL-3.0-only
using System.Reflection.Metadata;
using System.Reflection.PortableExecutable;
using System.Security.Cryptography;

if (args.Length is not (2 or 5)) return 2;
var expectedCore = new Dictionary<string, string>(StringComparer.Ordinal)
{
    ["bt-haptics-engine.exe"] = args[1]
};
if (args.Length == 5)
{
    expectedCore["KunpengBridge.Preview.exe"] = args[2];
    expectedCore["libVIIPER.dll"] = args[3];
    expectedCore["bt_haptics_bridge.dll"] = args[4];
}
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
            ? expectedCore.ContainsKey(name)
            : name == "BT-Haptics.Web.tray.ico" || name.StartsWith("BT-Haptics.Web.wwwroot.", StringComparison.Ordinal)
                && name != "BT-Haptics.Web.wwwroot.game-levels.js" && (name.EndsWith(".js") || name.EndsWith(".css") || name.EndsWith(".html")
                    || name is "BT-Haptics.Web.wwwroot.public-pad.svg" or "BT-Haptics.Web.wwwroot.kunpeng706d.png"
                        or "BT-Haptics.Web.wwwroot.ds5.png");
        if (!allowed) throw new InvalidDataException($"Public bundle resource is not allowed: {name}");
    }
    if (module == "BT-Haptics.Core.dll")
    {
        var remaining = new HashSet<string>(expectedCore.Keys, StringComparer.Ordinal);
        var dir = image.PEHeaders.CorHeader!.ResourcesDirectory;
        foreach (var entry in entries)
        {
            string name = md.GetString(entry.Name);
            if (!remaining.Remove(name)) throw new InvalidDataException($"Unexpected duplicate resource: {name}");
            var data = image.GetSectionData(dir.RelativeVirtualAddress + checked((int)entry.Offset)).GetReader();
            int n = data.ReadInt32();
            byte[] digest = SHA256.HashData(data.ReadBytes(n));
            using var expected = File.OpenRead(expectedCore[name]);
            if (!digest.SequenceEqual(SHA256.HashData(expected)))
                throw new InvalidDataException($"Bundled resource differs from the release build: {name}");
        }
        if (remaining.Count != 0) throw new InvalidDataException("Expected release resources are missing.");
    }
    else if (!entries.Any(e => md.GetString(e.Name) == "BT-Haptics.Web.wwwroot.index.html"))
        throw new InvalidDataException("Public web interface missing.");
    else if (!entries.Any(e => md.GetString(e.Name) == "BT-Haptics.Web.tray.ico"))
        throw new InvalidDataException("Tray icon missing.");
    Console.WriteLine($"PASS: {module} checked ({entries.Length} resources)");
}
return 0;
