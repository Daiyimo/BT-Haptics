// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Reflection;
using System.Text;

namespace KP70Studio.Web;

internal sealed record RunningInstance(int Port, string Version, string Build);

internal static class LauncherIdentity
{
    internal const string MapName = "Local\\BTHaptics.Web.Identity.v1";
    private const int Capacity = 512;
    private const int Magic = 0x42544831;
    private static readonly UTF8Encoding Utf8 = new(false, true);

    private static readonly Assembly WebAssembly = typeof(LauncherIdentity).Assembly;
    private static readonly string NumericVersion = WebAssembly.GetName().Version?.ToString(3) ?? "0.0.0";
    // Local builds can share a version. The web module also
    // embeds the UI, and the Core module embeds the native engines.
    private static readonly string Revision = WebAssembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()
        ?.InformationalVersion ?? NumericVersion;
    internal static string Version { get; } = DisplayVersion(Revision, NumericVersion);

    internal static string DisplayVersion(string revision, string numeric)
    {
        string tag = revision.Split('+', 2)[0];
        return IsTag(tag) && (tag == numeric || tag.StartsWith(numeric + "-", StringComparison.Ordinal))
            ? tag : numeric;
    }
    internal static string Build { get; } =
        $"{Revision}.{WebAssembly.ManifestModule.ModuleVersionId:N}.{typeof(KP70Studio.Core.HapticSession).Module.ModuleVersionId:N}";

    private static bool IsTag(string value) => value.Length is > 0 and <= 220
        && value.All(c => char.IsAsciiLetterOrDigit(c) || c is '.' or '-' or '+');

    internal static bool CanShow(RunningInstance? running, int port) =>
        running is not null && running.Port == port && running.Version == Version && running.Build == Build;

    internal static string ConflictMessage(RunningInstance? running, int port)
    {
        const string end = "未打开旧页面，也不会关闭正在运行的程序。请先从托盘退出已运行实例，再重试。";
        return running is null
            ? $"BT-Haptics {Version} 未启动：已存在一个无法确认版本的实例。{end}"
            : $"BT-Haptics {Version}（端口 {port}）未启动：端口 {running.Port} 上还有版本 {running.Version}（构建 {running.Build}）。{end}";
    }

    internal static MemoryMappedFile? Publish(int port, string name = MapName)
    {
        MemoryMappedFile? map = null;
        try
        {
            if (port is < 1024 or > 65535 || !IsTag(Version) || !IsTag(Build)) return null;
            byte[] version = Utf8.GetBytes(Version), build = Utf8.GetBytes(Build);
            map = MemoryMappedFile.CreateNew(name, Capacity);
            using var view = map.CreateViewAccessor();
            view.Write(4, port);
            view.Write(8, version.Length);
            view.Write(12, build.Length);
            view.WriteArray(16, version, 0, version.Length);
            view.WriteArray(16 + version.Length, build, 0, build.Length);
            // Set the ready marker only after both identity fields are available.
            view.Write(0, Magic);
            return map;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            map?.Dispose();
            return null;
        }
    }

    internal static RunningInstance? Read(string name = MapName)
    {
        try
        {
            using var map = MemoryMappedFile.OpenExisting(name, MemoryMappedFileRights.Read);
            using var view = map.CreateViewAccessor(0, Capacity, MemoryMappedFileAccess.Read);
            if (view.ReadInt32(0) != Magic) return null;
            int port = view.ReadInt32(4);
            int versionLength = view.ReadInt32(8), buildLength = view.ReadInt32(12);
            if (port is < 1024 or > 65535 || versionLength is < 1 or > 220 || buildLength is < 1 or > 220)
                return null;
            byte[] versionBytes = new byte[versionLength], buildBytes = new byte[buildLength];
            view.ReadArray(16, versionBytes, 0, versionLength);
            view.ReadArray(16 + versionLength, buildBytes, 0, buildLength);
            string version = Utf8.GetString(versionBytes), build = Utf8.GetString(buildBytes);
            return IsTag(version) && IsTag(build) ? new(port, version, build) : null;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException
            or ArgumentException or DecoderFallbackException)
        {
            return null;
        }
    }
}
