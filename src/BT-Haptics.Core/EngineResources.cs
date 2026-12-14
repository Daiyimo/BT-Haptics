// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Security.Cryptography;

namespace KP70Studio.Core;

public sealed class EngineResources
{
    public static bool PublicBuild => true;
#if ENABLE_BRIDGE_LAB
    public static bool BridgeLabEnabled => true;
#else
    public static bool BridgeLabEnabled => false;
#endif
    public string RustEnginePath { get; private init; } = "";

    public static EngineResources Initialize() => new() { RustEnginePath = ExtractEngine() };

    public string EnsureInstaller(bool usb) => throw new InvalidOperationException("本版本不含驱动安装程序。");

    private static string ExtractEngine()
    {
        const string resource = "bt-haptics-engine.exe";
        using Stream stream = typeof(EngineResources).Assembly.GetManifestResourceStream(resource)
            ?? throw new IOException($"程序包缺少 {resource}。");
        string hash = Convert.ToHexString(SHA256.HashData(stream));
        stream.Position = 0;
        string directory = Path.Combine(AppPaths.ProfileDirectory, "rust-engine", hash);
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
