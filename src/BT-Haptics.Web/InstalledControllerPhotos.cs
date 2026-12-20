// SPDX-License-Identifier: GPL-3.0-only
using System.Buffers.Binary;
using System.Text.Json;
using Microsoft.Win32;
using KP70Studio.Core;

namespace KP70Studio.Web;

// Optional, local-only product photos. Never execute a vendor program, extract
// its files, or accept a path from the browser. Missing/changed assets fall back
// to the built-in drawing with the same button centers.
internal static class InstalledControllerPhotos
{
    private static readonly Lazy<Dictionary<string, byte[]>> Photos = new(Load);
    internal static byte[]? Find(ControllerFace face) => Photos.Value.GetValueOrDefault(face.Key);

    private static Dictionary<string, byte[]> Load()
    {
        const string uninstall = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{4BD3E357-C6EF-4673-813E-55990109A048}_is1";
        foreach (RegistryView view in new[] { RegistryView.Registry32, RegistryView.Registry64 })
        {
            try
            {
                using var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view);
                using var app = machine.OpenSubKey(uninstall);
                if (app?.GetValue("InstallLocation") is not string root || !Path.IsPathFullyQualified(root)
                    || root.StartsWith(@"\\", StringComparison.Ordinal)) continue;
                string folder = Path.Combine(root, "resources", "app");
                foreach (string path in Directory.EnumerateFiles(folder, "????????.asar").OrderDescending())
                {
                    if (!Path.GetFileNameWithoutExtension(path).All(char.IsAsciiDigit)) continue;
                    using var file = File.OpenRead(path);
                    var images = Read(file);
                    if (images.Count != 0) return images;
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException
                or ArgumentException or JsonException or InvalidOperationException or KeyNotFoundException) { }
        }
        return [];
    }

    // Read only named front views from the bounded ASAR index. No decompression,
    // links, arbitrary filenames or offsets outside the archive.
    internal static Dictionary<string, byte[]> Read(Stream archive)
    {
        Span<byte> header = stackalloc byte[16];
        archive.ReadExactly(header);
        int indexSize = BinaryPrimitives.ReadInt32LittleEndian(header[4..]);
        int jsonSize = BinaryPrimitives.ReadInt32LittleEndian(header[12..]);
        if (BinaryPrimitives.ReadInt32LittleEndian(header) != 4 || indexSize is < 9 or > 4194304 ||
            jsonSize < 1 || jsonSize > indexSize - 8 || 8L + indexSize > archive.Length) return [];
        var index = new byte[jsonSize];
        archive.ReadExactly(index);
        using var doc = JsonDocument.Parse(index);
        var third = doc.RootElement.GetProperty("files").GetProperty("third").GetProperty("files");
        var photos = new Dictionary<string, byte[]>();
        foreach (string group in new[] { "clientv2", "gen3" })
        {
            if (!third.TryGetProperty(group, out var folder)) continue;
            var files = folder.GetProperty("files").GetProperty("img").GetProperty("files");
            foreach (var item in files.EnumerateObject())
            {
                if (photos.Count >= 32) break;
                string name = item.Name;
                bool plain = group == "gen3" && name == "kpForty.png";
                if (!plain && (group != "clientv2" || !name.StartsWith("handle_", StringComparison.Ordinal)
                    || !name.EndsWith("_img.png", StringComparison.Ordinal) || name.Length <= 15)) continue;
                string key = plain ? "kp40plain" : name[7..^8];
                if (!ControllerFace.HasPhoto(key)) continue;
                var entry = item.Value;
                if (!entry.TryGetProperty("size", out var size) || !size.TryGetInt32(out int length)
                    || length is < 32 or > 524288 || !entry.TryGetProperty("offset", out var offset)
                    || !long.TryParse(offset.GetString(), out long pos) || pos < 0
                    || pos > archive.Length - 8L - indexSize - length) continue;
                archive.Position = 8L + indexSize + pos;
                byte[] bytes = new byte[length];
                archive.ReadExactly(bytes);
                if (bytes.AsSpan(0, 8).SequenceEqual(new byte[] {137,80,78,71,13,10,26,10}) &&
                    BinaryPrimitives.ReadInt32BigEndian(bytes.AsSpan(16)) == (plain ? 436 : 460) &&
                    BinaryPrimitives.ReadInt32BigEndian(bytes.AsSpan(20)) == (plain ? 294 : 342))
                    photos[key] = bytes;
            }
        }
        return photos;
    }
}
