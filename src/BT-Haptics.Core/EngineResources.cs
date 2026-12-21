// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Security.Cryptography;

namespace KP70Studio.Core;

public sealed class EngineResources
{
#if ENABLE_BRIDGE_LAB
    public static bool BridgeLabEnabled => true;
#else
    public static bool BridgeLabEnabled => false;
#endif
    public string RustEnginePath { get; private init; } = "";

    public static EngineResources Initialize() => new() { RustEnginePath = Extract("bt-haptics-engine.exe", "rust-engine") };

    public static string ExtractBundledBridge()
    {
        // Keep the worker and both libraries together, separate from older builds and from external labs.
        string version = typeof(EngineResources).Module.ModuleVersionId.ToString("N");
        Extract("bt_haptics_bridge.dll", "ds-bridge", version);
        Extract("libVIIPER.dll", "ds-bridge", version);
        return Extract("KunpengBridge.Preview.exe", "ds-bridge", version);
    }

    private static string Extract(string resource, string folder, string? version = null)
    {
        using Stream stream = typeof(EngineResources).Assembly.GetManifestResourceStream(resource)
            ?? throw new IOException($"程序包缺少 {resource}。");
        string hash = Convert.ToHexString(SHA256.HashData(stream));
        stream.Position = 0;
        string directory = Path.Combine(AppPaths.ProfileDirectory, folder, version ?? hash);
        string target = Path.Combine(directory, resource);
        Directory.CreateDirectory(directory);
        if (!Matches(target, hash))
        {
            string temporary = Path.Combine(directory, Guid.NewGuid().ToString("N") + ".tmp");
            try
            {
                using (FileStream destination = File.Create(temporary))
                {
                    stream.CopyTo(destination);
                }
                try
                {
                    File.Move(temporary, target, overwrite: true);
                }
                catch (IOException) when (Matches(target, hash))
                {
                    // Another instance finished extracting the same payload.
                }
            }
            finally
            {
                File.Delete(temporary);
            }
        }
        if (!Matches(target, hash)) throw new IOException($"无法释放 {resource}。");
        return target;
    }

    private static bool Matches(string path, string expectedHash)
    {
        if (!File.Exists(path)) return false;
        try
        {
            using FileStream stream = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            return SHA256.HashData(stream).AsSpan().SequenceEqual(Convert.FromHexString(expectedHash));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}
