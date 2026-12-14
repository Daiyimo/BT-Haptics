// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Security.Cryptography;

namespace KP70Studio.Core;

public sealed class EngineResources
{
    private readonly Dictionary<string, string> extracted = new(StringComparer.OrdinalIgnoreCase);

#if INCLUDE_LEGACY_PAYLOADS
    public static bool PublicBuild => false;
#else
    public static bool PublicBuild => true;
#endif
    public string EnginePath { get; private set; } = "";
    public string RustEnginePath { get; private set; } = "";
    public string BridgePath { get; private set; } = "";

    public static EngineResources Initialize()
    {
        EngineResources resources = new();
        resources.RustEnginePath = resources.Ensure("bt-haptics-engine.exe", "rust-engine");
        if (PublicBuild) return resources;
        resources.EnginePath = resources.Ensure("KP70HapticsEngine.exe", "engines");

        resources.BridgePath = resources.Ensure("KunpengBridge.exe", "bridges");
        string engineDirectory = Path.GetDirectoryName(resources.EnginePath)!;
        string bridgeDirectory = Path.GetDirectoryName(resources.BridgePath)!;
        resources.Ensure("libVIIPER.dll", "bridges", bridgeDirectory);
        resources.Ensure("silero_vad.onnx", "engines", engineDirectory);
        resources.Ensure("onnxruntime.dll", "engines", engineDirectory);
        resources.Ensure("ONNX-Runtime-LICENSE.txt", "engines", engineDirectory);
        resources.Ensure("Silero-VAD-LICENSE.txt", "engines", engineDirectory);
        return resources;
    }

    public string EnsureInstaller(bool usb)
    {
        if (PublicBuild) throw new InvalidOperationException("公开版不安装或管理 DualSense 驱动。");
        return Ensure(usb ? "UsbIpSetup.exe" : "HidHideSetup.exe", "drivers");
    }

    private string Ensure(string resource, string group, string? directory = null)
    {
        if (directory is null && extracted.TryGetValue(resource, out string? existing)) return existing;
        using Stream stream = typeof(EngineResources).Assembly.GetManifestResourceStream(resource)
            ?? throw new IOException($"程序包缺少 {resource}。");
        string hash = Convert.ToHexString(SHA256.HashData(stream));
        stream.Position = 0;
        directory ??= Path.Combine(AppPaths.ProfileDirectory, group, hash);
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
        if (directory is not null) extracted[resource] = target;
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
